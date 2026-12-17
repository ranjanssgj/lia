//! End-to-end conversation turn lifecycle coordinator.
//!
//! Connects presentation input, context packaging, synthetic provider invocation,
//! deterministic broker evaluation, operation dispatch, and outcome reporting.
//!
//! Architectural Invariants:
//! 1. Model output is strictly an untrusted proposal, NEVER execution authority.
//! 2. Deterministic authorities validate and authorize operations.
//! 3. The Rust device agent owns local OS operations; renderer owns presentation only.
//! 4. Operation outcomes distinguish verified success, verified failure, and unknown outcomes.
//! 5. Acknowledgement or delivery is never interpreted as successful execution.

use super::context::{ContextItem, ContextPackage};
use super::memory::PreferenceMemoryManager;
use super::providers::{SyntheticModelProvider, SyntheticSpeechProvider};
use super::types::{
    DataLocality, ModelResponse, ProviderPolicy, Sensitivity, UntrustedToolProposal,
};
use crate::TrustedClock;
use crate::hyprland::{
    HyprlandTransport, MoveOperationResult, SameDisplayMoveCommand, execute_and_record_move,
    generate_hyprland_manifest, inspect_active_window, inspect_work_area,
};
use crate::presentation_policy::{PermissionAuthority, RiskTier};
use crate::signatures;
use crate::store::{AgentStore, CommandClaims, OperationClaims};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};

static NEXT_TURN_SEQUENCE: AtomicU64 = AtomicU64::new(0);
const CONFIRMATION_TTL_US: i64 = 30_000_000;

