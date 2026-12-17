#![cfg(target_os = "linux")]

use lia_device_agent::conversation::ConversationCoordinator;
use lia_device_agent::hyprland::{
    HyprlandAdapterService, HyprlandCacheInvalidator, HyprlandError, HyprlandSocketClient,
    HyprlandTransport, spawn_event_listener,
};
use lia_device_agent::ipc::{PresentationSession, PrivateSocket, RendererSupervisor};
use lia_device_agent::presentation_policy::{PermissionAuthority, ProductionUiRegistry};
use lia_device_agent::runtime::{
    LocalPresentationAuthority, handle_intent, load_presentation_state, make_snapshot,
    wait_readable,
};
use lia_device_agent::{AgentStore, SystemTrustedClock, TrustedClock};
use std::env;
use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

static SHUTDOWN: AtomicBool = AtomicBool::new(false);

extern "C" fn request_shutdown(_: libc::c_int) {
    SHUTDOWN.store(true, Ordering::SeqCst);
}

fn install_signal_handlers() -> io::Result<()> {
    // SAFETY: the handler only stores to a process-wide atomic and performs no
    // allocation, locking, or I/O.
    unsafe {
        if libc::signal(
            libc::SIGINT,
            request_shutdown as *const () as libc::sighandler_t,
        ) == libc::SIG_ERR
            || libc::signal(
                libc::SIGTERM,
                request_shutdown as *const () as libc::sighandler_t,
            ) == libc::SIG_ERR
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct MockCompositor;

impl HyprlandTransport for MockCompositor {
    fn query(&self, _command: &str) -> Result<String, HyprlandError> {
        Err(HyprlandError::CompositorError(
            "mock compositor has no configured window fixture".into(),
        ))
    }

    fn dispatch(&self, _command: &str) -> Result<String, HyprlandError> {
        Err(HyprlandError::PermissionDenied(
            "mock compositor never performs desktop effects".into(),
        ))
    }
}

enum RuntimeTransport {
    Mock(MockCompositor),
    Hyprland(HyprlandSocketClient),
}

impl HyprlandTransport for RuntimeTransport {
    fn query(&self, command: &str) -> Result<String, HyprlandError> {
        match self {
            Self::Mock(transport) => transport.query(command),
            Self::Hyprland(transport) => transport.query(command),
        }
    }

    fn dispatch(&self, command: &str) -> Result<String, HyprlandError> {
        match self {
            Self::Mock(transport) => transport.dispatch(command),
            Self::Hyprland(transport) => transport.dispatch(command),
        }
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!(
            "lia-device-agent: startup/runtime failure ({})",
            error.kind()
        );
        std::process::exit(1);
    }
}

fn run() -> io::Result<()> {
    let mut mock_compositor = false;
    let mut allow_confirmed_window_move = false;
    let mut configured_db: Option<PathBuf> = None;
    let mut renderer_program: Option<String> = None;
    let mut renderer_args: Vec<String> = Vec::new();
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--mock-compositor" => mock_compositor = true,
            "--allow-confirmed-window-move" => allow_confirmed_window_move = true,
            "--db" => {
                let value = args.next().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "--db requires a path")
                })?;
                configured_db = Some(PathBuf::from(value));
            }
            "--launch-renderer" => {
                let value = args.next().ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "--launch-renderer requires an executable path",
                    )
                })?;
                renderer_program = Some(value);
            }
            "--renderer-arg" => {
                let value = args.next().ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "--renderer-arg requires a value",
                    )
                })?;
                renderer_args.push(value);
            }
            "--help" | "-h" => {
                println!(
                    "Usage: lia-device-agent [--mock-compositor] [--allow-confirmed-window-move] [--db PATH] [--launch-renderer BIN [--renderer-arg ARG]...]\nIf --launch-renderer is omitted, supply renderer PID via LIA_RENDERER_PID."
                );
                return Ok(());
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "unknown argument",
                ));
            }
        }
    }

    install_signal_handlers()?;

    let runtime_root = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "XDG_RUNTIME_DIR is required"))?;
    verify_private_directory(&runtime_root, false)?;
    let runtime_dir = runtime_root.join("lia");
    create_private_directory(&runtime_dir)?;
    let socket_path = runtime_dir.join("presentation.sock");

    let explicit_db = configured_db.is_some();
    let db_path = match configured_db {
        Some(path) => path,
        None => default_database_path()?,
    };
    let parent = db_path.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "database path requires a parent",
        )
    })?;
    if explicit_db {
        // Never chmod a caller-selected parent (it could be /tmp or a shared
        // directory). Explicit paths must already live inside a private dir.
        verify_private_directory(parent, true)?;
    } else {
        create_private_directory(parent)?;
    }
    reject_symlink_if_exists(&db_path)?;
    let mut store = AgentStore::open(&db_path)
        .map_err(|_| io::Error::other("could not open or migrate local database"))?;
    let db_metadata = fs::symlink_metadata(&db_path)?;
    if db_metadata.uid() != unsafe { libc::geteuid() } || db_metadata.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "unsafe database file",
        ));
    }
    fs::set_permissions(&db_path, fs::Permissions::from_mode(0o600))?;
    // Keep store mutably owned for the lifetime of the conversation coordinator.
    let _ = &mut store;

    let (transport, event_socket_path) = if mock_compositor {
        (RuntimeTransport::Mock(MockCompositor), None)
    } else {
        let client = HyprlandSocketClient::discover_from_env().map_err(|_| {
            io::Error::new(io::ErrorKind::NotFound, "Hyprland socket discovery failed")
        })?;
        let event_path = hyprland_event_socket_path()?;
        (RuntimeTransport::Hyprland(client), Some(event_path))
    };
    let invalidator = HyprlandCacheInvalidator::new();
    let adapter: HyprlandAdapterService<_> = HyprlandAdapterService::new(
        format!("lia-device-{}", unsafe { libc::geteuid() }),
        format!("local-account-{}", unsafe { libc::geteuid() }),
        transport,
        invalidator.clone(),
    );
    let event_shutdown = Arc::new(AtomicBool::new(false));
    let event_thread = event_socket_path
        .map(|path| spawn_event_listener(path, invalidator, event_shutdown.clone()));

    let authority = LocalPresentationAuthority;
    let registry = ProductionUiRegistry::new();
    let account_id = format!("local-account-{}", unsafe { libc::geteuid() });
    let device_id = format!("lia-device-{}", unsafe { libc::geteuid() });
    let agent_session = format!("agent-{}", std::process::id());
    let transport_ref = adapter.transport();
    let mut coordinator = ConversationCoordinator::new(
        account_id,
        device_id,
        agent_session,
        transport_ref,
        &mut store,
        &authority,
    )
    .with_confirmed_move_enabled(allow_confirmed_window_move);

    let endpoint = PrivateSocket::bind(&socket_path)?;
    endpoint.listener().set_nonblocking(true)?;

    let mut supervisor = if let Some(program) = renderer_program {
        let mut command = Command::new(program);
        command.args(&renderer_args);
        Some(RendererSupervisor::launch(command)?)
    } else {
        None
    };

    let mut expected_pid = if let Some(sup) = supervisor.as_ref() {
        sup.expected_peer().1
    } else {
        let pid = env::var("LIA_RENDERER_PID")
            .map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "LIA_RENDERER_PID or --launch-renderer is required",
                )
            })?
            .parse::<i32>()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid LIA_RENDERER_PID"))?;
        if pid <= 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid LIA_RENDERER_PID",
            ));
        }
        pid
    };

    eprintln!("lia-device-agent: listening for the configured renderer");
    while !SHUTDOWN.load(Ordering::SeqCst) {
        if let Some(sup) = supervisor.as_mut() {
            match sup.restart_if_exited() {
                Ok(true) => {
                    expected_pid = sup.expected_peer().1;
                }
                Ok(false) => {}
                Err(error) => {
                    eprintln!(
                        "lia-device-agent: renderer supervisor stopped ({})",
                        error.kind()
                    );
                    break;
                }
            }
        }

        match endpoint.accept_authenticated(unsafe { libc::geteuid() }, expected_pid) {
            Ok((mut stream, _peer)) => {
                if let Err(error) =
                    serve_renderer(&mut stream, &mut coordinator, &registry, &authority)
                {
                    // Do not print bodies, paths from peer frames, or parser text.
                    eprintln!(
                        "lia-device-agent: renderer session ended ({})",
                        error.kind()
                    );
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50));
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => {
                eprintln!(
                    "lia-device-agent: rejected renderer peer ({})",
                    error.kind()
                );
                thread::sleep(Duration::from_millis(50));
            }
        }
    }

    event_shutdown.store(true, Ordering::SeqCst);
    drop(supervisor);
    drop(endpoint);
    if let Some(thread) = event_thread {
        let _ = thread.join();
    }
    Ok(())
}

