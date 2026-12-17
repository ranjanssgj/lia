use lia_coordinator_core::context_broker::{
    ContextBrokerError, ContextItem, ContextItemKind, ContextPackageV1, DataGovernance,
    DataLocality, InstructionBundleRef, PrincipalRef, PrincipalType, ProviderDispatchTarget,
    RetentionClass, ScopeRef, ScopeType, Sensitivity, SourceAccessOracle, SourceReference,
    TokenBudget, TrustClass,
};
use lia_coordinator_core::control_plane::{
    AttemptStatus, ControlPlaneError, ControlPlaneStore, DeviceLifecycleState,
    DeviceRegistryRecord, IdempotentRequestInput, OperationAttemptRecord, OperationEvidenceRecord,
    OperationJournalRecord, OperationStatus, ReportedOutcome, RequestState,
};
use lia_coordinator_core::signing::{OfflineLeaseClaims, SigningError, SigningKeyRegistry};
use lia_coordinator_core::tool_pipeline::{
    BoundResourceState, InvocationProjectionContext, PermissionAuthorityOracle, PermissionDecision,
    RiskTier, ToolPipelineError, ToolRegistry, ToolRegistryEntry, UntrustedToolCallProposal,
};
use lia_device_agent::hyprland::{
    HyprlandAdapterService, HyprlandCacheInvalidator, HyprlandError, HyprlandTransport,
    MoveOperationResult, SameDisplayMoveCommand,
};
use lia_device_agent::signatures::{verify_command, verify_lease};
use lia_device_agent::{AgentStore, CommandClaims, OperationClaims, StoreError, TrustedClock};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

struct FixedClock(i64);
impl TrustedClock for FixedClock {
    fn now_us(&self) -> Result<i64, StoreError> {
        Ok(self.0)
    }
}

struct MockSourceOracle {
    revoked_refs: HashSet<String>,
}
impl SourceAccessOracle for MockSourceOracle {
    fn check_source_current(
        &self,
        source: &SourceReference,
        _principal: &PrincipalRef,
        _purpose: &str,
    ) -> Result<(), String> {
        if self.revoked_refs.contains(&source.reference_id) {
            return Err("source revoked or tombstoned".into());
        }
        Ok(())
    }
}

struct MockPermOracle {
    expected_policy_version: u64,
    expected_revocation_epoch: u64,
    grant_id: String,
    approved_digest: Option<String>,
}
impl PermissionAuthorityOracle for MockPermOracle {
    fn authorize_operation(
        &self,
        _account_id: &str,
        capability_id: &str,
        minimum_risk_tier: RiskTier,
        _purpose: &str,
        operation_digest_sha256: &str,
        expected_policy_version: u64,
        expected_revocation_epoch: u64,
    ) -> Result<PermissionDecision, ToolPipelineError> {
        if capability_id != "desktop.window.move_same_display"
            || expected_policy_version != self.expected_policy_version
            || expected_revocation_epoch != self.expected_revocation_epoch
        {
            return Err(ToolPipelineError::PermissionDenied(
                "policy or revocation mismatch".into(),
            ));
        }
        if let Some(ref approved) = self.approved_digest
            && approved != operation_digest_sha256
        {
            return Err(ToolPipelineError::ApprovalDigestMismatch);
        }
        Ok(PermissionDecision {
            grant_id: self.grant_id.clone(),
            confirmation_id: Some("confirm-001".into()),
            effective_risk_tier: minimum_risk_tier,
            approved_operation_digest: Some(operation_digest_sha256.to_string()),
        })
    }
}

struct MockHypr {
    queries: Mutex<HashMap<String, Vec<String>>>,
    dispatches: Mutex<HashMap<String, String>>,
}
impl MockHypr {
    fn new() -> Self {
        Self {
            queries: Mutex::new(HashMap::new()),
            dispatches: Mutex::new(HashMap::new()),
        }
    }
}
impl HyprlandTransport for MockHypr {
    fn query(&self, command: &str) -> Result<String, HyprlandError> {
        let mut map = self.queries.lock().unwrap();
        let list = map
            .get_mut(command)
            .ok_or_else(|| HyprlandError::CompositorError("missing mock query".into()))?;
        if list.len() == 1 {
            Ok(list[0].clone())
        } else {
            Ok(list.remove(0))
        }
    }
    fn dispatch(&self, command: &str) -> Result<String, HyprlandError> {
        self.dispatches
            .lock()
            .unwrap()
            .get(command)
            .cloned()
            .ok_or_else(|| HyprlandError::CompositorError("missing mock dispatch".into()))
    }
}

