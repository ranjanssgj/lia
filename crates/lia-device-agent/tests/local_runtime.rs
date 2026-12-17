use lia_device_agent::ipc::{Envelope, new_message_id, read_frame, write_frame};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct RuntimeProcess(Child);

impl Drop for RuntimeProcess {
    fn drop(&mut self) {
        // Ask the runtime to take its normal SIGTERM cleanup path.
        // SAFETY: child.id() identifies the live child process owned here.
        unsafe { libc::kill(self.0.id() as libc::pid_t, libc::SIGTERM) };
        let _ = self.0.wait();
    }
}

fn envelope(
    session_id: Option<String>,
    sequence: Option<u64>,
    method: &str,
    body: serde_json::Value,
) -> Envelope {
    Envelope {
        protocol_version: "1".into(),
        message_id: new_message_id().unwrap(),
        session_id,
        session_sequence: sequence.map(|value| value.to_string()),
        request_id: None,
        correlation_id: None,
        kind: "request".into(),
        method: method.into(),
        sent_at: "2026-12-13T00:00:00Z".into(),
        deadline_at: None,
        body,
    }
}

fn temp_root() -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("lia-runtime-{}-{nonce}", std::process::id()));
    fs::create_dir(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    path
}

fn send_user_event(
    stream: &mut UnixStream,
    session_id: &str,
    sequence: u64,
    control_id: &str,
    event: &str,
    text: Option<&str>,
) -> String {
    let mut body = serde_json::json!({"control_id": control_id, "event": event});
    if let Some(text) = text {
        body["text"] = serde_json::Value::String(text.into());
    }
    let event = envelope(
        Some(session_id.into()),
        Some(sequence),
        "presentation.user_event",
        body,
    );
    let message_id = event.message_id.clone();
    write_frame(stream, &event).unwrap();
    message_id
}