fn serve_renderer<T, A>(
    stream: &mut UnixStream,
    coordinator: &mut ConversationCoordinator<'_, T, A>,
    registry: &ProductionUiRegistry,
    authority: &A,
) -> io::Result<()>
where
    T: HyprlandTransport,
    A: PermissionAuthority + Clone,
{
    let mut session = PresentationSession::new()?;
    let clock = SystemTrustedClock;
    session = session.negotiate(
        stream,
        || clock.now_us().unwrap_or(0),
        Duration::from_secs(1),
    )?;
    let mut state = load_presentation_state(coordinator.store, &coordinator.account_id);
    let initial = make_snapshot(session.session_id(), &mut state)?;
    session.send_snapshot(stream, &initial, Duration::from_secs(1))?;
    while !SHUTDOWN.load(Ordering::SeqCst) {
        if !wait_readable(stream, Duration::from_millis(250))? {
            continue;
        }
        match session.receive_user_event(
            stream,
            || clock.now_us().unwrap_or(0),
            Duration::from_secs(1),
        ) {
            Ok(event) => {
                if handle_intent(
                    &event,
                    &session,
                    stream,
                    coordinator,
                    registry,
                    authority,
                    &mut state,
                )
                .is_err()
                {
                    // Malformed and denied intents get no details in logs and do not gain authority.
                    break;
                }
            }
            Err(_) => break,
        }
    }
    Ok(())
}