fn sample_context(now_us: i64, scope: ScopeRef, source_scope: ScopeRef) -> ContextPackageV1 {
    ContextPackageV1 {
        context_id: "c2ed60b0-73f0-4abd-b1d4-bde617a41a67".into(),
        revision: 1,
        principal: PrincipalRef {
            principal_id: "user:alice".into(),
            principal_type: PrincipalType::User,
        },
        purpose: "user_requested_desktop_layout".into(),
        scope,
        assembled_at: "2026-12-17T10:00:00Z".into(),
        expires_at: "2026-12-17T10:02:00Z".into(),
        expires_at_us: now_us + 120_000_000,
        instruction_bundle: InstructionBundleRef {
            bundle_id: "lia.default.assistant".into(),
            revision: "1".into(),
            digest_sha256: "a".repeat(64),
        },
        data_governance: DataGovernance {
            sensitivity: Sensitivity::S1,
            locality: DataLocality::LocalOnly,
            retention_class: RetentionClass::Transient,
            egress_decision_id: None,
            permitted_provider_ids: vec![],
            raw_capture_included: false,
        },
        token_budget: TokenBudget {
            maximum_input_tokens: 4096,
            maximum_output_tokens: 512,
            maximum_tool_cycles: 2,
            deadline_at: "2026-12-17T10:02:00Z".into(),
            deadline_at_us: now_us + 120_000_000,
        },
        source_references: vec![SourceReference {
            reference_id: "ref:window-obs-1".into(),
            owner_domain: "desktop_agent".into(),
            scope_type: source_scope.scope_type,
            scope_reference: source_scope.scope_reference,
            revision: "1".into(),
            digest_sha256: "b".repeat(64),
            sensitivity: Sensitivity::S1,
            access_decision_id: "access-dec-1".into(),
            provenance_reference: Some("prov-1".into()),
        }],
        items: vec![ContextItem {
            item_id: "item-1".into(),
            kind: ContextItemKind::Observation,
            source_reference_ids: vec!["ref:window-obs-1".into()],
            content_reference: "artifact:win-obs-1".into(),
            digest_sha256: "c".repeat(64),
            trust_class: TrustClass::VerifiedSystemFact,
            sensitivity: Sensitivity::S1,
            purpose: "Identify selected window".into(),
            valid_until_us: Some(now_us + 10_000_000),
            derivation_parent_ids: vec![],
        }],
        digest_sha256: String::new(),
    }
}