fn new_turn_id(now_us: i64) -> String {
    let sequence = NEXT_TURN_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    format!("turn-{now_us}-{sequence}")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingMoveConfirmation {
    pub confirmation_id: String,
    pub proposal: UntrustedToolProposal,
    pub arguments_sha256: [u8; 32],
    pub expires_at_us: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TurnResult {
    TextReply(String),
    OperationExecuted {
        tool_name: String,
        result: MoveOperationResult,
    },
    ConfirmationRequired {
        confirmation_id: String,
        action_key: String,
        summary: String,
    },
    PermissionDenied {
        action_key: String,
    },
    UnsupportedCapability {
        tool_name: String,
    },
    Refused {
        reason: String,
    },
    Interrupted,
    PreferenceSaved {
        key: String,
        revision: i64,
    },
    PreferenceInspected {
        key: String,
        value: Option<String>,
    },
    PreferenceDeleted {
        key: String,
        deleted: bool,
    },
    Failed {
        error: String,
    },
}

pub struct ConversationCoordinator<'a, T: HyprlandTransport, A: PermissionAuthority> {
    pub account_id: String,
    pub device_id: String,
    pub session_id: String,
    pub session_sequence: AtomicI64,
    pub model_provider: SyntheticModelProvider,
    pub speech_provider: SyntheticSpeechProvider,
    pub transport: &'a T,
    pub store: &'a mut AgentStore,
    pub authority: &'a A,
    pub interrupted: AtomicBool,
    pub confirmed_move_enabled: bool,
    pending_confirmation: Option<PendingMoveConfirmation>,
}

impl<'a, T: HyprlandTransport, A: PermissionAuthority> ConversationCoordinator<'a, T, A> {
    pub fn new(
        account_id: impl Into<String>,
        device_id: impl Into<String>,
        session_id: impl Into<String>,
        transport: &'a T,
        store: &'a mut AgentStore,
        authority: &'a A,
    ) -> Self {
        Self {
            account_id: account_id.into(),
            device_id: device_id.into(),
            session_id: session_id.into(),
            session_sequence: AtomicI64::new(0),
            model_provider: SyntheticModelProvider::new(),
            speech_provider: SyntheticSpeechProvider::new(),
            transport,
            store,
            authority,
            interrupted: AtomicBool::new(false),
            confirmed_move_enabled: false,
            pending_confirmation: None,
        }
    }

    /// Enables interactive single-use user confirmation for R3 window moves
    /// when the session's base authority does not hold a standing R3 grant.
    /// Confirmations are one-shot and bound to exact arguments; never a standing grant.
    pub fn with_confirmed_move_enabled(mut self, enabled: bool) -> Self {
        self.confirmed_move_enabled = enabled;
        self
    }

    /// Signals immediate user interruption (AC-002 / chat.stop).
    pub fn request_interruption(&self) {
        self.interrupted.store(true, Ordering::SeqCst);
    }

    /// Clears a stop marker before accepting a subsequent, distinct user turn.
    pub fn clear_interruption(&self) {
        self.interrupted.store(false, Ordering::SeqCst);
    }

    /// Handles typed text submission (`chat.input` -> `text_submitted`).
    pub fn process_text_turn(
        &mut self,
        user_text: &str,
        clock: &impl TrustedClock,
    ) -> Result<TurnResult, String> {
        let now_us = clock
            .now_us()
            .map_err(|e| format!("Clock read failure: {e}"))?;

        if self.interrupted.load(Ordering::SeqCst) {
            return Ok(TurnResult::Interrupted);
        }

        if let Some(command) = user_text.strip_prefix("/memory ") {
            let turn_id = new_turn_id(now_us);
            return self.process_memory_command(command, &turn_id, clock);
        }

        if let Some(audio_token) = user_text.strip_prefix("/ptt ") {
            return self.process_push_to_talk(audio_token.trim(), clock);
        }

        if user_text.trim() == "/window" {
            let turn_id = new_turn_id(now_us);
            return Ok(self.inspect_active_window_summary(&turn_id, clock));
        }

        if user_text.trim() == "/capabilities" {
            let turn_id = new_turn_id(now_us);
            return Ok(self.inspect_capabilities_summary(&turn_id, now_us, clock));
        }

        if let Some(confirmation_id) = user_text.strip_prefix("/approve ") {
            let turn_id = new_turn_id(now_us);
            return self.approve_pending_move(confirmation_id.trim(), &turn_id, now_us, clock);
        }

        if let Some(confirmation_id) = user_text.strip_prefix("/deny ") {
            return Ok(self.deny_pending_move(confirmation_id.trim()));
        }

        let turn_id = new_turn_id(now_us);
        let context_expires_at = now_us + 10_000_000; // 10s TTL bound

        let context = ContextPackage::new(
            format!("ctx-{}", now_us),
            "1".into(),
            self.account_id.clone(),
            "desktop_interaction".into(),
            DataLocality::LocalOnly,
            Sensitivity::S1,
            Vec::new(),
            vec![ContextItem {
                item_id: format!("item-{}", now_us),
                kind: "user_turn_text".into(),
                content: user_text.to_string(),
                sensitivity: Sensitivity::S1,
                source_reference_id: turn_id.clone(),
            }],
            context_expires_at,
        )
        .map_err(|e| format!("Context packaging failed: {e}"))?;

        let policy = ProviderPolicy::default();

        let model_resp = self
            .model_provider
            .invoke(user_text, &context, &policy, now_us, &self.interrupted)
            .map_err(|e| format!("Synthetic model invocation failed: {e}"))?;

        match model_resp {
            ModelResponse::Interrupted => Ok(TurnResult::Interrupted),
            ModelResponse::Refused(reason) => Ok(TurnResult::Refused { reason }),
            ModelResponse::Text(reply) => Ok(TurnResult::TextReply(reply)),
            ModelResponse::ToolProposal(proposal) => {
                self.evaluate_and_dispatch_tool_proposal(proposal, &turn_id, now_us, clock, false)
            }
        }
    }

    fn inspect_active_window_summary(
        &self,
        turn_id: &str,
        clock: &impl TrustedClock,
    ) -> TurnResult {
        match inspect_active_window(self.transport, clock, turn_id) {
            Ok(snapshot) => {
                let area = inspect_work_area(self.transport, snapshot.identity.monitor_id);
                let area_summary = match area {
                    Ok(work_area) => format!(
                        "; work area ({}, {}, {}x{})",
                        work_area.x, work_area.y, work_area.width, work_area.height
                    ),
                    Err(_) => String::new(),
                };
                TurnResult::TextReply(format!(
                    "Active window {} ({}) on monitor {} workspace {}: {}x{} at ({}, {}){}",
                    snapshot.identity.address,
                    snapshot.app_class,
                    snapshot.identity.monitor_id,
                    snapshot.identity.workspace_id,
                    snapshot.geometry.width,
                    snapshot.geometry.height,
                    snapshot.geometry.x,
                    snapshot.geometry.y,
                    area_summary
                ))
            }
            Err(err) => TurnResult::Failed {
                error: format!("Window observation unavailable: {err}"),
            },
        }
    }

    fn inspect_capabilities_summary(
        &self,
        turn_id: &str,
        now_us: i64,
        clock: &impl TrustedClock,
    ) -> TurnResult {
        let windows = match inspect_active_window(self.transport, clock, turn_id) {
            Ok(snapshot) => vec![snapshot],
            Err(_) => Vec::new(),
        };
        let observed_at = crate::time::format_rfc3339_us(now_us);
        let expires_at = crate::time::format_rfc3339_us(now_us + 10_000_000);
        let manifest = generate_hyprland_manifest(
            &self.device_id,
            &self.account_id,
            1,
            &observed_at,
            &expires_at,
            &windows,
        );
        let cap_ids: Vec<&str> = manifest
            .capabilities
            .iter()
            .map(|c| c.capability_id.as_str())
            .collect();
        TurnResult::TextReply(format!(
            "Declared local capabilities (v{}): {} | active windows observed: {} | confirmed R3 move enabled: {}",
            manifest.contract_version,
            cap_ids.join(", "),
            manifest.resources.len(),
            self.confirmed_move_enabled
        ))
    }

    fn approve_pending_move(
        &mut self,
        confirmation_id: &str,
        turn_id: &str,
        now_us: i64,
        clock: &impl TrustedClock,
    ) -> Result<TurnResult, String> {
        let action_key = "desktop.window.move_same_display";
        if !self.confirmed_move_enabled && !self.authority.has_permission(action_key, RiskTier::R3)
        {
            self.pending_confirmation = None;
            return Ok(TurnResult::PermissionDenied {
                action_key: action_key.to_string(),
            });
        }
        let Some(pending) = self.pending_confirmation.take() else {
            return Ok(TurnResult::PermissionDenied {
                action_key: action_key.to_string(),
            });
        };
        if pending.confirmation_id != confirmation_id || now_us >= pending.expires_at_us {
            return Ok(TurnResult::PermissionDenied {
                action_key: action_key.to_string(),
            });
        }
        let current_hash = signatures::sha256(pending.proposal.arguments_json.as_bytes());
        if current_hash != pending.arguments_sha256 {
            return Ok(TurnResult::PermissionDenied {
                action_key: action_key.to_string(),
            });
        }
        self.evaluate_and_dispatch_tool_proposal(pending.proposal, turn_id, now_us, clock, true)
    }

    fn deny_pending_move(&mut self, confirmation_id: &str) -> TurnResult {
        match self.pending_confirmation.take() {
            Some(pending) if pending.confirmation_id == confirmation_id => {
                TurnResult::TextReply("Pending window move confirmation cancelled.".into())
            }
            _ => TurnResult::TextReply("No matching pending confirmation.".into()),
        }
    }

    /// Explicit local commands for the single S1 preference supported by this
    /// slice. The user must opt in with `/memory save`; ordinary prompts are
    /// never persisted. Preference values remain in SQLite and are not echoed to logs.
    fn process_memory_command(
        &mut self,
        command: &str,
        turn_id: &str,
        clock: &impl TrustedClock,
    ) -> Result<TurnResult, String> {
        const KEY: &str = "conversation.preference";
        let mut memory = PreferenceMemoryManager::new(&mut *self.store, self.account_id.clone());
        if let Some(value) = command.strip_prefix("save ") {
            let value = value.trim();
            if value.is_empty() || value.len() > 256 {
                return Err("Preference must contain 1 to 256 UTF-8 bytes".into());
            }
            let record = memory
                .save_preference(KEY, value, turn_id, clock)
                .map_err(|error| error.to_string())?;
            return Ok(TurnResult::PreferenceSaved {
                key: KEY.into(),
                revision: record.revision,
            });
        }
        if command.trim() == "show" {
            let record = memory
                .inspect_preference(KEY)
                .map_err(|error| error.to_string())?;
            return Ok(TurnResult::PreferenceInspected {
                key: KEY.into(),
                value: record.map(|record| record.preference_value),
            });
        }
        if command.trim() == "delete" {
            let deleted = memory
                .delete_preference(KEY, &format!("event-{turn_id}"), clock)
                .map_err(|error| error.to_string())?;
            return Ok(TurnResult::PreferenceDeleted {
                key: KEY.into(),
                deleted,
            });
        }
        Err("Use /memory save <preference>, /memory show, or /memory delete".into())
    }

    /// Handles push-to-talk speech input (AC-002).
    pub fn process_push_to_talk(
        &mut self,
        audio_token: &str,
        clock: &impl TrustedClock,
    ) -> Result<TurnResult, String> {
        let transcribed_text = self
            .speech_provider
            .transcribe(audio_token)
            .map_err(|e| format!("ASR transcription error: {e}"))?;

        self.process_text_turn(&transcribed_text, clock)
    }

    /// Evaluates untrusted tool proposal through deterministic broker (Invariant 1 & 2).
    fn evaluate_and_dispatch_tool_proposal(
        &mut self,
        proposal: UntrustedToolProposal,
        turn_id: &str,
        now_us: i64,
        clock: &impl TrustedClock,
        single_use_confirmed: bool,
    ) -> Result<TurnResult, String> {
        // Broker check 1: Capability allowlist
        if proposal.tool_name != "desktop.window.move_same_display" {
            return Ok(TurnResult::UnsupportedCapability {
                tool_name: proposal.tool_name,
            });
        }

        // Broker check 2: Parse arguments
        let args: serde_json::Value = serde_json::from_str(&proposal.arguments_json)
            .map_err(|e| format!("Malformed tool arguments: {e}"))?;
        let target_x = args
            .get("target_x")
            .and_then(|v| v.as_i64())
            .ok_or("Missing target_x")? as i32;
        let target_y = args
            .get("target_y")
            .and_then(|v| v.as_i64())
            .ok_or("Missing target_y")? as i32;

        // Broker check 3: Permission check (never infer a standing grant from chat)
        let action_key = "desktop.window.move_same_display";
        let base_permitted = self.authority.has_permission(action_key, RiskTier::R3);
        let explicitly_confirmed = single_use_confirmed && self.confirmed_move_enabled;
        if !base_permitted && !explicitly_confirmed {
            if self.confirmed_move_enabled {
                let seq = NEXT_TURN_SEQUENCE.fetch_add(1, Ordering::Relaxed);
                let confirmation_id = format!("confirm-{seq}");
                let arguments_sha256 = signatures::sha256(proposal.arguments_json.as_bytes());
                self.pending_confirmation = Some(PendingMoveConfirmation {
                    confirmation_id: confirmation_id.clone(),
                    proposal,
                    arguments_sha256,
                    expires_at_us: now_us.saturating_add(CONFIRMATION_TTL_US),
                });
                return Ok(TurnResult::ConfirmationRequired {
                    confirmation_id: confirmation_id.clone(),
                    action_key: action_key.to_string(),
                    summary: format!(
                        "Confirm single-use same-display window move to ({target_x}, {target_y}) with `/approve {confirmation_id}` or `/deny {confirmation_id}`."
                    ),
                });
            }
            return Ok(TurnResult::PermissionDenied {
                action_key: action_key.to_string(),
            });
        }

        // Observation 1: Active window inspection
        let snapshot = inspect_active_window(self.transport, clock, turn_id)
            .map_err(|e| format!("Failed to inspect active window: {e}"))?;

        // Observation 2: Display work area inspection
        let work_area = inspect_work_area(self.transport, snapshot.identity.monitor_id)
            .map_err(|e| format!("Failed to inspect work area: {e}"))?;

        // Pre-flight check: display bounds
        let cmd = SameDisplayMoveCommand {
            window: snapshot.identity.clone(),
            target_x,
            target_y,
            preserved_width: snapshot.geometry.width,
            preserved_height: snapshot.geometry.height,
            preserved_workspace: snapshot.identity.workspace_id,
            preserved_monitor: snapshot.identity.monitor_id,
        };

        if !work_area.contains_rect(
            cmd.target_x,
            cmd.target_y,
            cmd.preserved_width,
            cmd.preserved_height,
        ) {
            return Ok(TurnResult::Failed {
                error: format!(
                    "Target rectangle ({}, {}, {}, {}) exceeds display bounds",
                    cmd.target_x, cmd.target_y, cmd.preserved_width, cmd.preserved_height
                ),
            });
        }

        let op_id = format!("op-{}", turn_id);
        let cmd_id = format!("cmd-{}", turn_id);
        let attempt_id = format!("att-{}", turn_id);
        let now_us = clock.now_us().map_err(|e| e.to_string())?;
        let now_iso = crate::time::format_rfc3339_us(now_us);
        let expires_iso = crate::time::format_rfc3339_us(now_us + 60_000_000);

        let op_claims = OperationClaims {
            operation_id: op_id.clone(),
            account_id: self.account_id.clone(),
            target_device_id: self.device_id.clone(),
            target_credential_generation: 1,
            capability_id: "desktop.window.move_same_display".into(),
            capability_schema_version: 1,
            resource_type: "wayland.window".into(),
            resource_id: snapshot.identity.address.clone(),
            resource_generation: snapshot.identity.observed_at_us.to_string(),
            expected_resource_revision: None,
            resource_observed_at: Some(now_iso.clone()),
            resource_owning_device_id: Some(self.device_id.clone()),
            arguments_schema_uri: "schema://lia/desktop/window/move/v1".into(),
            arguments_sha256: signatures::sha256(proposal.arguments_json.as_bytes()),
            grant_reference: "grant-user-direct-turn".into(),
            policy_version: 1,
            revocation_epoch: 1,
            risk_tier: 3,
            purpose: "user_turn_move".into(),
            originating_task_id: Some(turn_id.to_string()),
            received_at: now_iso.clone(),
            expires_at: expires_iso.clone(),
        };

        let seq = self.session_sequence.fetch_add(1, Ordering::SeqCst);
        let cmd_claims = CommandClaims {
            command_id: cmd_id,
            nonce: format!("nonce-{}", turn_id),
            session_id: self.session_id.clone(),
            session_sequence: seq,
            not_before: now_iso.clone(),
            expires_at: expires_iso.clone(),
            nonce_expires_at: expires_iso.clone(),
        };

        // Open session and insert operation in store
        let _ = self
            .store
            .open_session(&self.session_id, &now_iso, &expires_iso);
        let _ = self.store.insert_operation(&op_claims);

        // Consume-before-effect
        let permit = self
            .store
            .consume_command_before_effect(&op_claims, &cmd_claims, &attempt_id, 1, 1, &now_iso)
            .map_err(|e| format!("Failed to obtain EffectPermit: {e}"))?;

        // Dispatch with read-back verification
        let result = execute_and_record_move(
            &cmd,
            snapshot.geometry,
            self.transport,
            clock,
            self.store,
            &permit,
            &work_area,
        )
        .map_err(|e| format!("Move execution error: {e}"))?;

        Ok(TurnResult::OperationExecuted {
            tool_name: proposal.tool_name,
            result,
        })
    }
}
