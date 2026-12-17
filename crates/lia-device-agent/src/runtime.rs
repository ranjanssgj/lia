//! Runnable local presentation bridge. It connects existing P5 components while
//! retaining renderer authentication, deterministic policy, and no-egress rules.

use crate::TrustedClock;
use crate::conversation::{ConversationCoordinator, TurnResult};
use crate::hyprland::{
    HyprlandAdapterService, HyprlandCacheInvalidator, HyprlandError, HyprlandTransport,
    MoveOperationResult,
};
use crate::ipc::{
    Envelope, PresentationSession, UntrustedUserIntent, UserEventBody, new_message_id,
};
use crate::presentation_policy::{
    DeterministicPresentationPolicy, PermissionAuthority, ProductionUiRegistry, RiskTier,
    authorize_user_intent,
};
use crate::{AgentStore, SystemTrustedClock};
use serde_json::{Map, Value, json};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::time::Duration;

const IO_TIMEOUT: Duration = Duration::from_secs(1);
const PREF_PRESENTATION_PAUSED: &str = "presentation.paused";
const PREF_PRESENTATION_PINNED: &str = "presentation.pinned";
const PREF_PRESENTATION_LOCKED: &str = "presentation.locked";
const PREF_PRESENTATION_HIDDEN: &str = "presentation.hidden";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PresentationState {
    pub revision: u64,
    pub paused: bool,
    pub listening: bool,
    pub speaking: bool,
    pub pinned: bool,
    pub locked: bool,
    pub hidden: bool,
    pub attention_cue: Option<String>,
}

/// Restores permitted presentation settings (`AC-001`) from the local SQLite store.
pub fn load_presentation_state(store: &AgentStore, account_id: &str) -> PresentationState {
    let read_flag = |key: &str| -> bool {
        store
            .get_user_preference(account_id, key)
            .ok()
            .flatten()
            .is_some_and(|record| record.preference_value == "true")
    };
    PresentationState {
        revision: 0,
        paused: read_flag(PREF_PRESENTATION_PAUSED),
        listening: false,
        speaking: false,
        pinned: read_flag(PREF_PRESENTATION_PINNED),
        locked: read_flag(PREF_PRESENTATION_LOCKED),
        hidden: read_flag(PREF_PRESENTATION_HIDDEN),
        attention_cue: None,
    }
}

fn persist_presentation_flag(
    store: &mut AgentStore,
    account_id: &str,
    key: &str,
    value: bool,
    source_reference_id: &str,
) {
    let Ok(now_us) = SystemTrustedClock.now_us() else {
        return;
    };
    let _ = store.set_user_preference(
        account_id,
        key,
        if value { "true" } else { "false" },
        "account",
        account_id,
        source_reference_id,
        now_us,
    );
}

/// Default local runtime authority admits presentation events and conversation
/// input only. No P5 component silently creates a desktop-operation grant.
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalPresentationAuthority;

impl PermissionAuthority for LocalPresentationAuthority {
    fn has_permission(&self, action_key: &str, risk_tier: RiskTier) -> bool {
        risk_tier <= RiskTier::R1
            && (action_key.starts_with("ui.") || action_key == "ui.chat.submit")
    }
}

pub fn make_snapshot(session_id: &str, state: &mut PresentationState) -> io::Result<Envelope> {
    state.revision = state.revision.saturating_add(1);
    let now = SystemTrustedClock
        .now_us()
        .map_err(|error| io::Error::other(error.to_string()))?;
    let pose_id = if state.paused {
        "paused"
    } else if state.speaking {
        "speaking"
    } else if state.listening {
        "listening"
    } else {
        "idle"
    };
    let mut body = Map::new();
    body.insert("state_revision".into(), json!(state.revision));
    body.insert("character_id".into(), json!("lia"));
    body.insert("emotion".into(), json!({"id": "neutral", "intensity": 0.0}));
    body.insert("pose_id".into(), json!(pose_id));
    body.insert("speaking".into(), json!(state.speaking));
    body.insert("listening".into(), json!(state.listening));
    body.insert("paused".into(), json!(state.paused));
    if let Some(cue) = &state.attention_cue {
        body.insert("attention_cue".into(), json!(cue));
    }
    Ok(Envelope {
        protocol_version: "1".into(),
        message_id: new_message_id()?,
        session_id: Some(session_id.into()),
        session_sequence: None,
        request_id: None,
        correlation_id: None,
        kind: "event".into(),
        method: "presentation.state.replace".into(),
        sent_at: crate::time::format_rfc3339_us(now),
        deadline_at: None,
        body: Value::Object(body),
    })
}