#[test]
fn context_broker_enforces_digest_scope_secrets_revocation_and_egress() {
    let now_us = 1_797_501_600_000_000;
    let task_scope = ScopeRef {
        scope_type: ScopeType::Task,
        scope_reference: "task-001".into(),
    };
    let pkg = sample_context(now_us, task_scope.clone(), task_scope.clone())
        .seal(now_us)
        .unwrap();
    let local_target = ProviderDispatchTarget {
        provider_id: "local-llm".into(),
        locality: DataLocality::LocalOnly,
        retention_class: RetentionClass::Transient,
        training_use_permitted: false,
        allow_raw_capture_explicit: false,
    };
    let oracle = MockSourceOracle {
        revoked_refs: HashSet::new(),
    };
    pkg.authorize_dispatch(now_us, &oracle, &local_target)
        .unwrap();

    // Tampered digest fails closed
    let mut tampered = pkg.clone();
    tampered.purpose = "tampered".into();
    assert_eq!(
        tampered.verify(now_us),
        Err(ContextBrokerError::DigestMismatch)
    );

    // Revoked source between assembly and dispatch blocks egress
    let revoked_oracle = MockSourceOracle {
        revoked_refs: HashSet::from(["ref:window-obs-1".into()]),
    };
    assert!(matches!(
        pkg.authorize_dispatch(now_us, &revoked_oracle, &local_target),
        Err(ContextBrokerError::SourceRevokedOrStale(_))
    ));

    // Weaker provider locality fallback is rejected
    let remote_target = ProviderDispatchTarget {
        provider_id: "remote-llm".into(),
        locality: DataLocality::ApprovedRegion,
        retention_class: RetentionClass::Transient,
        training_use_permitted: false,
        allow_raw_capture_explicit: false,
    };
    assert!(matches!(
        pkg.authorize_dispatch(now_us, &oracle, &remote_target),
        Err(ContextBrokerError::EgressDenied(_))
    ));

    // Non-transitive scope: task-scoped source cannot embed in account-scoped package
    let account_pkg = sample_context(
        now_us,
        ScopeRef {
            scope_type: ScopeType::Account,
            scope_reference: "acc-1".into(),
        },
        task_scope,
    );
    assert!(matches!(
        account_pkg.seal(now_us),
        Err(ContextBrokerError::ScopeExpansionDenied(_))
    ));

    // S3 secret rejection
    let mut s3_pkg = sample_context(
        now_us,
        ScopeRef {
            scope_type: ScopeType::Account,
            scope_reference: "acc-1".into(),
        },
        ScopeRef {
            scope_type: ScopeType::Account,
            scope_reference: "acc-1".into(),
        },
    );
    s3_pkg.data_governance.sensitivity = Sensitivity::S3;
    assert_eq!(s3_pkg.seal(now_us), Err(ContextBrokerError::SecretRejected));
}