#[test]
fn local_runtime_handshake_chat_outcome_and_preference_lifecycle() {
    let root = temp_root();
    let runtime_dir = root.join("runtime");
    let data_dir = root.join("data");
    let database_dir = data_dir.join("lia");
    fs::create_dir(&runtime_dir).unwrap();
    fs::create_dir(&data_dir).unwrap();
    fs::create_dir(&database_dir).unwrap();
    fs::set_permissions(&runtime_dir, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&data_dir, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&database_dir, fs::Permissions::from_mode(0o700)).unwrap();
    let socket_path = runtime_dir.join("lia/presentation.sock");
    let db_path = data_dir.join("lia/agent.db");

    let child = Command::new(env!("CARGO_BIN_EXE_lia-device-agent"))
        .arg("--mock-compositor")
        .arg("--db")
        .arg(&db_path)
        .env("XDG_RUNTIME_DIR", &runtime_dir)
        .env("XDG_DATA_HOME", &data_dir)
        .env("LIA_RENDERER_PID", std::process::id().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let child = RuntimeProcess(child);

    let mut stream = None;
    for _ in 0..100 {
        if socket_path.exists() {
            match UnixStream::connect(&socket_path) {
                Ok(connection) => {
                    stream = Some(connection);
                    break;
                }
                Err(_) => sleep(Duration::from_millis(20)),
            }
        } else {
            sleep(Duration::from_millis(20));
        }
    }
    let mut stream = stream.expect("runtime socket should become available");
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    write_frame(
        &mut stream,
        &envelope(
            None,
            None,
            "presentation.hello",
            serde_json::json!({"protocol_version":"1"}),
        ),
    )
    .unwrap();
    let hello = read_frame(&mut stream).unwrap();
    let session_id = hello.session_id.unwrap();
    write_frame(
        &mut stream,
        &envelope(
            Some(session_id.clone()),
            None,
            "presentation.ready",
            serde_json::json!({"ready":true}),
        ),
    )
    .unwrap();
    let initial = read_frame(&mut stream).unwrap();
    assert_eq!(initial.method, "presentation.state.replace");

    let turn_message_id = send_user_event(
        &mut stream,
        &session_id,
        0,
        "chat.input",
        "text_submitted",
        Some("Move active window to left"),
    );
    let state = read_frame(&mut stream).unwrap();
    let outcome = read_frame(&mut stream).unwrap();
    let reply = read_frame(&mut stream).unwrap();
    assert_eq!(state.method, "presentation.state.replace");
    assert_eq!(outcome.method, "presentation.action.play");
    assert_eq!(outcome.body["outcome"], "denied");
    assert_eq!(
        outcome.correlation_id.as_deref(),
        Some(turn_message_id.as_str())
    );
    assert_eq!(reply.method, "presentation.chat.reply");
    assert_eq!(reply.body["turn_id"], turn_message_id);
    assert_eq!(
        reply.correlation_id.as_deref(),
        Some(turn_message_id.as_str())
    );

    send_user_event(
        &mut stream,
        &session_id,
        1,
        "chat.input",
        "text_submitted",
        Some("/memory save prefers concise replies"),
    );
    assert_eq!(
        read_frame(&mut stream).unwrap().method,
        "presentation.state.replace"
    );
    assert!(
        read_frame(&mut stream).unwrap().body["text"]
            .as_str()
            .unwrap()
            .contains("saved")
    );

    send_user_event(
        &mut stream,
        &session_id,
        2,
        "chat.input",
        "text_submitted",
        Some("/memory show"),
    );
    assert_eq!(
        read_frame(&mut stream).unwrap().method,
        "presentation.state.replace"
    );
    assert_eq!(
        read_frame(&mut stream).unwrap().body["text"],
        "prefers concise replies"
    );

    send_user_event(
        &mut stream,
        &session_id,
        3,
        "chat.input",
        "text_submitted",
        Some("/memory delete"),
    );
    assert_eq!(
        read_frame(&mut stream).unwrap().method,
        "presentation.state.replace"
    );
    assert!(
        read_frame(&mut stream).unwrap().body["text"]
            .as_str()
            .unwrap()
            .contains("deleted")
    );

    send_user_event(
        &mut stream,
        &session_id,
        4,
        "chat.input",
        "text_submitted",
        Some("/memory show"),
    );
    assert_eq!(
        read_frame(&mut stream).unwrap().method,
        "presentation.state.replace"
    );
    assert_eq!(
        read_frame(&mut stream).unwrap().body["text"],
        "No preference is saved."
    );

    // Verify idle session stays connected past 300ms poll timeout
    sleep(Duration::from_millis(350));
    send_user_event(
        &mut stream,
        &session_id,
        5,
        "presentation.pause",
        "clicked",
        None,
    );
    let paused_state = read_frame(&mut stream).unwrap();
    assert_eq!(paused_state.method, "presentation.state.replace");
    assert_eq!(paused_state.body["paused"], true);
    assert_eq!(paused_state.body["pose_id"], "paused");

    drop(stream);
    drop(child);
    assert!(
        !socket_path.exists(),
        "clean shutdown should remove the socket"
    );

    // Restart agent against same DB and confirm paused presentation state is restored (AC-001)
    let restarted = Command::new(env!("CARGO_BIN_EXE_lia-device-agent"))
        .arg("--mock-compositor")
        .arg("--allow-confirmed-window-move")
        .arg("--db")
        .arg(&db_path)
        .env("XDG_RUNTIME_DIR", &runtime_dir)
        .env("XDG_DATA_HOME", &data_dir)
        .env("LIA_RENDERER_PID", std::process::id().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let restarted = RuntimeProcess(restarted);

    let mut stream2 = None;
    for _ in 0..100 {
        if socket_path.exists()
            && let Ok(connection) = UnixStream::connect(&socket_path)
        {
            stream2 = Some(connection);
            break;
        }
        sleep(Duration::from_millis(20));
    }
    let mut stream2 = stream2.expect("restarted runtime socket should become available");
    stream2
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    write_frame(
        &mut stream2,
        &envelope(
            None,
            None,
            "presentation.hello",
            serde_json::json!({"protocol_version":"1"}),
        ),
    )
    .unwrap();
    let hello2 = read_frame(&mut stream2).unwrap();
    let session_id_2 = hello2.session_id.unwrap();
    write_frame(
        &mut stream2,
        &envelope(
            Some(session_id_2.clone()),
            None,
            "presentation.ready",
            serde_json::json!({"ready":true}),
        ),
    )
    .unwrap();
    let restored = read_frame(&mut stream2).unwrap();
    assert_eq!(restored.method, "presentation.state.replace");
    assert_eq!(restored.body["paused"], true);
    assert_eq!(restored.body["pose_id"], "paused");

    // With --allow-confirmed-window-move, move requests yield explicit confirmation prompt
    send_user_event(
        &mut stream2,
        &session_id_2,
        0,
        "chat.input",
        "text_submitted",
        Some("Move active window to left"),
    );
    let confirm_state = read_frame(&mut stream2).unwrap();
    assert_eq!(confirm_state.body["attention_cue"], "confirmation_required");
    let confirm_reply = read_frame(&mut stream2).unwrap();
    assert!(
        confirm_reply.body["text"]
            .as_str()
            .unwrap()
            .contains("/approve ")
    );

    drop(stream2);
    drop(restarted);
    assert!(
        !socket_path.exists(),
        "clean shutdown should remove the socket"
    );
    let _ = fs::remove_dir_all(root);
}