pub fn send_action(
    session: &PresentationSession,
    stream: &mut UnixStream,
    action_id: &str,
    outcome: &str,
    correlation_id: &str,
) -> io::Result<()> {
    let now = SystemTrustedClock
        .now_us()
        .map_err(|error| io::Error::other(error.to_string()))?;
    let event = Envelope {
        protocol_version: "1".into(),
        message_id: new_message_id()?,
        session_id: Some(session.session_id().into()),
        session_sequence: None,
        request_id: None,
        correlation_id: Some(correlation_id.into()),
        kind: "event".into(),
        method: "presentation.action.play".into(),
        sent_at: crate::time::format_rfc3339_us(now),
        deadline_at: None,
        body: json!({"action_id": action_id, "outcome": outcome}),
    };
    session.send_event(stream, &event, IO_TIMEOUT)
}

pub fn send_reply(
    session: &PresentationSession,
    stream: &mut UnixStream,
    turn_id: &str,
    text: &str,
) -> io::Result<()> {
    let now = SystemTrustedClock
        .now_us()
        .map_err(|error| io::Error::other(error.to_string()))?;
    let event = Envelope {
        protocol_version: "1".into(),
        message_id: new_message_id()?,
        session_id: Some(session.session_id().into()),
        session_sequence: None,
        request_id: None,
        correlation_id: Some(turn_id.into()),
        kind: "event".into(),
        method: "presentation.chat.reply".into(),
        sent_at: crate::time::format_rfc3339_us(now),
        deadline_at: None,
        body: json!({"turn_id": turn_id, "text": text}),
    };
    session.send_event(stream, &event, IO_TIMEOUT)
}