#[test]
fn tool_pipeline_and_signed_command_execute_end_to_end_across_coordinator_and_agent() {
    let now_us = 1_797_501_600_000_000;
    let clock = Arc::new(FixedClock(now_us));
    let account_id = "acc-1111";
    let device_id = "dev-linux-1";
    let window_addr = "0x55a8f2c3b1a0";

    // 1. Load real P4 tool registry fixture
    let entry: ToolRegistryEntry = serde_json::from_str(include_str!(
        "../../../docs/p4/tools/tool-registry-v1.example.json"
    ))
    .unwrap();
    let mut registry = ToolRegistry::new(1);
    registry
        .register(
            entry,
            Some(HashSet::from(["target_x".into(), "target_y".into()])),
        )
        .unwrap();

    // 2. Build invocation projection & validate untrusted proposal
    let invocation = InvocationProjectionContext {
        account_id: account_id.into(),
        target_device_id: device_id.into(),
        purpose: "user_requested_desktop_layout".into(),
        policy_version: 1,
        revocation_epoch: 0,
        manifest_revision: 1,
        manifest_valid_until_us: now_us + 60_000_000,
        supported_capabilities: HashMap::from([("desktop.window.move_same_display".into(), 1)]),
        granted_scopes: HashSet::from(["desktop.window.move".into()]),
        required_locality: DataLocality::LocalOnly,
        package_sensitivity: Sensitivity::S1,
        max_argument_bytes: 1024,
    };
    let resource = BoundResourceState {
        account_id: account_id.into(),
        owning_device_id: device_id.into(),
        resource_type: "desktop.window".into(),
        resource_id: window_addr.into(),
        resource_generation: "gen-1".into(),
        observed_revision: "1".into(),
        fresh_until_us: now_us + 10_000_000,
    };
    let perm_oracle = MockPermOracle {
        expected_policy_version: 1,
        expected_revocation_epoch: 0,
        grant_id: "grant-user-1".into(),
        approved_digest: None,
    };

    // Extra undeclared argument field fails closed
    let bad_proposal = UntrustedToolCallProposal {
        registry_revision: 1,
        tool_id: "desktop.window.move_same_display".into(),
        tool_schema_version: 1,
        arguments_json: r#"{"target_x":120,"target_y":140,"shell_cmd":"whoami"}"#.into(),
        expected_resource_generation: "gen-1".into(),
    };
    assert!(matches!(
        registry.validate_proposal(&bad_proposal, &invocation, &resource, &perm_oracle, now_us),
        Err(ToolPipelineError::MalformedProposal(_))
    ));

    // Valid proposal passes pipeline
    let valid_proposal = UntrustedToolCallProposal {
        registry_revision: 1,
        tool_id: "desktop.window.move_same_display".into(),
        tool_schema_version: 1,
        arguments_json: r#"{"target_x":120,"target_y":140}"#.into(),
        expected_resource_generation: "gen-1".into(),
    };
    let dispatch = registry
        .validate_proposal(
            &valid_proposal,
            &invocation,
            &resource,
            &perm_oracle,
            now_us,
        )
        .unwrap();

    // 3. Control plane enrolls device, tracks idempotent request, journals op & fenced attempt
    let mut cp = ControlPlaneStore::new();
    cp.enroll_device(DeviceRegistryRecord {
        device_id: device_id.into(),
        account_id: account_id.into(),
        device_kind: "linux_desktop".into(),
        lifecycle_state: DeviceLifecycleState::Ready,
        credential_generation: 1,
        revocation_epoch: 0,
        protocol_version: "1".into(),
    })
    .unwrap();
    let (req_id, replayed) = cp
        .register_idempotent_request(IdempotentRequestInput {
            account_id,
            principal_id: "user:alice",
            route_key: "POST /v1/objectives",
            idempotency_key: "idem-001",
            request_digest_sha256_hex: &dispatch.operation_digest_sha256,
            candidate_request_id: "req-001",
            correlation_id: "corr-001",
        })
        .unwrap();
    assert!(!replayed);
    assert_eq!(req_id, "req-001");

    // Conflicting idempotency reuse rejects
    assert!(matches!(
        cp.register_idempotent_request(IdempotentRequestInput {
            account_id,
            principal_id: "user:alice",
            route_key: "POST /v1/objectives",
            idempotency_key: "idem-001",
            request_digest_sha256_hex: "different-digest",
            candidate_request_id: "req-002",
            correlation_id: "corr-001",
        }),
        Err(ControlPlaneError::Conflict(_))
    ));

    let op_id = "op-001";
    let cmd_id = "cmd-001";
    let attempt_id = "att-001";
    let session_id = "sess-coord-1";

    cp.record_authorized_operation(OperationJournalRecord {
        operation_id: op_id.into(),
        account_id: account_id.into(),
        target_device_id: device_id.into(),
        target_credential_generation: 1,
        capability_id: dispatch.capability_id.clone(),
        capability_schema_version: dispatch.capability_schema_version,
        resource_type: resource.resource_type.clone(),
        resource_id: resource.resource_id.clone(),
        resource_generation: resource.resource_generation.clone(),
        arguments_sha256_hex: dispatch.arguments_sha256_hex.clone(),
        grant_reference: dispatch.grant_id.clone(),
        policy_version: 1,
        revocation_epoch: 0,
        risk_tier: dispatch.risk_tier as u8,
        current_status: OperationStatus::Authorized,
        correlation_id: "corr-001".into(),
    })
    .unwrap();

    cp.create_fenced_attempt(OperationAttemptRecord {
        attempt_id: attempt_id.into(),
        command_id: cmd_id.into(),
        operation_id: op_id.into(),
        attempt_number: 1,
        worker_lease_generation: 1,
        attempt_status: AttemptStatus::Created,
        side_effect_may_have_occurred: false,
    })
    .unwrap();

    // Duplicate worker_lease_generation on same operation is fenced out
    assert!(matches!(
        cp.create_fenced_attempt(OperationAttemptRecord {
            attempt_id: "att-dup".into(),
            command_id: "cmd-dup".into(),
            operation_id: op_id.into(),
            attempt_number: 2,
            worker_lease_generation: 1,
            attempt_status: AttemptStatus::Created,
            side_effect_may_have_occurred: false,
        }),
        Err(ControlPlaneError::Conflict(_))
    ));

    // 4. Coordinator signs CommandClaims using LIA-COMMAND-V1 Ed25519 + JCS
    let mut key_reg = SigningKeyRegistry::new();
    key_reg.register_active_key("coord-key-1", 1, [42u8; 32]);
    let coordinator_pub = key_reg.verifying_key("coord-key-1").unwrap();

    let now_iso = "2026-12-17T10:00:00Z";
    let expires_iso = "2026-12-17T10:01:00Z";
    let cmd_claims = CommandClaims {
        command_id: cmd_id.into(),
        nonce: "nonce-coord-001".into(),
        session_id: session_id.into(),
        session_sequence: 0,
        not_before: now_iso.into(),
        expires_at: expires_iso.into(),
        nonce_expires_at: expires_iso.into(),
    };
    let signed_envelope_payload = serde_json::json!({
        "command_id": cmd_claims.command_id,
        "nonce": cmd_claims.nonce,
        "session_id": cmd_claims.session_id,
        "session_sequence": cmd_claims.session_sequence,
        "not_before": cmd_claims.not_before,
        "expires_at": cmd_claims.expires_at,
        "nonce_expires_at": cmd_claims.nonce_expires_at,
        "operation_id": op_id,
        "arguments_sha256": dispatch.arguments_sha256_hex
    });
    let signed_cmd = key_reg
        .sign_command("coord-key-1", 1, &signed_envelope_payload)
        .unwrap();

    // 5. Device agent verifies coordinator's Ed25519/JCS signature & consumes nonce before effect
    verify_command(
        &coordinator_pub,
        &signed_cmd.signature,
        &signed_cmd.canonical_json,
    )
    .unwrap();

    let mut agent_store = AgentStore::open_in_memory_with_clock(clock.clone()).unwrap();
    agent_store
        .open_session(session_id, now_iso, expires_iso)
        .unwrap();
    let op_claims = OperationClaims {
        operation_id: op_id.into(),
        account_id: account_id.into(),
        target_device_id: device_id.into(),
        target_credential_generation: 1,
        capability_id: dispatch.capability_id,
        capability_schema_version: i64::from(dispatch.capability_schema_version),
        resource_type: resource.resource_type,
        resource_id: resource.resource_id,
        resource_generation: resource.resource_generation,
        expected_resource_revision: None,
        resource_observed_at: Some(now_iso.into()),
        resource_owning_device_id: Some(device_id.into()),
        arguments_schema_uri: dispatch.input_schema_uri,
        arguments_sha256: dispatch.arguments_sha256,
        grant_reference: dispatch.grant_id,
        policy_version: 1,
        revocation_epoch: 0,
        risk_tier: dispatch.risk_tier as i64,
        purpose: "user_requested_desktop_layout".into(),
        originating_task_id: Some("task-001".into()),
        received_at: now_iso.into(),
        expires_at: expires_iso.into(),
    };
    agent_store.insert_operation(&op_claims).unwrap();
    let permit = agent_store
        .consume_command_before_effect(&op_claims, &cmd_claims, attempt_id, 1, 1, now_iso)
        .unwrap();

    // 6. Device agent executes Hyprland move with independent read-back verification
    let transport = MockHypr::new();
    let pre_win = serde_json::json!({
        "address": window_addr, "mapped": true, "hidden": false,
        "at": [50, 50], "size": [800, 600],
        "workspace": {"id": 1, "name": "1"}, "monitor": 0,
        "class": "org.mozilla.firefox", "title": "PRIVATE"
    })
    .to_string();
    let post_win = serde_json::json!({
        "address": window_addr, "mapped": true, "hidden": false,
        "at": [120, 140], "size": [800, 600],
        "workspace": {"id": 1, "name": "1"}, "monitor": 0,
        "class": "org.mozilla.firefox", "title": "PRIVATE"
    })
    .to_string();
    let monitors = serde_json::json!([{
        "id": 0, "name": "DP-1", "x": 0, "y": 0, "width": 1920, "height": 1080, "reserved": [0, 40, 0, 0]
    }])
    .to_string();
    transport
        .queries
        .lock()
        .unwrap()
        .insert("j/activewindow".into(), vec![pre_win, post_win]);
    transport
        .queries
        .lock()
        .unwrap()
        .insert("j/monitors".into(), vec![monitors]);
    transport.dispatches.lock().unwrap().insert(
        format!("dispatch movewindowpixel exact 120 140,address:{window_addr}"),
        "ok".into(),
    );

    let mut adapter = HyprlandAdapterService::new(
        device_id,
        account_id,
        transport,
        HyprlandCacheInvalidator::new(),
    );
    let active = adapter
        .get_active_window(clock.as_ref(), "gen-1", true)
        .unwrap();
    let move_result = adapter
        .execute_move(
            &SameDisplayMoveCommand {
                window: active.identity.clone(),
                target_x: 120,
                target_y: 140,
                preserved_width: active.geometry.width,
                preserved_height: active.geometry.height,
                preserved_workspace: active.identity.workspace_id,
                preserved_monitor: active.identity.monitor_id,
            },
            active.geometry,
            clock.as_ref(),
            &mut agent_store,
            &permit,
        )
        .unwrap();
    assert!(matches!(
        move_result,
        MoveOperationResult::VerifiedSuccess { .. }
    ));

    // 7. Coordinator rejects Succeeded without evidence, then accepts verified evidence
    assert_eq!(
        cp.record_operation_result(
            account_id,
            attempt_id,
            ReportedOutcome::Succeeded,
            false,
            vec![],
            Some(&req_id),
        ),
        Err(ControlPlaneError::MissingEvidence)
    );

    let status = cp
        .record_operation_result(
            account_id,
            attempt_id,
            ReportedOutcome::Succeeded,
            false,
            vec![OperationEvidenceRecord {
                evidence_id: "ev-001".into(),
                operation_id: op_id.into(),
                attempt_id: attempt_id.into(),
                account_id: account_id.into(),
                source_device_id: device_id.into(),
                evidence_type: "window_geometry_observation".into(),
                verification_method: "read_back_window_geometry_and_display".into(),
                independently_verified: true,
                evidence_digest_sha256_hex: "e".repeat(64),
            }],
            Some(&req_id),
        )
        .unwrap();
    assert_eq!(status, OperationStatus::SucceededVerified);
    assert_eq!(
        cp.request_status(account_id, &req_id).unwrap().state,
        RequestState::CompletedVerified
    );
    assert_eq!(cp.outbox().len(), 1);

    // 8. Offline lease signing enforces R0/R1 and <= 5m lifetime, and interoperates with agent verify_lease
    let r3_lease = OfflineLeaseClaims {
        lease_id: "lease-bad".into(),
        issuer_id: "lia-coord".into(),
        audience: device_id.into(),
        account_id: account_id.into(),
        target_device_id: device_id.into(),
        target_credential_generation: 1,
        operation_id: "op-r3".into(),
        capability_id: "desktop.window.move_same_display".into(),
        capability_schema_version: 1,
        resource_type: "desktop.window".into(),
        resource_id: window_addr.into(),
        resource_generation: "gen-1".into(),
        resource_observed_revision: "1".into(),
        resource_observed_at: now_iso.into(),
        resource_owning_device_id: device_id.into(),
        arguments_schema_uri: "urn:lia:schema:move:v1".into(),
        arguments_sha256_hex: "f".repeat(64),
        purpose: "offline_test".into(),
        originating_task_id: None,
        grant_id: "grant-1".into(),
        policy_version: 1,
        revocation_epoch: 0,
        risk_tier: 3, // R3 forbidden in offline leases!
        nonce: "lease-nonce-1".into(),
        signing_key_generation: 1,
        issued_at_us: now_us,
        not_before_us: now_us,
        expires_at_us: now_us + 60_000_000,
    };
    assert!(matches!(
        key_reg.sign_offline_lease("coord-key-1", 1, &r3_lease),
        Err(SigningError::InvalidLeasePolicy(_))
    ));

    let mut r1_lease = r3_lease;
    r1_lease.lease_id = "lease-good".into();
    r1_lease.risk_tier = 1;
    let signed_lease = key_reg
        .sign_offline_lease("coord-key-1", 1, &r1_lease)
        .unwrap();
    verify_lease(
        &coordinator_pub,
        &signed_lease.signature,
        &signed_lease.canonical_json,
    )
    .unwrap();

    // Revoking key blocks further signing and verification
    key_reg.revoke_key("coord-key-1").unwrap();
    assert!(matches!(
        key_reg.verify_signed(&signed_lease),
        Err(SigningError::KeyRevoked(_))
    ));
}