fn default_database_path() -> io::Result<PathBuf> {
    let data_root = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "XDG_DATA_HOME or HOME is required")
        })?;
    if !data_root.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "data directory must be absolute",
        ));
    }
    Ok(data_root.join("lia/agent.db"))
}

fn create_private_directory(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink()
        || !metadata.is_dir()
        || metadata.uid() != unsafe { libc::geteuid() }
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "unsafe private directory",
        ));
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    verify_private_directory(path, true)
}

fn verify_private_directory(path: &Path, require_mode: bool) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink()
        || !metadata.is_dir()
        || metadata.uid() != unsafe { libc::geteuid() }
        || (require_mode && metadata.permissions().mode() & 0o777 != 0o700)
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "unsafe runtime directory",
        ));
    }
    Ok(())
}

fn reject_symlink_if_exists(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "database path must not be a symlink",
        )),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn hyprland_event_socket_path() -> io::Result<PathBuf> {
    let runtime = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "XDG_RUNTIME_DIR is required"))?;
    let signature = env::var("HYPRLAND_INSTANCE_SIGNATURE")
        .map_err(|_| io::Error::new(io::ErrorKind::NotFound, "Hyprland instance is unavailable"))?;
    if signature.is_empty() || signature.contains('/') || signature.contains("..") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid Hyprland instance signature",
        ));
    }
    Ok(runtime.join("hypr").join(signature).join(".socket2.sock"))
}
