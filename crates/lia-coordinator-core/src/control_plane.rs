//! Coordinator control-plane journal, attempt fencing, evidence ingestion, outbox digesting,
//! and rebuildable API projections.
//! Reference: docs/p4/sql/postgres/001-004, proto/lia/v1/control_plane.proto, and events/event-contract-v1.md.

use crate::signing::{canonical_json, sha256_hex};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fmt;

pub const MAX_JSON_SAFE_INT: u64 = 9_007_199_254_740_991;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceLifecycleState {
    Unenrolled,
    PairingPending,
    EnrolledNotReady,
    Ready,
    Degraded,
    Suspended,
    Revoked,
    Updating,
    Incompatible,
    Removed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationStatus {
    Proposed,
    Authorized,
    Dispatched,
    Acknowledged,
    Running,
    Verifying,
    ReconciliationRequired,
    SucceededVerified,
    Failed,
    UnknownOutcome,
    Cancelled,
    Rejected,
    Expired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttemptStatus {
    Created,
    Dispatched,
    Acknowledged,
    Running,
    Completed,
    Failed,
    Cancelled,
    OutcomeUnknown,
    ReconciliationRequired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportedOutcome {
    Succeeded,
    Failed,
    Cancelled,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestState {
    Accepted,
    InProgress,
    AwaitingApproval,
    ReconciliationRequired,
    CompletedVerified,
    CompletedWithWarnings,
    Failed,
    Rejected,
    Cancelled,
    Expired,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControlPlaneError {
    NotFound(String),
    Forbidden(String),
    Conflict(String),
    InvalidState(String),
    MissingEvidence,
    IntegerOutOfRange,
    Serialization(String),
}

impl fmt::Display for ControlPlaneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(msg) => write!(f, "not found: {msg}"),
            Self::Forbidden(msg) => write!(f, "forbidden: {msg}"),
            Self::Conflict(msg) => write!(f, "conflict: {msg}"),
            Self::InvalidState(msg) => write!(f, "invalid state: {msg}"),
            Self::MissingEvidence => {
                write!(
                    f,
                    "verified success requires independently verified evidence"
                )
            }
            Self::IntegerOutOfRange => write!(f, "integer exceeds JSON-safe 2^53-1 bound"),
            Self::Serialization(msg) => write!(f, "serialization error: {msg}"),
        }
    }
}

impl std::error::Error for ControlPlaneError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceRegistryRecord {
    pub device_id: String,
    pub account_id: String,
    pub device_kind: String,
    pub lifecycle_state: DeviceLifecycleState,
    pub credential_generation: u64,
    pub revocation_epoch: u64,
    pub protocol_version: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationJournalRecord {
    pub operation_id: String,
    pub account_id: String,
    pub target_device_id: String,
    pub target_credential_generation: u64,
    pub capability_id: String,
    pub capability_schema_version: u32,
    pub resource_type: String,
    pub resource_id: String,
    pub resource_generation: String,
    pub arguments_sha256_hex: String,
    pub grant_reference: String,
    pub policy_version: u64,
    pub revocation_epoch: u64,
    pub risk_tier: u8,
    pub current_status: OperationStatus,
    pub correlation_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationAttemptRecord {
    pub attempt_id: String,
    pub command_id: String,
    pub operation_id: String,
    pub attempt_number: u32,
    pub worker_lease_generation: u64,
    pub attempt_status: AttemptStatus,
    pub side_effect_may_have_occurred: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationEvidenceRecord {
    pub evidence_id: String,
    pub operation_id: String,
    pub attempt_id: String,
    pub account_id: String,
    pub source_device_id: String,
    pub evidence_type: String,
    pub verification_method: String,
    pub independently_verified: bool,
    pub evidence_digest_sha256_hex: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventOutboxRecord {
    pub event_id: String,
    pub account_id: String,
    pub event_type: String,
    pub schema_version: String,
    pub aggregate_type: String,
    pub aggregate_id: String,
    pub aggregate_sequence: u64,
    pub producer_id: String,
    pub source_event_id: Option<String>,
    pub correlation_id: String,
    pub payload_digest_sha256_hex: String,
    pub sensitivity: u8,
    pub data: Value,
    pub published: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestStatusProjection {
    pub account_id: String,
    pub request_id: String,
    pub state: RequestState,
    pub revision: u64,
    pub operation_id: Option<String>,
    pub correlation_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdempotentRequestInput<'a> {
    pub account_id: &'a str,
    pub principal_id: &'a str,
    pub route_key: &'a str,
    pub idempotency_key: &'a str,
    pub request_digest_sha256_hex: &'a str,
    pub candidate_request_id: &'a str,
    pub correlation_id: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiIdempotencyEntry {
    pub account_id: String,
    pub principal_id: String,
    pub route_key: String,
    pub idempotency_key: String,
    pub request_digest_sha256_hex: String,
    pub request_id: String,
}

#[derive(Clone, Debug, Default)]
pub struct ControlPlaneStore {
    devices: HashMap<String, DeviceRegistryRecord>,
    operations: HashMap<String, OperationJournalRecord>,
    attempts: HashMap<String, OperationAttemptRecord>,
    command_ids: HashSet<String>,
    op_lease_fences: HashSet<(String, u64)>,
    evidence: Vec<OperationEvidenceRecord>,
    outbox: Vec<EventOutboxRecord>,
    outbox_source_dedupe: HashSet<(String, String, String)>,
    aggregate_sequences: HashMap<(String, String, String), u64>,
    request_projections: HashMap<(String, String), RequestStatusProjection>,
    idempotency: HashMap<(String, String, String, String), ApiIdempotencyEntry>,
}

impl ControlPlaneStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn enroll_device(&mut self, record: DeviceRegistryRecord) -> Result<(), ControlPlaneError> {
        if record.credential_generation == 0 || record.credential_generation > MAX_JSON_SAFE_INT {
            return Err(ControlPlaneError::IntegerOutOfRange);
        }
        if record.revocation_epoch > MAX_JSON_SAFE_INT {
            return Err(ControlPlaneError::IntegerOutOfRange);
        }
        self.devices.insert(record.device_id.clone(), record);
        Ok(())
    }

    pub fn revoke_device(
        &mut self,
        account_id: &str,
        device_id: &str,
        correlation_id: &str,
    ) -> Result<u64, ControlPlaneError> {
        let dev = self
            .devices
            .get_mut(device_id)
            .ok_or_else(|| ControlPlaneError::NotFound(device_id.to_string()))?;
        if dev.account_id != account_id {
            return Err(ControlPlaneError::NotFound(device_id.to_string()));
        }
        dev.revocation_epoch = dev
            .revocation_epoch
            .checked_add(1)
            .filter(|v| *v <= MAX_JSON_SAFE_INT)
            .ok_or(ControlPlaneError::IntegerOutOfRange)?;
        dev.lifecycle_state = DeviceLifecycleState::Revoked;
        let new_epoch = dev.revocation_epoch;

        self.append_outbox_event(
            account_id,
            "device.revoked",
            "1",
            "device",
            device_id,
            "device-registry",
            None,
            correlation_id,
            0,
            serde_json::json!({
                "device_id": device_id,
                "revocation_epoch": new_epoch
            }),
        )?;
        Ok(new_epoch)
    }

    pub fn register_idempotent_request(
        &mut self,
        input: IdempotentRequestInput<'_>,
    ) -> Result<(String, bool), ControlPlaneError> {
        let key = (
            input.account_id.to_string(),
            input.principal_id.to_string(),
            input.route_key.to_string(),
            input.idempotency_key.to_string(),
        );
        if let Some(existing) = self.idempotency.get(&key) {
            if existing.request_digest_sha256_hex != input.request_digest_sha256_hex {
                return Err(ControlPlaneError::Conflict(
                    "idempotency key reused with different request payload".into(),
                ));
            }
            return Ok((existing.request_id.clone(), true));
        }

        let proj = RequestStatusProjection {
            account_id: input.account_id.to_string(),
            request_id: input.candidate_request_id.to_string(),
            state: RequestState::Accepted,
            revision: 1,
            operation_id: None,
            correlation_id: input.correlation_id.to_string(),
        };
        self.request_projections.insert(
            (
                input.account_id.to_string(),
                input.candidate_request_id.to_string(),
            ),
            proj,
        );
        self.idempotency.insert(
            key,
            ApiIdempotencyEntry {
                account_id: input.account_id.to_string(),
                principal_id: input.principal_id.to_string(),
                route_key: input.route_key.to_string(),
                idempotency_key: input.idempotency_key.to_string(),
                request_digest_sha256_hex: input.request_digest_sha256_hex.to_string(),
                request_id: input.candidate_request_id.to_string(),
            },
        );
        Ok((input.candidate_request_id.to_string(), false))
    }

    pub fn record_authorized_operation(
        &mut self,
        op: OperationJournalRecord,
    ) -> Result<(), ControlPlaneError> {
        let dev = self
            .devices
            .get(&op.target_device_id)
            .ok_or_else(|| ControlPlaneError::NotFound(op.target_device_id.clone()))?;
        if dev.account_id != op.account_id {
            return Err(ControlPlaneError::Forbidden(
                "cross-account device target rejected".into(),
            ));
        }
        if dev.lifecycle_state != DeviceLifecycleState::Ready {
            return Err(ControlPlaneError::InvalidState(
                "device is not ready".into(),
            ));
        }
        if dev.credential_generation != op.target_credential_generation
            || dev.revocation_epoch != op.revocation_epoch
        {
            return Err(ControlPlaneError::Conflict(
                "device credential generation or revocation epoch mismatch".into(),
            ));
        }
        if self.operations.contains_key(&op.operation_id) {
            return Err(ControlPlaneError::Conflict("duplicate operation_id".into()));
        }
        self.operations.insert(op.operation_id.clone(), op);
        Ok(())
    }

    pub fn create_fenced_attempt(
        &mut self,
        attempt: OperationAttemptRecord,
    ) -> Result<(), ControlPlaneError> {
        let op = self
            .operations
            .get_mut(&attempt.operation_id)
            .ok_or_else(|| ControlPlaneError::NotFound(attempt.operation_id.clone()))?;
        if matches!(
            op.current_status,
            OperationStatus::SucceededVerified | OperationStatus::Cancelled
        ) {
            return Err(ControlPlaneError::InvalidState(
                "cannot dispatch attempt for terminal operation".into(),
            ));
        }
        if self.command_ids.contains(&attempt.command_id) {
            return Err(ControlPlaneError::Conflict("duplicate command_id".into()));
        }
        let fence_key = (
            attempt.operation_id.clone(),
            attempt.worker_lease_generation,
        );
        if self.op_lease_fences.contains(&fence_key) {
            return Err(ControlPlaneError::Conflict(
                "worker_lease_generation already fenced for this operation".into(),
            ));
        }

        self.command_ids.insert(attempt.command_id.clone());
        self.op_lease_fences.insert(fence_key);
        op.current_status = OperationStatus::Dispatched;
        self.attempts.insert(attempt.attempt_id.clone(), attempt);
        Ok(())
    }

    /// Applies an `OperationResult` + evidence from a device agent, enforcing Invariant 5 & 6:
    /// - `Succeeded` requires independently verified evidence;
    /// - `Unknown` or `side_effect_may_have_occurred` requires reconciliation (never blind retry).
    pub fn record_operation_result(
        &mut self,
        account_id: &str,
        attempt_id: &str,
        outcome: ReportedOutcome,
        side_effect_may_have_occurred: bool,
        evidence_records: Vec<OperationEvidenceRecord>,
        request_id: Option<&str>,
    ) -> Result<OperationStatus, ControlPlaneError> {
        let attempt = self
            .attempts
            .get_mut(attempt_id)
            .ok_or_else(|| ControlPlaneError::NotFound(attempt_id.to_string()))?;
        let op_id = attempt.operation_id.clone();
        let op = self
            .operations
            .get_mut(&op_id)
            .ok_or_else(|| ControlPlaneError::NotFound(op_id.clone()))?;
        if op.account_id != account_id {
            return Err(ControlPlaneError::Forbidden(
                "account mismatch on operation result".into(),
            ));
        }

        if outcome == ReportedOutcome::Succeeded
            && !evidence_records.iter().any(|ev| {
                ev.independently_verified
                    && ev.operation_id == op_id
                    && ev.attempt_id == attempt_id
                    && ev.account_id == account_id
            })
        {
            return Err(ControlPlaneError::MissingEvidence);
        }

        for ev in evidence_records {
            self.evidence.push(ev);
        }

        attempt.side_effect_may_have_occurred = side_effect_may_have_occurred;
        let (new_attempt_status, new_op_status, new_req_state) = match outcome {
            ReportedOutcome::Succeeded => (
                AttemptStatus::Completed,
                OperationStatus::SucceededVerified,
                RequestState::CompletedVerified,
            ),
            ReportedOutcome::Unknown => (
                AttemptStatus::ReconciliationRequired,
                OperationStatus::ReconciliationRequired,
                RequestState::ReconciliationRequired,
            ),
            ReportedOutcome::Failed if side_effect_may_have_occurred => (
                AttemptStatus::ReconciliationRequired,
                OperationStatus::ReconciliationRequired,
                RequestState::ReconciliationRequired,
            ),
            ReportedOutcome::Failed => (
                AttemptStatus::Failed,
                OperationStatus::Failed,
                RequestState::Failed,
            ),
            ReportedOutcome::Cancelled if side_effect_may_have_occurred => (
                AttemptStatus::ReconciliationRequired,
                OperationStatus::ReconciliationRequired,
                RequestState::ReconciliationRequired,
            ),
            ReportedOutcome::Cancelled => (
                AttemptStatus::Cancelled,
                OperationStatus::Cancelled,
                RequestState::Cancelled,
            ),
        };

        attempt.attempt_status = new_attempt_status;
        op.current_status = new_op_status;
        let correlation_id = op.correlation_id.clone();

        if let Some(req_id) = request_id
            && let Some(proj) = self
                .request_projections
                .get_mut(&(account_id.to_string(), req_id.to_string()))
        {
            proj.revision = proj.revision.saturating_add(1);
            proj.state = new_req_state;
            proj.operation_id = Some(op_id.clone());
        }

        self.append_outbox_event(
            account_id,
            "operation.outcome.recorded",
            "1",
            "operation",
            &op_id,
            "coordinator-control-plane",
            Some(attempt_id.to_string()),
            &correlation_id,
            0,
            serde_json::json!({
                "operation_id": op_id,
                "attempt_id": attempt_id,
                "status": new_op_status,
                "side_effect_may_have_occurred": side_effect_may_have_occurred
            }),
        )?;

        Ok(new_op_status)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn append_outbox_event(
        &mut self,
        account_id: &str,
        event_type: &str,
        schema_version: &str,
        aggregate_type: &str,
        aggregate_id: &str,
        producer_id: &str,
        source_event_id: Option<String>,
        correlation_id: &str,
        sensitivity: u8,
        data: Value,
    ) -> Result<Option<String>, ControlPlaneError> {
        if let Some(ref src_id) = source_event_id {
            let dedupe_key = (
                account_id.to_string(),
                producer_id.to_string(),
                src_id.clone(),
            );
            if !self.outbox_source_dedupe.insert(dedupe_key) {
                return Ok(None);
            }
        }
        let canonical =
            canonical_json(&data).map_err(|e| ControlPlaneError::Serialization(e.to_string()))?;
        let digest_hex = sha256_hex(&canonical);
        let seq_key = (
            account_id.to_string(),
            aggregate_type.to_string(),
            aggregate_id.to_string(),
        );
        let next_seq = self.aggregate_sequences.get(&seq_key).copied().unwrap_or(0) + 1;
        self.aggregate_sequences.insert(seq_key, next_seq);

        let event_id = format!("evt-{aggregate_type}-{aggregate_id}-{next_seq}");
        self.outbox.push(EventOutboxRecord {
            event_id: event_id.clone(),
            account_id: account_id.to_string(),
            event_type: event_type.to_string(),
            schema_version: schema_version.to_string(),
            aggregate_type: aggregate_type.to_string(),
            aggregate_id: aggregate_id.to_string(),
            aggregate_sequence: next_seq,
            producer_id: producer_id.to_string(),
            source_event_id,
            correlation_id: correlation_id.to_string(),
            payload_digest_sha256_hex: digest_hex,
            sensitivity,
            data,
            published: false,
        });
        Ok(Some(event_id))
    }

    pub fn request_status(
        &self,
        account_id: &str,
        request_id: &str,
    ) -> Option<&RequestStatusProjection> {
        self.request_projections
            .get(&(account_id.to_string(), request_id.to_string()))
    }

    pub fn outbox(&self) -> &[EventOutboxRecord] {
        &self.outbox
    }

    pub fn operation(&self, operation_id: &str) -> Option<&OperationJournalRecord> {
        self.operations.get(operation_id)
    }

    pub fn device(&self, device_id: &str) -> Option<&DeviceRegistryRecord> {
        self.devices.get(device_id)
    }
}
