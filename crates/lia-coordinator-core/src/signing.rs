//! Domain-separated Ed25519 + RFC 8785 JCS signing and key rotation registry.
//! Reference: docs/p4/security/security-profile-v1.md §4–5.

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt;

pub const COMMAND_PROFILE_ID: &str = "lia-ed25519-jcs-v1";
pub const OFFLINE_LEASE_PROFILE_ID: &str = "lia-offline-lease-ed25519-jcs-v1";
pub const MAX_OFFLINE_LEASE_LIFETIME_US: i64 = 300_000_000; // 5 minutes

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SigningError {
    Canonicalization(String),
    UnknownKey(String),
    KeyRevoked(String),
    KeyGenerationMismatch,
    InvalidPublicKey,
    InvalidSignature,
    InvalidLeasePolicy(String),
}

impl fmt::Display for SigningError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Canonicalization(e) => write!(f, "JCS canonicalization failed: {e}"),
            Self::UnknownKey(id) => write!(f, "unknown signing key: {id}"),
            Self::KeyRevoked(id) => write!(f, "signing key revoked: {id}"),
            Self::KeyGenerationMismatch => write!(f, "signing key generation mismatch"),
            Self::InvalidPublicKey => write!(f, "invalid Ed25519 public key"),
            Self::InvalidSignature => write!(f, "signature verification failed"),
            Self::InvalidLeasePolicy(msg) => write!(f, "offline lease policy violation: {msg}"),
        }
    }
}

impl std::error::Error for SigningError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyStatus {
    Active,
    OverlapVerifyOnly,
    Revoked,
}

#[derive(Clone, Debug)]
pub struct KeyRecord {
    pub key_id: String,
    pub generation: u64,
    pub status: KeyStatus,
    pub verifying_key: [u8; 32],
    signing_key: Option<[u8; 32]>,
}

/// Manages coordinator command-signing keys with versioned generation and rotation.
#[derive(Clone, Debug, Default)]
pub struct SigningKeyRegistry {
    keys: HashMap<String, KeyRecord>,
}

