//! Phase 6 coordinator and control-plane core primitives for LIA.
//!
//! Implements the P4 contract engines without selecting external SaaS/DB/queue vendors:
//! - `signing`: Domain-separated Ed25519/JCS command & offline-lease signing + key rotation/revocation (`SECURITY-01`).
//! - `context_broker`: Governed Context Package v1 assembly, canonical digest, closure, scope, and egress checks (`CONTEXT-01`).
//! - `tool_pipeline`: Versioned Tool Registry v1 filtering and deterministic proposal validation (`TOOL-01`).
//! - `control_plane`: Device registry, operation journal, attempt fencing, evidence ingestion, outbox digesting, and idempotent request projections (`DB-01`, `RPC-01`, `TEMP-02`, `NATS-01`).

pub mod context_broker;
pub mod control_plane;
pub mod signing;
pub mod tool_pipeline;
