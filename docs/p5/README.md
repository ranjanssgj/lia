# P5 — First vertical slice plan

**Status:** M0–M5 complete and merged; P5 synthetic acceptance verified; see [acceptance report](acceptance-report.md). Live conformance gates remain Not Run.
**Scope:** The approved first slice in Blueprint §6, on one Linux host, one supported display and one exact Hyprland profile.
**Authority:** Blueprint v1.14.35 and P4 contract package 0.3.3 (Draft) in this branch.

**Manual commissioning:** Synthetic implementation is merged, but a user still needs to approve/import a character asset, install the pinned Godot/runtime and device-agent build, configure the target Hyprland profile, and execute the live gate procedures. Track those owner decisions and machine-specific steps in the [manual setup checklist](manual-setup.md). Synthetic status does not mean the app is commissioned on a desktop.

P5 proves one complete interaction path across presentation, conversation, fresh desktop context, current authorization, one same-display window move, truthful outcome reporting and one inspectable/deletable low-sensitivity memory. It does not establish general Linux, Windows, mobile, Home Assistant, cloud, or production-provider support.

## Readiness rule

The P4 artifacts are drafts. Coding may begin only against a named contract revision and after M0 has established a reproducible environment, fixed the OpenAPI parse defect, pinned the tools actually needed for that milestone, and retained baseline evidence. A passing structural check does not mark a conformance gate Passed. Do not start a milestone whose required owner decision is unresolved.

## Milestones and traceability

| Milestone | Outcome and likely paths | Acceptance conditions | Required gates / evidence | Depends on |
|---|---|---|---|---|
| **M0 — Agent-ready baseline** | `AGENTS.md`, root `README.md`, `.gitignore`, `CODEOWNERS`, `docs/p5/README.md`, `toolchain/`, `.github/workflows/`, `scripts/`, `testdata/`, `evidence/`; repair `docs/p4/openapi/lia-v1.yaml` | Enables agents to build from a clean checkout and know what is safe to change; no AC is claimed satisfied | CI applies Protobuf 36.2 compile, OpenAPI 3.1 bundle/parse, PostgreSQL 16.16 migration chain, SQLite 3.54.1 migration chain, JSON Schema/fixture validation and strict TypeScript check. Record tool versions, hashes and reports. Keep conformance gate statuses Not Run until their full implementation procedures are fulfilled | Selected Hyprland v0.57.2 stable for M3; migrate to Lua configuration and verify package/build provenance before the adapter proof |
| **M1 — Device-agent core** | `crates/` workspace, SQLite migrations 001–008, outcome/evidence/outbox model, lease/nonce/session-sequence ledgers, restore/reconciliation boundaries, security and digest vectors in `testdata/` | Foundation for AC-005, AC-006, AC-008, AC-009, AC-011; no end-user claim until later milestones integrate it | SQLITE-02 plus local SECURITY-01 vector subset; clean DB, upgrade, crash/restore, replay and consume-before-effect evidence | M0; Rust 1.99.1, rusqlite 0.41.1 with bundled SQLite 3.54.0, exact crypto pins and checked-in vector format |
| **M2 — Presentation IPC spike** | Threat map drafted; M2 spike implements framed JSON validation, private Unix socket endpoint, Linux peer credentials, hello/ready-gated connection state, session UUIDs, per-session user-event sequence checks, one-second maximum I/O deadline, and endpoint-restart stale-event rejection; production process-level lifecycle and resource stress remain open | Supports truthful lifecycle/capability state and user control in AC-001 and AC-010 | IPC-01 Linux subset: peer UID/PID, malformed/oversized/truncated frames, disconnect/restart, stale messages, backpressure and renderer restart evidence | M0; Ubuntu 24.04 CI is the development baseline only (not desktop support); see [M2 threat map](tasks/M2-threat-model-test-map.md) |
| **M3 — Desktop context and Hyprland adapter** | Active-window/geometry observation, capability manifest, same-display move, read-back verification and ADP harness | AC-003–AC-006, AC-008 and AC-011 | ADAPTER-01 shared cases applicable to this profile; HYPR-01, HYPR-02; Hyprland v0.57.2 build/package provenance, Lua config, fixture hashes, operation/attempt evidence, permission-denial and stale-resource results | M0, M1, M2; exact P5 reference selected as Hyprland v0.57.2 stable; migrate compositor profile to Lua and specify request/event use, work-area bounds and display checks |
| **M4 — Godot presentation** | Character lifecycle, state display, user placement/pin/lock controls, truthful animation tied to operation results; see [M4 task plan](tasks/M4-godot-presentation.md) | AC-001, AC-007, AC-010 | GODOT-01 and IPC-01 integration evidence; animation-state traces for success, denied, failed, unsupported and unknown outcomes | M2 and M3; Godot engine/export templates/plugin hashes pinned |
| **M5 — Conversation and memory loop** | Text and push-to-talk interaction; synthetic provider first; later owner-approved provider trials; persisted preference with provenance, inspect/delete; see [M5 task plan](tasks/M5-conversation-memory.md) | AC-002 and AC-009; end-to-end AC-001–AC-011 regression | MODEL-01, SPEECH-01 and MEM-01 as applicable; provider locality/retention/cancellation, interruption, restart, provenance, inspection and deletion evidence; full slice acceptance run | M1–M4; owner decisions on ASR/TTS/LLM candidates and locality rules; memory-local schema and retention policy |

