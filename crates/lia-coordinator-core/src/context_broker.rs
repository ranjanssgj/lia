//! Governed Context Package v1 assembly, canonical digesting, and dispatch verification.
//! Reference: docs/p4/context/context-package-v1.md and context-package-v1.schema.json.

use crate::signing::{canonical_json, sha256_hex};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Sensitivity {
    S0,
    S1,
    S2,
    S3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataLocality {
    LocalOnly,
    ApprovedRegion,
    AnyApprovedRegion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetentionClass {
    Transient,
    TaskScoped,
    ApprovedPersistent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrincipalType {
    User,
    Service,
    Device,
    DelegatedTask,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopeType {
    Account,
    Project,
    Task,
    Device,
    Session,
    ExternalProvider,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextItemKind {
    Fact,
    ConversationExcerpt,
    TaskState,
    DocumentExtract,
    Observation,
    UserPreference,
    DerivedSummary,
    ToolResult,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrustClass {
    TrustedInstruction,
    UserContent,
    UntrustedExternalData,
    VerifiedSystemFact,
    Inferred,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrincipalRef {
    pub principal_id: String,
    pub principal_type: PrincipalType,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopeRef {
    pub scope_type: ScopeType,
    pub scope_reference: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstructionBundleRef {
    pub bundle_id: String,
    pub revision: String,
    pub digest_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataGovernance {
    pub sensitivity: Sensitivity,
    pub locality: DataLocality,
    pub retention_class: RetentionClass,
    pub egress_decision_id: Option<String>,
    pub permitted_provider_ids: Vec<String>,
    #[serde(default)]
    pub raw_capture_included: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenBudget {
    pub maximum_input_tokens: u64,
    pub maximum_output_tokens: u64,
    pub maximum_tool_cycles: u64,
    pub deadline_at: String,
    pub deadline_at_us: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceReference {
    pub reference_id: String,
    pub owner_domain: String,
    pub scope_type: ScopeType,
    pub scope_reference: String,
    pub revision: String,
    pub digest_sha256: String,
    pub sensitivity: Sensitivity,
    pub access_decision_id: String,
    #[serde(default)]
    pub provenance_reference: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextItem {
    pub item_id: String,
    pub kind: ContextItemKind,
    pub source_reference_ids: Vec<String>,
    pub content_reference: String,
    pub digest_sha256: String,
    pub trust_class: TrustClass,
    pub sensitivity: Sensitivity,
    pub purpose: String,
    #[serde(default)]
    pub valid_until_us: Option<i64>,
    #[serde(default)]
    pub derivation_parent_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextPackageV1 {
    pub context_id: String,
    pub revision: u64,
    pub principal: PrincipalRef,
    pub purpose: String,
    pub scope: ScopeRef,
    pub assembled_at: String,
    pub expires_at: String,
    pub expires_at_us: i64,
    pub instruction_bundle: InstructionBundleRef,
    pub data_governance: DataGovernance,
    pub token_budget: TokenBudget,
    pub source_references: Vec<SourceReference>,
    pub items: Vec<ContextItem>,
    pub digest_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContextBrokerError {
    Canonicalization(String),
    DigestMismatch,
    Expired,
    UnresolvedSourceReference(String),
    ScopeExpansionDenied(String),
    SecretRejected,
    RawCaptureRejected,
    SourceRevokedOrStale(String),
    EgressDenied(String),
    SensitivityExceeded,
}

impl fmt::Display for ContextBrokerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Canonicalization(e) => write!(f, "context canonicalization failed: {e}"),
            Self::DigestMismatch => write!(f, "context package digest mismatch"),
            Self::Expired => write!(f, "context package or item has expired"),
            Self::UnresolvedSourceReference(id) => write!(f, "unresolved source reference: {id}"),
            Self::ScopeExpansionDenied(msg) => write!(f, "scope expansion denied: {msg}"),
            Self::SecretRejected => write!(f, "S3 secret material is forbidden in context"),
            Self::RawCaptureRejected => {
                write!(f, "raw capture is excluded without explicit authorization")
            }
            Self::SourceRevokedOrStale(id) => {
                write!(f, "source reference revoked, deleted, or stale: {id}")
            }
            Self::EgressDenied(msg) => write!(f, "provider egress denied: {msg}"),
            Self::SensitivityExceeded => write!(f, "item sensitivity exceeds package envelope"),
        }
    }
}

impl std::error::Error for ContextBrokerError {}

/// Live source-owner oracle consulted before provider dispatch so revoked,
/// tombstoned, or updated sources block egress even after package assembly.
pub trait SourceAccessOracle {
    fn check_source_current(
        &self,
        source: &SourceReference,
        principal: &PrincipalRef,
        purpose: &str,
    ) -> Result<(), String>;
}

/// Target provider profile evaluated against governance rules at dispatch time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderDispatchTarget {
    pub provider_id: String,
    pub locality: DataLocality,
    pub retention_class: RetentionClass,
    pub training_use_permitted: bool,
    pub allow_raw_capture_explicit: bool,
}

impl ContextPackageV1 {
    /// Computes the canonical JCS SHA-256 hex digest with top-level `digest_sha256` omitted.
    pub fn compute_digest_sha256(&self) -> Result<String, ContextBrokerError> {
        let mut value = serde_json::to_value(self)
            .map_err(|e| ContextBrokerError::Canonicalization(e.to_string()))?;
        if let Some(obj) = value.as_object_mut() {
            obj.remove("digest_sha256");
        }
        let bytes = canonical_json(&value)
            .map_err(|e| ContextBrokerError::Canonicalization(e.to_string()))?;
        Ok(sha256_hex(&bytes))
    }

    /// Seals `digest_sha256` after validating structural, scope, secret, and closure invariants.
    pub fn seal(mut self, now_us: i64) -> Result<Self, ContextBrokerError> {
        self.validate_invariants(now_us)?;
        self.digest_sha256 = self.compute_digest_sha256()?;
        Ok(self)
    }

    /// Verifies canonical digest, expiry, closure, non-transitive scope, and governance rules.
    pub fn verify(&self, now_us: i64) -> Result<(), ContextBrokerError> {
        let expected = self.compute_digest_sha256()?;
        if expected != self.digest_sha256 {
            return Err(ContextBrokerError::DigestMismatch);
        }
        self.validate_invariants(now_us)
    }

    /// Verifies package, rechecks source access/tombstones with owner oracle, and enforces provider egress.
    pub fn authorize_dispatch(
        &self,
        now_us: i64,
        oracle: &impl SourceAccessOracle,
        target: &ProviderDispatchTarget,
    ) -> Result<(), ContextBrokerError> {
        self.verify(now_us)?;

        if self.data_governance.raw_capture_included && !target.allow_raw_capture_explicit {
            return Err(ContextBrokerError::RawCaptureRejected);
        }

        if target.training_use_permitted {
            return Err(ContextBrokerError::EgressDenied(
                "provider permits training use".into(),
            ));
        }

        // Locality cannot weaken relative to package governance (LocalOnly < ApprovedRegion < AnyApprovedRegion).
        if target.locality > self.data_governance.locality {
            return Err(ContextBrokerError::EgressDenied(
                "provider locality is weaker than package governance".into(),
            ));
        }

        if self.data_governance.locality == DataLocality::LocalOnly
            && target.locality != DataLocality::LocalOnly
        {
            return Err(ContextBrokerError::EgressDenied(
                "local_only context cannot egress remotely".into(),
            ));
        }

        if target.locality != DataLocality::LocalOnly {
            if self.data_governance.egress_decision_id.is_none() {
                return Err(ContextBrokerError::EgressDenied(
                    "remote egress requires explicit egress_decision_id".into(),
                ));
            }
            if !self
                .data_governance
                .permitted_provider_ids
                .iter()
                .any(|id| id == &target.provider_id)
            {
                return Err(ContextBrokerError::EgressDenied(format!(
                    "provider {} is not in permitted_provider_ids",
                    target.provider_id
                )));
            }
        }

        if target.retention_class != RetentionClass::Transient
            && self.data_governance.retention_class == RetentionClass::Transient
        {
            return Err(ContextBrokerError::EgressDenied(
                "provider retention exceeds transient package policy".into(),
            ));
        }

        for src in &self.source_references {
            oracle
                .check_source_current(src, &self.principal, &self.purpose)
                .map_err(|_| ContextBrokerError::SourceRevokedOrStale(src.reference_id.clone()))?;
        }

        Ok(())
    }

    fn validate_invariants(&self, now_us: i64) -> Result<(), ContextBrokerError> {
        if self.scope.scope_type == ScopeType::ExternalProvider {
            return Err(ContextBrokerError::ScopeExpansionDenied(
                "package scope cannot be external_provider".into(),
            ));
        }
        if now_us >= self.expires_at_us || now_us >= self.token_budget.deadline_at_us {
            return Err(ContextBrokerError::Expired);
        }
        if self.data_governance.sensitivity == Sensitivity::S3 {
            return Err(ContextBrokerError::SecretRejected);
        }
        if self.data_governance.raw_capture_included {
            return Err(ContextBrokerError::RawCaptureRejected);
        }

        let mut refs_by_id: HashMap<&str, &SourceReference> = HashMap::new();
        for src in &self.source_references {
            if src.sensitivity == Sensitivity::S3 {
                return Err(ContextBrokerError::SecretRejected);
            }
            if src.sensitivity > self.data_governance.sensitivity {
                return Err(ContextBrokerError::SensitivityExceeded);
            }
            if src.access_decision_id.trim().is_empty() {
                return Err(ContextBrokerError::SourceRevokedOrStale(
                    src.reference_id.clone(),
                ));
            }
            check_non_transitive_scope(&self.scope, src)?;
            refs_by_id.insert(src.reference_id.as_str(), src);
        }

        for item in &self.items {
            if item.sensitivity == Sensitivity::S3 {
                return Err(ContextBrokerError::SecretRejected);
            }
            if item.sensitivity > self.data_governance.sensitivity {
                return Err(ContextBrokerError::SensitivityExceeded);
            }
            if let Some(valid_until) = item.valid_until_us
                && now_us >= valid_until
            {
                return Err(ContextBrokerError::Expired);
            }
            if item.source_reference_ids.is_empty() {
                return Err(ContextBrokerError::UnresolvedSourceReference(
                    item.item_id.clone(),
                ));
            }
            let mut seen = HashSet::new();
            for ref_id in &item.source_reference_ids {
                if !seen.insert(ref_id.as_str()) {
                    return Err(ContextBrokerError::UnresolvedSourceReference(
                        ref_id.clone(),
                    ));
                }
                let Some(src) = refs_by_id.get(ref_id.as_str()) else {
                    return Err(ContextBrokerError::UnresolvedSourceReference(
                        ref_id.clone(),
                    ));
                };
                if item.sensitivity < src.sensitivity {
                    // Item cannot downgrade sensitivity below its underlying source.
                    return Err(ContextBrokerError::SensitivityExceeded);
                }
            }
        }

        Ok(())
    }
}

fn check_non_transitive_scope(
    pkg_scope: &ScopeRef,
    src: &SourceReference,
) -> Result<(), ContextBrokerError> {
    if src.scope_type == pkg_scope.scope_type {
        if src.scope_reference != pkg_scope.scope_reference {
            return Err(ContextBrokerError::ScopeExpansionDenied(format!(
                "source {} belongs to different scope reference",
                src.reference_id
            )));
        }
        return Ok(());
    }

    // Account-scoped package must never broaden a project/task/device/session-scoped item.
    if pkg_scope.scope_type == ScopeType::Account {
        return Err(ContextBrokerError::ScopeExpansionDenied(format!(
            "cannot embed {:?}-scoped source {} into account-scoped package",
            src.scope_type, src.reference_id
        )));
    }

    // Narrower scopes (task/project/session/device) can only reference Account-level
    // shared context or exact-matching narrower scopes (not another project/task/device).
    match src.scope_type {
        ScopeType::Account => Ok(()),
        _ => Err(ContextBrokerError::ScopeExpansionDenied(format!(
            "incompatible scope {:?} for {:?} package",
            src.scope_type, pkg_scope.scope_type
        ))),
    }
}
