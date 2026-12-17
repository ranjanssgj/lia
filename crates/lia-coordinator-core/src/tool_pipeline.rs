//! Versioned Tool Registry v1 projection and proposal validation pipeline (`TOOL-01`).
//! Reference: docs/p4/tools/tool-validation-pipeline-v1.md and tool-registry-v1.schema.json.

use crate::context_broker::{DataLocality, RetentionClass, Sensitivity};
use crate::signing::{canonical_json, sha256, sha256_hex};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum RiskTier {
    R0 = 0,
    R1 = 1,
    R2 = 2,
    R3 = 3,
    R4 = 4,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LifecycleState {
    Active,
    Deprecated,
    Disabled,
    Removed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationType {
    Observe,
    Subscribe,
    Control,
    Configure,
    Verify,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfirmationPolicy {
    Never,
    WhenPolicyRequires,
    Always,
    OwnerDefined,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SideEffectClass {
    ReadOnly,
    LocalMutation,
    ExternalMutation,
    PhysicalEffect,
    ConfigurationChange,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdempotencyClass {
    IdempotentTargetState,
    ProviderIdempotencyKey,
    DeduplicateByOperationId,
    NonIdempotent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolCapabilityBinding {
    pub capability_id: String,
    pub capability_schema_version: u32,
    pub adapter_class: String,
    pub operation_type: OperationType,
    pub resource_types: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolPermissionSpec {
    pub required_scopes: Vec<String>,
    pub minimum_risk_tier: RiskTier,
    pub confirmation_policy: ConfirmationPolicy,
    #[serde(default)]
    pub purpose_constraints: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolExecutionSpec {
    #[serde(default)]
    pub side_effect_class: Option<SideEffectClass>,
    pub idempotency_class: IdempotencyClass,
    pub maximum_attempts: u32,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    pub reconciliation_method: String,
    pub verification_method: String,
    pub cancellation_points: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolDataGovernanceSpec {
    pub maximum_sensitivity: Sensitivity,
    pub locality: DataLocality,
    pub retention_class: RetentionClass,
    pub provider_egress_allowed: bool,
    #[serde(default)]
    pub egress_policy_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolLifecycleSpec {
    pub state: LifecycleState,
    pub introduced_in: String,
    pub deprecated: bool,
    #[serde(default)]
    pub replacement_tool_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolRegistryEntry {
    pub tool_id: String,
    pub schema_version: u32,
    pub title: String,
    pub description: String,
    #[serde(default)]
    pub usage_constraints: Vec<String>,
    pub capability: ToolCapabilityBinding,
    pub input_schema_uri: String,
    pub output_schema_uri: String,
    pub permission: ToolPermissionSpec,
    pub execution: ToolExecutionSpec,
    pub data_governance: ToolDataGovernanceSpec,
    pub lifecycle: ToolLifecycleSpec,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolPipelineError {
    DuplicateTool(String),
    InvalidRegistryEntry(String),
    UnknownTool(String),
    RegistryRevisionMismatch,
    ToolNotProjected(String),
    MalformedProposal(String),
    StaleManifest,
    StaleResource,
    CrossAccountOrDeviceMismatch,
    PermissionDenied(String),
    ApprovalDigestMismatch,
}

impl fmt::Display for ToolPipelineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateTool(id) => write!(f, "duplicate tool entry: {id}"),
            Self::InvalidRegistryEntry(msg) => write!(f, "invalid registry entry: {msg}"),
            Self::UnknownTool(id) => write!(f, "unknown tool: {id}"),
            Self::RegistryRevisionMismatch => write!(f, "tool registry revision mismatch"),
            Self::ToolNotProjected(id) => {
                write!(
                    f,
                    "tool {id} is not available in current invocation projection"
                )
            }
            Self::MalformedProposal(msg) => write!(f, "malformed tool proposal: {msg}"),
            Self::StaleManifest => write!(f, "device capability manifest is stale or expired"),
            Self::StaleResource => write!(f, "target resource generation is stale"),
            Self::CrossAccountOrDeviceMismatch => {
                write!(f, "resource or account ownership mismatch")
            }
            Self::PermissionDenied(msg) => write!(f, "permission denied: {msg}"),
            Self::ApprovalDigestMismatch => write!(f, "approval operation digest mismatch"),
        }
    }
}

impl std::error::Error for ToolPipelineError {}

#[derive(Clone, Debug, Default)]
pub struct ToolRegistry {
    pub revision: u64,
    entries: HashMap<(String, u32), ToolRegistryEntry>,
    allowed_fields: HashMap<(String, u32), HashSet<String>>,
}

impl ToolRegistry {
    pub fn new(revision: u64) -> Self {
        Self {
            revision,
            entries: HashMap::new(),
            allowed_fields: HashMap::new(),
        }
    }

    pub fn register(
        &mut self,
        entry: ToolRegistryEntry,
        allowed_argument_fields: Option<HashSet<String>>,
    ) -> Result<(), ToolPipelineError> {
        if entry.tool_id.trim().is_empty()
            || entry.schema_version == 0
            || entry.execution.maximum_attempts == 0
            || entry.execution.maximum_attempts > 20
        {
            return Err(ToolPipelineError::InvalidRegistryEntry(
                entry.tool_id.clone(),
            ));
        }
        let key = (entry.tool_id.clone(), entry.schema_version);
        if self.entries.contains_key(&key) {
            return Err(ToolPipelineError::DuplicateTool(entry.tool_id));
        }
        self.entries.insert(key.clone(), entry);
        if let Some(fields) = allowed_argument_fields {
            self.allowed_fields.insert(key, fields);
        }
        Ok(())
    }

    pub fn get(&self, tool_id: &str, schema_version: u32) -> Option<&ToolRegistryEntry> {
        self.entries.get(&(tool_id.to_string(), schema_version))
    }

    /// Filters registered tools down to only those valid for this exact invocation.
    pub fn project_for_invocation(
        &self,
        input: &InvocationProjectionContext,
        now_us: i64,
    ) -> Result<Vec<ToolRegistryEntry>, ToolPipelineError> {
        if now_us >= input.manifest_valid_until_us {
            return Err(ToolPipelineError::StaleManifest);
        }
        let mut projected = Vec::new();
        for entry in self.entries.values() {
            if entry.lifecycle.state != LifecycleState::Active || entry.lifecycle.deprecated {
                continue;
            }
            let cap_supported = input
                .supported_capabilities
                .get(&entry.capability.capability_id)
                .is_some_and(|ver| *ver == entry.capability.capability_schema_version);
            if !cap_supported {
                continue;
            }
            if entry.data_governance.locality < input.required_locality
                || entry.data_governance.maximum_sensitivity < input.package_sensitivity
            {
                continue;
            }
            if !entry
                .permission
                .required_scopes
                .iter()
                .all(|scope| input.granted_scopes.contains(scope))
            {
                continue;
            }
            projected.push(entry.clone());
        }
        projected.sort_by(|a, b| a.tool_id.cmp(&b.tool_id));
        Ok(projected)
    }

    /// Validates a completed untrusted proposal against schema, manifest, resource ownership,
    /// canonical operation digest, and live permission authority.
    pub fn validate_proposal(
        &self,
        proposal: &UntrustedToolCallProposal,
        invocation: &InvocationProjectionContext,
        resource: &BoundResourceState,
        permission_oracle: &impl PermissionAuthorityOracle,
        now_us: i64,
    ) -> Result<ValidatedToolDispatch, ToolPipelineError> {
        if proposal.registry_revision != self.revision {
            return Err(ToolPipelineError::RegistryRevisionMismatch);
        }
        if now_us >= invocation.manifest_valid_until_us {
            return Err(ToolPipelineError::StaleManifest);
        }

        let projected = self.project_for_invocation(invocation, now_us)?;
        let entry = projected
            .into_iter()
            .find(|e| {
                e.tool_id == proposal.tool_id && e.schema_version == proposal.tool_schema_version
            })
            .ok_or_else(|| ToolPipelineError::ToolNotProjected(proposal.tool_id.clone()))?;

        if proposal.arguments_json.len() > invocation.max_argument_bytes {
            return Err(ToolPipelineError::MalformedProposal(
                "arguments exceed bounded size limit".into(),
            ));
        }

        let parsed_args: Value = serde_json::from_str(&proposal.arguments_json)
            .map_err(|e| ToolPipelineError::MalformedProposal(format!("invalid JSON: {e}")))?;
        let obj = parsed_args.as_object().ok_or_else(|| {
            ToolPipelineError::MalformedProposal("tool arguments must be a JSON object".into())
        })?;

        if let Some(allowed) = self
            .allowed_fields
            .get(&(entry.tool_id.clone(), entry.schema_version))
        {
            for key in obj.keys() {
                if !allowed.contains(key) {
                    return Err(ToolPipelineError::MalformedProposal(format!(
                        "unexpected argument field: {key}"
                    )));
                }
            }
        }

        // Check resource ownership, type, and freshness
        if resource.account_id != invocation.account_id
            || resource.owning_device_id != invocation.target_device_id
        {
            return Err(ToolPipelineError::CrossAccountOrDeviceMismatch);
        }
        if !entry
            .capability
            .resource_types
            .iter()
            .any(|rt| rt == &resource.resource_type)
        {
            return Err(ToolPipelineError::MalformedProposal(
                "resource type is not supported by tool capability".into(),
            ));
        }
        if resource.resource_generation != proposal.expected_resource_generation
            || now_us >= resource.fresh_until_us
        {
            return Err(ToolPipelineError::StaleResource);
        }

        let canonical_args = canonical_json(&parsed_args)
            .map_err(|e| ToolPipelineError::MalformedProposal(e.to_string()))?;
        let arguments_sha256 = sha256(&canonical_args);
        let arguments_sha256_hex = sha256_hex(&canonical_args);

        let digest_input = serde_json::json!({
            "account_id": &invocation.account_id,
            "target_device_id": &invocation.target_device_id,
            "capability_id": &entry.capability.capability_id,
            "capability_schema_version": entry.capability.capability_schema_version,
            "resource_type": &resource.resource_type,
            "resource_id": &resource.resource_id,
            "resource_generation": &resource.resource_generation,
            "arguments_sha256": &arguments_sha256_hex,
            "purpose": &invocation.purpose,
            "policy_version": invocation.policy_version,
            "revocation_epoch": invocation.revocation_epoch
        });
        let op_digest_bytes = canonical_json(&digest_input)
            .map_err(|e| ToolPipelineError::MalformedProposal(e.to_string()))?;
        let operation_digest_sha256 = sha256_hex(&op_digest_bytes);

        let decision = permission_oracle.authorize_operation(
            &invocation.account_id,
            &entry.capability.capability_id,
            entry.permission.minimum_risk_tier,
            &invocation.purpose,
            &operation_digest_sha256,
            invocation.policy_version,
            invocation.revocation_epoch,
        )?;

        if entry.permission.confirmation_policy == ConfirmationPolicy::Always
            && decision.approved_operation_digest.as_deref() != Some(&operation_digest_sha256)
        {
            return Err(ToolPipelineError::ApprovalDigestMismatch);
        }

        Ok(ValidatedToolDispatch {
            tool_id: entry.tool_id,
            tool_schema_version: entry.schema_version,
            capability_id: entry.capability.capability_id,
            capability_schema_version: entry.capability.capability_schema_version,
            risk_tier: decision.effective_risk_tier,
            grant_id: decision.grant_id,
            confirmation_id: decision.confirmation_id,
            canonical_arguments_json: canonical_args,
            arguments_sha256,
            arguments_sha256_hex,
            operation_digest_sha256,
            input_schema_uri: entry.input_schema_uri,
        })
    }
}

#[derive(Clone, Debug)]
pub struct InvocationProjectionContext {
    pub account_id: String,
    pub target_device_id: String,
    pub purpose: String,
    pub policy_version: u64,
    pub revocation_epoch: u64,
    pub manifest_revision: u64,
    pub manifest_valid_until_us: i64,
    pub supported_capabilities: HashMap<String, u32>,
    pub granted_scopes: HashSet<String>,
    pub required_locality: DataLocality,
    pub package_sensitivity: Sensitivity,
    pub max_argument_bytes: usize,
}

#[derive(Clone, Debug)]
pub struct UntrustedToolCallProposal {
    pub registry_revision: u64,
    pub tool_id: String,
    pub tool_schema_version: u32,
    pub arguments_json: String,
    pub expected_resource_generation: String,
}

#[derive(Clone, Debug)]
pub struct BoundResourceState {
    pub account_id: String,
    pub owning_device_id: String,
    pub resource_type: String,
    pub resource_id: String,
    pub resource_generation: String,
    pub observed_revision: String,
    pub fresh_until_us: i64,
}

#[derive(Clone, Debug)]
pub struct PermissionDecision {
    pub grant_id: String,
    pub confirmation_id: Option<String>,
    pub effective_risk_tier: RiskTier,
    pub approved_operation_digest: Option<String>,
}

pub trait PermissionAuthorityOracle {
    #[allow(clippy::too_many_arguments)]
    fn authorize_operation(
        &self,
        account_id: &str,
        capability_id: &str,
        minimum_risk_tier: RiskTier,
        purpose: &str,
        operation_digest_sha256: &str,
        expected_policy_version: u64,
        expected_revocation_epoch: u64,
    ) -> Result<PermissionDecision, ToolPipelineError>;
}

#[derive(Clone, Debug)]
pub struct ValidatedToolDispatch {
    pub tool_id: String,
    pub tool_schema_version: u32,
    pub capability_id: String,
    pub capability_schema_version: u32,
    pub risk_tier: RiskTier,
    pub grant_id: String,
    pub confirmation_id: Option<String>,
    pub canonical_arguments_json: Vec<u8>,
    pub arguments_sha256: [u8; 32],
    pub arguments_sha256_hex: String,
    pub operation_digest_sha256: String,
    pub input_schema_uri: String,
}