M0 CI shall first report clearly scoped contract hygiene results. A passing CI job is not a P4 conformance pass; implementation gates remain Not Run until their full procedures and evidence are complete.

## Owner decisions and readiness record (15 November 2026)

PR #3 merged M0 on 15 November 2026. Its contract-hygiene workflow passed on the PR head; see [run 43625530632](https://github.com/ranjanssgj/lia/actions/runs/43625530632). GitGuardian also passed. These checks establish contract hygiene only. P4/P5 implementation gates remain Not Run, and no acceptance condition is claimed satisfied.

The owner approved this P5-local dependency profile: SQLITE-02, local SECURITY-01, Linux IPC-01, ADAPTER-01, HYPR-01/02 and GODOT-01. TEMP-01/02, NATS-01, DB-01, RPC-02 and OPS-01/02 are deferred to P6's coordinator profile, not considered passed or removed. P5 does not need Temporal, PostgreSQL coordinator services, NATS or hosted inference.

The owner deferred LIA's project license decision. No license is selected or implied, and this plan does not grant redistribution rights. The [dependency/model-weight license register](../../toolchain/LICENSE-REGISTER.md) records locked validation dependencies, including the M1 Rust lockfile, and open artifact reviews. The adopted [provider evaluation policy](provider-evaluation.md) sets egress boundaries without selecting any model/provider.

M1 core implementation is merged through PR #5; M1 follow-up tests and evidence are continuing alongside M2 on the separate IPC branch. Its planned scope and evidence boundaries are recorded in [the task plan](tasks/M1-device-agent-core.md). PR #5 CI passed the Rust and contract-hygiene jobs. M2 is tracked in draft PR #6. The local IPC primitive now tests a supervised child PID binding with a tested three-restart backoff limit, a multi-connection accept loop, state snapshot delivery/coalescing, bounded user-event queue backpressure, and separate-UID peer rejection at the authenticated accept boundary. Godot process integration, production UI-registry/permission-authority binding, probabilistic race stress and service resource high-water bounds remain open. A five-run concurrent slow-handshake/event-flood check covers eight partial-frame peers alongside a healthy reconnect; queue capacity remains two, while sustained load and target resource measurements remain open. A separate Rust adapter tests registry resolution and policy denial using synthetic dependencies; it does not dispatch actions. Bounded 60-second and five-minute coverage-guided parser fuzz runs are retained as partial evidence. The five-minute run replayed its generated corpus with coverage instrumentation and recorded 22.41% line coverage in `ipc.rs`; no coverage threshold exists, and resource-limit testing and full IPC-01 remain open. The [17 November M2 adversarial checks](../../evidence/IPC-01/2026-11-17-m2-adversarial-checks/README.md) record the local partial procedures. The [M3 Hyprland task plan](tasks/M3-hyprland-adapter.md) defines the v0.57.2/Lua profile before adapter implementation. No conformance gate or acceptance condition is marked Passed.

M2 follow-up on 17 November adds strict versioned hello, ready and state-replacement body schemas to P4 package 0.3.3 and Rust IPC validation; unknown fields, invalid state ranges and renderer-authored outcome claims fail closed. A separate-UID child reaches the authenticated accept boundary over a disposable test socket and is rejected by `SO_PEERCRED`; see [peer credential evidence](../../evidence/IPC-01/2026-11-17-m2-peer-credentials/README.md). A 64-frame ingress flood against a queue of capacity two closes at the bound; the updated 50,000-case deterministic mutation smoke uses current body schemas. A synthetic accept-loop run covers a 64-connection burst followed by 128 valid reconnects; see [stress evidence](../../evidence/IPC-01/2026-11-17-m2-accept-loop-stress/README.md). The milestone remains in progress: real Godot lifecycle binding, production authorization-boundary integration/review, sustained resource/backpressure and high-water tests, coverage triage, target resource-limit testing and complete IPC-01 remain open. M3 has not started because its M2 dependencies are not satisfied.