#[test]
fn control_plane_enforces_reconciliation_revocation_and_outbox_dedupe() {
    let mut cp = ControlPlaneStore::new();
    let acc = "acc-sec";
    let dev = "dev-sec";
    cp.enroll_device(DeviceRegistryRecord {
        device_id: dev.into(),
        account_id: acc.into(),
        device_kind: "linux_desktop".into(),
        lifecycle_state: DeviceLifecycleState::Ready,
        credential_generation: 2,
        revocation_epoch: 0,
        protocol_version: "1".into(),
    })
    .unwrap();

    let (req_id, _) = cp
        .register_idempotent_request(IdempotentRequestInput {
            account_id: acc,
            principal_id: "u1",
            route_key: "POST /v1/objectives",
            idempotency_key: "k1",
            request_digest_sha256_hex: "d1",
            candidate_request_id: "r1",
            correlation_id: "c1",
        })
        .unwrap();

    cp.record_authorized_operation(OperationJournalRecord {
        operation_id: "op-rec".into(),
        account_id: acc.into(),
        target_device_id: dev.into(),
        target_credential_generation: 2,
        capability_id: "desktop.window.move_same_display".into(),
        capability_schema_version: 1,
        resource_type: "desktop.window".into(),
        resource_id: "0x1".into(),
        resource_generation: "g1".into(),
        arguments_sha256_hex: "a".repeat(64),
        grant_reference: "g-1".into(),
        policy_version: 1,
        revocation_epoch: 0,
        risk_tier: 3,
        current_status: OperationStatus::Authorized,
        correlation_id: "c1".into(),
    })
    .unwrap();
    cp.create_fenced_attempt(OperationAttemptRecord {
        attempt_id: "att-rec".into(),
        command_id: "cmd-rec".into(),
        operation_id: "op-rec".into(),
        attempt_number: 1,
        worker_lease_generation: 1,
        attempt_status: AttemptStatus::Created,
        side_effect_may_have_occurred: false,
    })
    .unwrap();

    // Timeout / failed with side_effect_may_have_occurred enters ReconciliationRequired
    let st = cp
        .record_operation_result(
            acc,
            "att-rec",
            ReportedOutcome::Failed,
            true,
            vec![],
            Some(&req_id),
        )
        .unwrap();
    assert_eq!(st, OperationStatus::ReconciliationRequired);
    assert_eq!(
        cp.request_status(acc, &req_id).unwrap().state,
        RequestState::ReconciliationRequired
    );

    // Outbox source_event_id deduplicates
    let first_evt = cp
        .append_outbox_event(
            acc,
            "device.heartbeat",
            "1",
            "device",
            dev,
            "dev-agent",
            Some("src-evt-1".into()),
            "c1",
            0,
            serde_json::json!({"ok": true}),
        )
        .unwrap();
    assert!(first_evt.is_some());
    let dup_evt = cp
        .append_outbox_event(
            acc,
            "device.heartbeat",
            "1",
            "device",
            dev,
            "dev-agent",
            Some("src-evt-1".into()),
            "c1",
            0,
            serde_json::json!({"ok": true}),
        )
        .unwrap();
    assert!(dup_evt.is_none());

    // Revoking device increments revocation_epoch and blocks new operations
    let epoch = cp.revoke_device(acc, dev, "c2").unwrap();
    assert_eq!(epoch, 1);
    assert!(matches!(
        cp.record_authorized_operation(OperationJournalRecord {
            operation_id: "op-after-revoke".into(),
            account_id: acc.into(),
            target_device_id: dev.into(),
            target_credential_generation: 2,
            capability_id: "desktop.window.move_same_display".into(),
            capability_schema_version: 1,
            resource_type: "desktop.window".into(),
            resource_id: "0x1".into(),
            resource_generation: "g2".into(),
            arguments_sha256_hex: "a".repeat(64),
            grant_reference: "g-1".into(),
            policy_version: 1,
            revocation_epoch: 0,
            risk_tier: 3,
            current_status: OperationStatus::Authorized,
            correlation_id: "c2".into(),
        }),
        Err(ControlPlaneError::InvalidState(_))
    ));
}