/// Dispatch only a previously authenticated, sequenced IPC intent after current
/// UI-registry and deterministic policy checks. User text is never logged.
pub fn handle_intent<T, A>(
    envelope: &Envelope,
    session: &PresentationSession,
    stream: &mut UnixStream,
    coordinator: &mut ConversationCoordinator<'_, T, A>,
    registry: &ProductionUiRegistry,
    authority: &A,
    state: &mut PresentationState,
) -> io::Result<()>
where
    T: HyprlandTransport,
    A: PermissionAuthority + Clone,
{
    let body: UserEventBody = serde_json::from_value(envelope.body.clone())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid typed user event"))?;
    let intent = UntrustedUserIntent {
        session_id: envelope.session_id.clone().unwrap_or_default(),
        sequence: envelope
            .session_sequence
            .as_deref()
            .unwrap_or("0")
            .parse()
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid user sequence"))?,
        body,
    };
    let policy = DeterministicPresentationPolicy::with_expected_session(
        authority.clone(),
        session.session_id(),
    );
    let authorized = authorize_user_intent(intent, registry, &policy).map_err(|_| {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            "presentation policy rejected user intent",
        )
    })?;
    let control = authorized.intent().body.control_id.as_str();
    let mut reply: Option<String> = None;
    let mut outcome: Option<(String, String)> = None;
    state.attention_cue = None;

    match control {
        "chat.input" => {
            let text =
                authorized.intent().body.text.as_deref().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "missing chat text")
                })?;
            let clock = SystemTrustedClock;
            coordinator.clear_interruption();
            match coordinator
                .process_text_turn(text, &clock)
                .map_err(|_| io::Error::other("conversation turn failed"))?
            {
                TurnResult::TextReply(text) => reply = Some(text),
                TurnResult::Refused { .. } => {
                    state.attention_cue = Some("refused".into());
                    reply = Some("I can't help with that request.".into());
                }
                TurnResult::Interrupted => {
                    state.attention_cue = Some("interrupted".into());
                    reply = Some("The turn was stopped.".into());
                }
                TurnResult::ConfirmationRequired { summary, .. } => {
                    state.attention_cue = Some("confirmation_required".into());
                    reply = Some(summary);
                }
                TurnResult::PermissionDenied { action_key } => {
                    state.attention_cue = Some("denied".into());
                    reply = Some("That action is not authorized in this local runtime.".into());
                    outcome = Some((action_key, "denied".into()));
                }
                TurnResult::UnsupportedCapability { tool_name } => {
                    state.attention_cue = Some("unsupported".into());
                    reply = Some("That capability is not available.".into());
                    outcome = Some((tool_name, "unsupported".into()));
                }
                TurnResult::OperationExecuted { tool_name, result } => {
                    let result_outcome = match result {
                        MoveOperationResult::VerifiedSuccess { .. } => "verified_success",
                        MoveOperationResult::VerifiedFailure { .. } => "verified_failure",
                        MoveOperationResult::UnknownOutcome { .. } => "unknown_outcome",
                    };
                    let text = match result_outcome {
                        "verified_success" => "The window move was verified.",
                        "verified_failure" => "The window move failed.",
                        _ => "The window move outcome is unknown; it needs reconciliation.",
                    };
                    state.attention_cue = Some(result_outcome.into());
                    reply = Some(text.into());
                    outcome = Some((tool_name, result_outcome.into()));
                }
                TurnResult::Failed { error } => {
                    state.attention_cue = Some("verified_failure".into());
                    reply = Some(error);
                    outcome = Some((
                        "desktop.window.move_same_display".into(),
                        "unknown_outcome".into(),
                    ));
                }
                TurnResult::PreferenceSaved { revision, .. } => {
                    reply = Some(format!("Preference saved (revision {revision})."));
                }
                TurnResult::PreferenceInspected { value, .. } => {
                    reply = Some(value.unwrap_or_else(|| "No preference is saved.".into()));
                }
                TurnResult::PreferenceDeleted { deleted, .. } => {
                    reply = Some(if deleted {
                        "Preference deleted.".into()
                    } else {
                        "No preference was saved.".into()
                    });
                }
            }
        }
        "chat.stop" => {
            coordinator.request_interruption();
            state.attention_cue = Some("interrupted".into());
            reply = Some("Stop requested.".into());
        }
        "presentation.pause" => {
            state.paused = true;
            let account = coordinator.account_id.clone();
            persist_presentation_flag(
                coordinator.store,
                &account,
                PREF_PRESENTATION_PAUSED,
                true,
                &envelope.message_id,
            );
        }
        "presentation.resume" => {
            state.paused = false;
            let account = coordinator.account_id.clone();
            persist_presentation_flag(
                coordinator.store,
                &account,
                PREF_PRESENTATION_PAUSED,
                false,
                &envelope.message_id,
            );
        }
        "panel.hide" => {
            state.hidden = !state.hidden;
            let account = coordinator.account_id.clone();
            persist_presentation_flag(
                coordinator.store,
                &account,
                PREF_PRESENTATION_HIDDEN,
                state.hidden,
                &envelope.message_id,
            );
        }
        "panel.pin" => {
            state.pinned = !state.pinned;
            let account = coordinator.account_id.clone();
            persist_presentation_flag(
                coordinator.store,
                &account,
                PREF_PRESENTATION_PINNED,
                state.pinned,
                &envelope.message_id,
            );
        }
        "panel.lock" => {
            state.locked = !state.locked;
            let account = coordinator.account_id.clone();
            persist_presentation_flag(
                coordinator.store,
                &account,
                PREF_PRESENTATION_LOCKED,
                state.locked,
                &envelope.message_id,
            );
        }
        "panel.reposition" => {}
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "unknown control",
            ));
        }
    }

    state.speaking = false;
    state.listening = false;
    let snapshot = make_snapshot(session.session_id(), state)?;
    session.send_snapshot(stream, &snapshot, IO_TIMEOUT)?;
    if let Some((action_id, result)) = outcome {
        send_action(session, stream, &action_id, &result, &envelope.message_id)?;
    }
    if let Some(text) = reply {
        send_reply(session, stream, &envelope.message_id, &text)?;
    }
    Ok(())
}

pub fn wait_readable(stream: &UnixStream, timeout: Duration) -> io::Result<bool> {
    let millis = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
    let mut descriptor = libc::pollfd {
        fd: stream.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: descriptor points to one initialized pollfd for the duration of poll.
    let result = unsafe { libc::poll(&mut descriptor, 1, millis) };
    if result < 0 {
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::Interrupted {
            return Ok(false);
        }
        return Err(error);
    }
    Ok(result > 0 && descriptor.revents & libc::POLLIN != 0)
}

/// Construct the Hyprland service around the same transport used by the
/// conversation coordinator. The runtime separately owns event-listener lifetime.
pub fn make_adapter<T: HyprlandTransport>(transport: T) -> HyprlandAdapterService<T> {
    HyprlandAdapterService::new(
        "lia-linux-device",
        "local-account",
        transport,
        HyprlandCacheInvalidator::new(),
    )
}

pub fn map_hyprland_error(_error: HyprlandError) -> io::Error {
    io::Error::other("compositor operation failed")
}