M2 follow-up on 18 November establishes the production presentation authorization boundary and supervisor lifecycle: `ProductionUiRegistry` provides canonical AC-010 controls (`panel.hide`, `panel.pin`, `panel.lock`, `panel.reposition`, `presentation.pause`, `presentation.resume`, `chat.input`, `chat.stop`) declaring risk tiers (R0, R1), allowed event kinds, session requirements and text bounds; `DeterministicPresentationPolicy` integrates deterministic permission authority checks; `RendererSupervisor` implements graceful `SIGTERM` termination with bounded timeout fallback to `SIGKILL` and clean zombie-free reaping on Drop; isolated churn tests verify zero file descriptor leaks across 32 rapid connection cycles; slow readers are bounded by the 1.0s I/O timeout ceiling; and adversarial parser tests cover deep nesting and invalid intensity rejection; see [18 November evidence](../../evidence/IPC-01/2026-11-18-m2-production-authorization-and-lifecycle/README.md). PR #6 is merged into `main`.

M3 follow-up on 18 November begins Hyprland v0.57.2 adapter implementation on `feat/p5-m3-hyprland-adapter`: `crates/lia-device-agent/src/hyprland/` implements active-window discovery with compile-time window title redaction, 10s reference freshness bounds, structured command allowlisting, display work-area reserved margin parsing, `AgentStore` `consume_before_effect` permit integration, independent read-back post-operation verification, capability manifest generation, asynchronous event listener cache invalidation epoch, and synthetic ADP conformance test suite (ADP-001, ADP-005, ADP-008, ADP-009, ADP-010, ADP-014, ADP-018, ADP-023, ADP-024); see [M3 adapter core evidence](../../evidence/HYPR-01/2026-11-18-m3-hyprland-adapter-core/README.md). PR #7 is merged into `main`. Full gates ADAPTER-01, HYPR-01, and HYPR-02 remain Not Run.

M4 follow-up on 22 November establishes the Godot presentation application architecture and synthetic client conformance on `feat/p5-m4-godot-presentation`: `apps/lia-presentation-godot/` implements standard Godot 4 project configuration, framed Unix stream client, strict snapshot parsing, character lifecycle state machine (AC-001), truthful outcome visual distinction for 5 outcome classes (AC-007, Invariant 8), canonical AC-010 typed user control intent generation, placement precedence lock, and session replay protection; see [M4 presentation evidence](../../evidence/GODOT-01/2026-11-22-m4-godot-presentation/README.md). PR #8 is merged into `main`. Full gates GODOT-01 and IPC-01 integration remain Not Run.

M5 follow-up on 23 November implements the conversation loop, context packaging, synthetic provider harness, and preference memory on `feat/p5-m5-conversation-memory`: SQLite migration 009 adds `local_user_preference` with foreign key and index constraints; `AgentStore` provides atomic preference persistence with mandatory turn-ID provenance (AC-009), optimistic monotonic revisions, and tombstone records in `local_deletion_tombstone`; `ContextPackage` validates canonical SHA-256 digests and 10s TTL freshness; `SyntheticModelProvider` implements deterministic replies, zero network egress (ADR-143), prompt injection refusal, and untrusted tool proposals (Invariant 1); `SyntheticSpeechProvider` provides push-to-talk transcription (AC-002) and bounded TTS duration estimation; and `ConversationCoordinator` coordinates end-to-end slice execution across text input, broker permission checks, Hyprland window movement, consume-before-effect permits, and post-operation read-back verification (AC-001–AC-011); see [MODEL-01 evidence](../../evidence/MODEL-01/2026-11-23-m5-conversation-memory/README.md), [SPEECH-01 evidence](../../evidence/SPEECH-01/2026-11-23-m5-conversation-memory/README.md), and [MEM-01 evidence](../../evidence/MEM-01/2026-11-23-m5-conversation-memory/README.md). PR #9 is merged into `main`. The P5 acceptance report is consolidated in [acceptance-report.md](acceptance-report.md). Full gates MODEL-01, SPEECH-01, and MEM-01 remain Not Run.