impl SigningKeyRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register_active_key(
        &mut self,
        key_id: impl Into<String>,
        generation: u64,
        seed: [u8; 32],
    ) {
        let key_id = key_id.into();
        let signing = SigningKey::from_bytes(&seed);
        let verifying_key = signing.verifying_key().to_bytes();
        self.keys.insert(
            key_id.clone(),
            KeyRecord {
                key_id,
                generation,
                status: KeyStatus::Active,
                verifying_key,
                signing_key: Some(seed),
            },
        );
    }

    pub fn demote_to_overlap(&mut self, key_id: &str) -> Result<(), SigningError> {
        let rec = self
            .keys
            .get_mut(key_id)
            .ok_or_else(|| SigningError::UnknownKey(key_id.to_string()))?;
        if rec.status == KeyStatus::Revoked {
            return Err(SigningError::KeyRevoked(key_id.to_string()));
        }
        rec.status = KeyStatus::OverlapVerifyOnly;
        rec.signing_key = None;
        Ok(())
    }

    pub fn revoke_key(&mut self, key_id: &str) -> Result<(), SigningError> {
        let rec = self
            .keys
            .get_mut(key_id)
            .ok_or_else(|| SigningError::UnknownKey(key_id.to_string()))?;
        rec.status = KeyStatus::Revoked;
        rec.signing_key = None;
        Ok(())
    }

    pub fn sign_command<T: Serialize>(
        &self,
        key_id: &str,
        expected_generation: u64,
        payload: &T,
    ) -> Result<SignedPayload, SigningError> {
        let rec = self.require_active_signer(key_id, expected_generation)?;
        let canonical = canonical_json(payload)?;
        let input = command_signing_input(&canonical);
        let signature = SigningKey::from_bytes(&rec).sign(&input).to_bytes();
        Ok(SignedPayload {
            profile_id: COMMAND_PROFILE_ID.into(),
            signing_key_id: key_id.to_string(),
            signing_key_generation: expected_generation,
            canonical_json: canonical,
            signature,
        })
    }

    pub fn sign_offline_lease(
        &self,
        key_id: &str,
        expected_generation: u64,
        lease: &OfflineLeaseClaims,
    ) -> Result<SignedPayload, SigningError> {
        if lease.risk_tier > 1 {
            return Err(SigningError::InvalidLeasePolicy(
                "offline leases are restricted to R0 and R1 operations".into(),
            ));
        }
        if lease.not_before_us < lease.issued_at_us || lease.expires_at_us <= lease.not_before_us {
            return Err(SigningError::InvalidLeasePolicy(
                "invalid lease validity interval".into(),
            ));
        }
        if lease.expires_at_us - lease.issued_at_us > MAX_OFFLINE_LEASE_LIFETIME_US {
            return Err(SigningError::InvalidLeasePolicy(
                "offline lease exceeds 5-minute maximum lifetime".into(),
            ));
        }
        if lease.resource_owning_device_id != lease.target_device_id {
            return Err(SigningError::InvalidLeasePolicy(
                "offline lease resource must be owned by target device".into(),
            ));
        }

        let rec = self.require_active_signer(key_id, expected_generation)?;
        let canonical = canonical_json(lease)?;
        let input = lease_signing_input(&canonical);
        let signature = SigningKey::from_bytes(&rec).sign(&input).to_bytes();
        Ok(SignedPayload {
            profile_id: OFFLINE_LEASE_PROFILE_ID.into(),
            signing_key_id: key_id.to_string(),
            signing_key_generation: expected_generation,
            canonical_json: canonical,
            signature,
        })
    }

    pub fn verify_signed(&self, signed: &SignedPayload) -> Result<(), SigningError> {
        let rec = self
            .keys
            .get(&signed.signing_key_id)
            .ok_or_else(|| SigningError::UnknownKey(signed.signing_key_id.clone()))?;
        if rec.status == KeyStatus::Revoked {
            return Err(SigningError::KeyRevoked(signed.signing_key_id.clone()));
        }
        if rec.generation != signed.signing_key_generation {
            return Err(SigningError::KeyGenerationMismatch);
        }
        let message = match signed.profile_id.as_str() {
            COMMAND_PROFILE_ID => command_signing_input(&signed.canonical_json),
            OFFLINE_LEASE_PROFILE_ID => lease_signing_input(&signed.canonical_json),
            _ => return Err(SigningError::InvalidSignature),
        };
        let key = VerifyingKey::from_bytes(&rec.verifying_key)
            .map_err(|_| SigningError::InvalidPublicKey)?;
        key.verify_strict(&message, &Signature::from_bytes(&signed.signature))
            .map_err(|_| SigningError::InvalidSignature)
    }

    pub fn verifying_key(&self, key_id: &str) -> Option<[u8; 32]> {
        self.keys
            .get(key_id)
            .filter(|rec| rec.status != KeyStatus::Revoked)
            .map(|rec| rec.verifying_key)
    }

    fn require_active_signer(
        &self,
        key_id: &str,
        expected_generation: u64,
    ) -> Result<[u8; 32], SigningError> {
        let rec = self
            .keys
            .get(key_id)
            .ok_or_else(|| SigningError::UnknownKey(key_id.to_string()))?;
        if rec.status == KeyStatus::Revoked {
            return Err(SigningError::KeyRevoked(key_id.to_string()));
        }
        if rec.generation != expected_generation {
            return Err(SigningError::KeyGenerationMismatch);
        }
        match (rec.status, rec.signing_key) {
            (KeyStatus::Active, Some(seed)) => Ok(seed),
            _ => Err(SigningError::KeyRevoked(key_id.to_string())),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedPayload {
    pub profile_id: String,
    pub signing_key_id: String,
    pub signing_key_generation: u64,
    pub canonical_json: Vec<u8>,
    pub signature: [u8; 64],
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct OfflineLeaseClaims {
    pub lease_id: String,
    pub issuer_id: String,
    pub audience: String,
    pub account_id: String,
    pub target_device_id: String,
    pub target_credential_generation: u64,
    pub operation_id: String,
    pub capability_id: String,
    pub capability_schema_version: u32,
    pub resource_type: String,
    pub resource_id: String,
    pub resource_generation: String,
    pub resource_observed_revision: String,
    pub resource_observed_at: String,
    pub resource_owning_device_id: String,
    pub arguments_schema_uri: String,
    pub arguments_sha256_hex: String,
    pub purpose: String,
    pub originating_task_id: Option<String>,
    pub grant_id: String,
    pub policy_version: u64,
    pub revocation_epoch: u64,
    pub risk_tier: u8,
    pub nonce: String,
    pub signing_key_generation: u64,
    pub issued_at_us: i64,
    pub not_before_us: i64,
    pub expires_at_us: i64,
}

pub fn canonical_json<T: Serialize>(value: &T) -> Result<Vec<u8>, SigningError> {
    serde_jcs::to_vec(value).map_err(|e| SigningError::Canonicalization(e.to_string()))
}

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    sha256(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
}

pub fn command_signing_input(canonical_payload: &[u8]) -> Vec<u8> {
    [b"LIA-COMMAND-V1\n".as_slice(), canonical_payload].concat()
}

pub fn lease_signing_input(canonical_payload: &[u8]) -> Vec<u8> {
    [b"LIA-OFFLINE-LEASE-V1\n".as_slice(), canonical_payload].concat()
}
