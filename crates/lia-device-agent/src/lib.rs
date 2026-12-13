//! Local persistence and cryptographic primitives for the first P5 device-agent slice.
//! This crate is not a complete protobuf verifier or production security boundary.

pub mod conversation;
#[cfg(target_os = "linux")]
pub mod hyprland;
#[cfg(target_os = "linux")]
pub mod ipc;
#[cfg(test)]
mod presentation_client_tests;
#[cfg(target_os = "linux")]
pub mod presentation_policy;
#[cfg(target_os = "linux")]
pub mod runtime;
pub mod signatures;
mod store;
mod time;

pub use store::{
    AgentStore, AttemptCompletion, CommandClaims, EffectPermit, EvidenceRecord, LeaseClaims,
    LeaseConsumption, ObservedOutcome, OperationClaims, OperationOutcomeState, StoreError,
    SystemTrustedClock, TrustedClock, UserPreferenceRecord,
};