### Open owner decisions

| Item | Status |
|---|---|
| P5-local gate profile | Approved 15 November 2026; recorded above |
| LIA project license | Deferred by owner; no LICENSE file selected |
| Exact Hyprland build/profile | Selected by user-authorized delegation on 15 November 2026: stable v0.57.2; Lua config migration, exact package provenance and M3 proof remain open |
| Hardware tier and GPU availability | Open; needed before local LLM evaluation |
| Languages | Open; “English first, Hindi stretch” remains a proposal |
| Hosted evaluation budget and time box | Open; $20/month and two weeks remain proposals |
| Coordinator Node baseline | P6 decision; Node 24 remains the blueprint reference |

## Acceptance-condition coverage

| AC | First milestone proving it | Contract / proof focus |
|---|---|---|
| AC-001 | M4; end-to-end in M5 | lifecycle truth, presentation restoration, IPC-01, GODOT-01 |
| AC-002 | M5 | push-to-talk/text, speech, interruption, pause/end, truthful capture state; MODEL-01/SPEECH-01 |
| AC-003 | M3 | active window and supported geometry without screen-content capture; HYPR-01 |
| AC-004 | M3 | ambiguity, stale targets and unsupported destination handling; ADAPTER-01 |
| AC-005 | M1 + M3 | current authorization and no standing grant inference; SECURITY-01/ADAPTER-01 |
| AC-006 | M3 | same-display move, dimensions/workspace preserved, verified read-back; HYPR-02 |
| AC-007 | M4 | animation follows actual result and stops/changes on failure or uncertainty; GODOT-01 |
| AC-008 | M1 + M3 | no force-close; explicit non-success on stale, unsupported or failed operation; SQLITE-02/ADAPTER-01 |
| AC-009 | M1 + M5 | one permitted preference persists with provenance and supports inspection/deletion; MEM-01 |
| AC-010 | M2 + M4 | hide/reposition/pin/lock/pause/stop and placement precedence; IPC-01/GODOT-01 |
| AC-011 | M3 + M5 | declared capability envelope and honest unsupported response; ADAPTER-01/HYPR-01 |

The matrix maps the first milestone expected to prove an AC; it does not claim that any AC has passed.

## Task completion and evidence

Every task names its ACs, exact P4 contract files/revisions, gate, fixture set and expected artifacts before implementation. A task is complete when its code/documentation is reviewed, the named gate procedure has run on the pinned environment, raw redacted output and environment details are retained under `evidence/<gate>/<run-id>/`, and the relevant status record is updated. Store command, commit, OS/runtime/tool versions, contract and fixture hashes, result, failures and reviewer. Never commit credentials, private content or raw desktop/audio capture.

For CI-hosted evidence, retain immutable run URLs and downloadable reports or checksums under the evidence index. A green linter, schema parse, compile, or provider statement is not a Passed conformance gate.

## Pins and decisions

The readiness research is dated 2026-11-14. Re-verify all version facts from primary release sources immediately before creating lockfiles or toolchain files. Pin a compatible set per milestone, including code generators and runtime libraries; record exact versions and artifact hashes. Apply a documented dependency cool-down for newly published versions. Do not copy candidate versions from the research note without rechecking.

Hyprland v0.57.2 is selected for the P5 M3 reference profile; exact package/build provenance and HYPR-01/02 evidence remain open. Owner decisions remain open: hardware/GPU tier; languages; hosted evaluation budget and time box; project license; and any change to the coordinator’s Node baseline. ASR/TTS/LLM candidates remain unselected. The P5-local gate profile was approved by the owner on 15 November 2026. The approved slice is local-first; PostgreSQL, Temporal, NATS and hosted inference are not required for baseline desktop operation. Do not silently add them to the slice.

## P4/P6 status boundary

P4 gate status remains as recorded in [`docs/p4/conformance/p4-conformance-matrix.md`](../p4/conformance/p4-conformance-matrix.md), all Not Run. The owner-approved P5-local dependency profile is SQLITE-02, local SECURITY-01, Linux IPC-01, ADAPTER-01, HYPR-01/02 and GODOT-01; coordinator gates TEMP-01/02, NATS-01, DB-01, RPC-02 and OPS-01/02 are deferred to P6. P5 Linux proof does not claim Windows parity. `MOBILE-01` and `HOME-01` remain P6. P5 may use the contracts as drafts while they are verified incrementally; update versioned contracts when implementation evidence exposes a defect, preserving prior revisions where required.
