//! Device keypair, public-key fingerprint and hello signing.
//!
//! Private key bytes never leave the node process: [`KeyPair`] keeps the
//! signing key private and its [`std::fmt::Debug`] implementation redacts it.
//! Hub-side code only ever sees [`VerifyingKey`], [`fingerprint`] and
//! [`Signature`].

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand_core::OsRng;
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

/// Errors returned when parsing keys/signatures or reading the key store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityError {
    /// Byte sequence is not a valid Ed25519 public key.
    InvalidPublicKey,
    /// Byte sequence is not a valid Ed25519 signature.
    InvalidSignature,
    /// Byte sequence is not a valid Ed25519 signing key.
    InvalidSigningKey,
    /// Persistent key store could not be created, read, or is world-readable.
    KeyStore(String),
}

impl fmt::Display for IdentityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPublicKey => write!(f, "invalid Ed25519 public key"),
            Self::InvalidSignature => write!(f, "invalid Ed25519 signature"),
            Self::InvalidSigningKey => write!(f, "invalid Ed25519 signing key"),
            Self::KeyStore(msg) => write!(f, "device key store error: {msg}"),
        }
    }
}

impl std::error::Error for IdentityError {}

/// A device's Ed25519 keypair. The signing key is private; no API exposes its
/// bytes.
pub struct KeyPair {
    signing: SigningKey,
}

impl Clone for KeyPair {
    fn clone(&self) -> Self {
        Self {
            signing: self.signing.clone(),
        }
    }
}

impl fmt::Debug for KeyPair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyPair")
            .field("signing", &"<redacted>")
            .finish()
    }
}

impl KeyPair {
    /// Generate a fresh keypair using the operating system RNG.
    pub fn generate() -> Self {
        let mut rng = OsRng;
        Self {
            signing: SigningKey::generate(&mut rng),
        }
    }

    /// Return the public (verifying) key derived from this keypair.
    pub fn public_key(&self) -> VerifyingKey {
        self.signing.verifying_key()
    }

    /// Load the 0600-persisted signing key from `path`, or generate and store
    /// a fresh one on first use. Rejects files with permissions looser than 0600.
    pub fn load_or_generate(path: &Path) -> Result<Self, IdentityError> {
        if path.exists() {
            let mode = std::fs::metadata(path)
                .map_err(|error| IdentityError::KeyStore(error.to_string()))?
                .permissions()
                .mode()
                & 0o777;
            if mode & 0o077 != 0 {
                return Err(IdentityError::KeyStore(format!(
                    "{} has insecure permissions {mode:o}; expected 0600",
                    path.display()
                )));
            }
            let hex = std::fs::read_to_string(path)
                .map_err(|error| IdentityError::KeyStore(error.to_string()))?;
            let bytes = hex::decode(hex.trim()).map_err(|_| IdentityError::InvalidSigningKey)?;
            let array: [u8; 32] = bytes
                .try_into()
                .map_err(|_| IdentityError::InvalidSigningKey)?;
            let signing = SigningKey::from_bytes(&array);
            return Ok(Self { signing });
        }

        let key_pair = Self::generate();
        let bytes = key_pair.signing.to_bytes();
        let encoded = hex::encode(bytes);
        let parent = path.parent().unwrap_or_else(|| std::path::Path::new("."));
        std::fs::create_dir_all(parent)
            .map_err(|error| IdentityError::KeyStore(error.to_string()))?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .map_err(|error| IdentityError::KeyStore(error.to_string()))?;
        file.write_all(encoded.as_bytes())
            .map_err(|error| IdentityError::KeyStore(error.to_string()))?;
        file.flush()
            .map_err(|error| IdentityError::KeyStore(error.to_string()))?;
        file.sync_all()
            .map_err(|error| IdentityError::KeyStore(error.to_string()))?;
        Ok(key_pair)
    }
}

/// Derive a stable 32-character lowercase-hex fingerprint from a public key:
/// the first 16 bytes of `sha256(public_key_bytes)`.
pub fn fingerprint(public_key: &VerifyingKey) -> String {
    let digest = Sha256::digest(public_key.as_bytes());
    let prefix: Vec<u8> = digest.iter().take(16).copied().collect();
    hex_encode(&prefix)
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

/// Stable node identifier, derived from the same source as [`fingerprint`].
pub fn node_id(public_key: &VerifyingKey) -> String {
    fingerprint(public_key)
}

/// Sign a message with the device's private key.
pub fn sign(key_pair: &KeyPair, msg: &[u8]) -> Signature {
    key_pair.signing.sign(msg)
}

/// Verify a message/signature pair against a public key.
///
/// Malformed signatures return `false` rather than panicking.
pub fn verify(public_key: &VerifyingKey, msg: &[u8], signature: &Signature) -> bool {
    public_key.verify(msg, signature).is_ok()
}

/// Build the canonical string covered by a hello signature.
pub fn canonical_hello(node_id: &str, fingerprint: &str, capabilities: &[String]) -> String {
    format!(
        "{}|{}|{}",
        node_id,
        fingerprint,
        canonical_strings(capabilities)
    )
}

fn canonical_strings(values: &[String]) -> String {
    let mut out = String::new();
    out.push_str(&values.len().to_string());
    for value in values {
        out.push('|');
        out.push_str(&value.len().to_string());
        out.push(':');
        out.push_str(value);
    }
    out
}

/// Build the canonical string covered by a heartbeat signature. Every field
/// that affects device identity or status bookkeeping must be included.
pub fn canonical_heartbeat(
    node_id: &str,
    fingerprint: &str,
    timestamp: i64,
    node_version: &str,
    capabilities: &[String],
    load: &serde_json::Value,
    sessions: &[String],
) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}|{}",
        node_id,
        fingerprint,
        timestamp,
        node_version,
        canonical_strings(capabilities),
        load,
        canonical_strings(sessions)
    )
}

/// Fully verify a signed heartbeat from byte-level inputs, re-deriving the
/// claimed node_id and fingerprint from the public key instead of trusting the
/// heartbeat body.
pub struct HeartbeatClaim<'a> {
    pub public_key_bytes: &'a [u8],
    pub signature_bytes: &'a [u8],
    pub claimed_node_id: &'a str,
    pub claimed_fingerprint: &'a str,
    pub timestamp: i64,
    pub node_version: &'a str,
    pub capabilities: &'a [String],
    pub load: &'a serde_json::Value,
    pub sessions: &'a [String],
}

pub fn verify_heartbeat_claim(claim: &HeartbeatClaim<'_>) -> Result<bool, IdentityError> {
    let public_key = verifying_key_from_bytes(claim.public_key_bytes)?;
    let signature = signature_from_bytes(claim.signature_bytes)?;
    let expected_id = node_id(&public_key);
    let expected_fp = fingerprint(&public_key);
    if expected_id != claim.claimed_node_id || expected_fp != claim.claimed_fingerprint {
        return Ok(false);
    }
    let msg = canonical_heartbeat(
        claim.claimed_node_id,
        claim.claimed_fingerprint,
        claim.timestamp,
        claim.node_version,
        claim.capabilities,
        claim.load,
        claim.sessions,
    );
    Ok(verify(&public_key, msg.as_bytes(), &signature))
}

/// Export a public key as 32 raw bytes (for wire transport).
pub fn public_key_bytes(public_key: &VerifyingKey) -> Vec<u8> {
    public_key.to_bytes().to_vec()
}

/// Export a signature as 64 raw bytes (for wire transport).
pub fn signature_bytes(signature: &Signature) -> Vec<u8> {
    signature.to_bytes().to_vec()
}

/// Parse 32 raw bytes into a public key.
pub fn verifying_key_from_bytes(bytes: &[u8]) -> Result<VerifyingKey, IdentityError> {
    let array: [u8; 32] = bytes
        .try_into()
        .map_err(|_| IdentityError::InvalidPublicKey)?;
    VerifyingKey::from_bytes(&array).map_err(|_| IdentityError::InvalidPublicKey)
}

/// Parse 64 raw bytes into a signature.
pub fn signature_from_bytes(bytes: &[u8]) -> Result<Signature, IdentityError> {
    let array: [u8; 64] = bytes
        .try_into()
        .map_err(|_| IdentityError::InvalidSignature)?;
    Ok(Signature::from_bytes(&array))
}

/// Fully verify a hello message from byte-level inputs.
///
/// Invalid key/signature bytes produce `Err`; a well-formed but mismatched
/// signature produces `Ok(false)`.
pub fn verify_hello(
    public_key_bytes: &[u8],
    signature_bytes: &[u8],
    node_id: &str,
    fingerprint: &str,
    capabilities: &[String],
) -> Result<bool, IdentityError> {
    let public_key = verifying_key_from_bytes(public_key_bytes)?;
    let signature = signature_from_bytes(signature_bytes)?;
    let msg = canonical_hello(node_id, fingerprint, capabilities);
    Ok(verify(&public_key, msg.as_bytes(), &signature))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn other_key_pair() -> KeyPair {
        KeyPair::generate()
    }

    #[test]
    fn fingerprint_and_node_id_are_stable_equal_hex32_and_distinct() {
        let key_pair = KeyPair::generate();
        let public_key = key_pair.public_key();
        let fp = fingerprint(&public_key);
        let id = node_id(&public_key);

        assert_eq!(fp, id);
        assert_eq!(fp, fingerprint(&public_key));
        assert_eq!(id, node_id(&public_key));
        assert_eq!(fp.len(), 32);
        assert!(fp
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));

        let other_fp = fingerprint(&other_key_pair().public_key());
        assert_ne!(fp, other_fp);
    }

    #[test]
    fn generated_key_pair_signs_and_verifies() {
        let key_pair = KeyPair::generate();
        let public_key = key_pair.public_key();
        let msg = b"hello from device";
        let signature = sign(&key_pair, msg);

        assert!(verify(&public_key, msg, &signature));
        assert!(!verify(&public_key, b"tampered message", &signature));

        let mut bad_bytes = signature.to_bytes();
        bad_bytes[0] ^= 0x01;
        let bad_signature = Signature::from_bytes(&bad_bytes);
        assert!(!verify(&public_key, msg, &bad_signature));
    }

    #[test]
    fn canonical_hello_is_stable_and_order_sensitive() {
        let capabilities = vec!["acp".to_owned(), "ping".to_owned()];
        let first = canonical_hello("node-1", "abc123", &capabilities);
        assert_eq!(first, canonical_hello("node-1", "abc123", &capabilities));
        assert_eq!(first, "node-1|abc123|2|3:acp|4:ping");

        let reordered = vec!["ping".to_owned(), "acp".to_owned()];
        assert_ne!(first, canonical_hello("node-1", "abc123", &reordered));
    }

    #[test]
    fn debug_and_clone_do_not_leak_private_key() {
        let key_pair = KeyPair::generate();
        let clone = key_pair.clone();
        let public_key = key_pair.public_key();
        let msg = b"clone check";
        let signature = sign(&clone, msg);
        assert!(verify(&public_key, msg, &signature));

        let debug = format!("{key_pair:?}");
        assert!(debug.contains("KeyPair"));
        assert!(debug.contains("<redacted>"));
    }

    #[test]
    fn byte_roundtrip_and_parsing_errors() {
        let key_pair = KeyPair::generate();
        let public_key = key_pair.public_key();
        let pub_bytes = public_key_bytes(&public_key);
        assert_eq!(pub_bytes.len(), 32);
        assert_eq!(verifying_key_from_bytes(&pub_bytes).unwrap(), public_key);

        let signature = sign(&key_pair, b"byte test");
        let sig_bytes = signature_bytes(&signature);
        assert_eq!(sig_bytes.len(), 64);
        assert_eq!(signature_from_bytes(&sig_bytes).unwrap(), signature);

        assert_eq!(
            verifying_key_from_bytes(&[0u8; 31]),
            Err(IdentityError::InvalidPublicKey)
        );
        assert_eq!(
            signature_from_bytes(&[0u8; 63]),
            Err(IdentityError::InvalidSignature)
        );
    }

    #[test]
    fn identity_error_display_messages() {
        assert_eq!(
            IdentityError::InvalidPublicKey.to_string(),
            "invalid Ed25519 public key"
        );
        assert_eq!(
            IdentityError::InvalidSignature.to_string(),
            "invalid Ed25519 signature"
        );
        assert_eq!(
            IdentityError::InvalidSigningKey.to_string(),
            "invalid Ed25519 signing key"
        );
        assert_eq!(
            IdentityError::KeyStore("bad".into()).to_string(),
            "device key store error: bad"
        );
    }

    #[test]
    fn load_or_generate_reuses_key_and_rejects_loose_permissions() {
        let dir = std::env::temp_dir().join(format!(
            "af-identity-key-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("device.key");

        let first = KeyPair::load_or_generate(&path).expect("generate");
        let second = KeyPair::load_or_generate(&path).expect("reuse");
        assert_eq!(first.public_key(), second.public_key());
        let mode = std::fs::metadata(&path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
            let loaded = KeyPair::load_or_generate(&path);
            assert!(matches!(
                loaded,
                Err(IdentityError::KeyStore(ref msg)) if msg.contains("insecure permissions 644")
            ));
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn verify_heartbeat_rejects_spoofed_node_id_and_tampered_fields() {
        let key_pair = KeyPair::generate();
        let public_key = key_pair.public_key();
        let id = node_id(&public_key);
        let fp = fingerprint(&public_key);
        let caps = vec!["acp".into()];
        let load = serde_json::json!({"cpu": 1});
        let sessions = vec!["s1".into()];
        let msg = canonical_heartbeat(&id, &fp, 123, "v1", &caps, &load, &sessions);
        let signature = signature_bytes(&sign(&key_pair, msg.as_bytes()));
        let pub_bytes = public_key_bytes(&public_key);

        assert!(verify_heartbeat_claim(&HeartbeatClaim {
            public_key_bytes: &pub_bytes,
            signature_bytes: &signature,
            claimed_node_id: &id,
            claimed_fingerprint: &fp,
            timestamp: 123,
            node_version: "v1",
            capabilities: &caps,
            load: &load,
            sessions: &sessions,
        })
        .unwrap());
        assert!(!verify_heartbeat_claim(&HeartbeatClaim {
            public_key_bytes: &pub_bytes,
            signature_bytes: &signature,
            claimed_node_id: "victim",
            claimed_fingerprint: &fp,
            timestamp: 123,
            node_version: "v1",
            capabilities: &caps,
            load: &load,
            sessions: &sessions,
        })
        .unwrap());
        let tampered = serde_json::json!({"cpu": 99});
        assert!(!verify_heartbeat_claim(&HeartbeatClaim {
            public_key_bytes: &pub_bytes,
            signature_bytes: &signature,
            claimed_node_id: &id,
            claimed_fingerprint: &fp,
            timestamp: 123,
            node_version: "v1",
            capabilities: &caps,
            load: &tampered,
            sessions: &sessions,
        })
        .unwrap());
    }

    #[test]
    fn verify_hello_accepts_valid_and_rejects_tampered() {
        let key_pair = KeyPair::generate();
        let public_key = key_pair.public_key();
        let id = node_id(&public_key);
        let fp = fingerprint(&public_key);
        let caps = vec!["acp".to_owned(), "ping".to_owned()];
        let msg = canonical_hello(&id, &fp, &caps);
        let signature = sign(&key_pair, msg.as_bytes());

        let pub_bytes = public_key_bytes(&public_key);
        let sig_bytes = signature_bytes(&signature);
        assert!(verify_hello(&pub_bytes, &sig_bytes, &id, &fp, &caps).unwrap());

        let tampered_caps = vec!["acp".to_owned(), "other".to_owned()];
        assert!(!verify_hello(&pub_bytes, &sig_bytes, &id, &fp, &tampered_caps).unwrap());

        assert_eq!(
            verify_hello(&[0u8; 5], &sig_bytes, &id, &fp, &caps),
            Err(IdentityError::InvalidPublicKey)
        );
        assert_eq!(
            verify_hello(&pub_bytes, &[0u8; 5], &id, &fp, &caps),
            Err(IdentityError::InvalidSignature)
        );
    }
    #[test]
    fn canonical_encodings_bind_array_boundaries() {
        let two = vec!["acp".to_owned(), "session/list".to_owned()];
        let one = vec!["acp,session/list".to_owned()];
        assert_ne!(
            canonical_hello("n", "f", &two),
            canonical_hello("n", "f", &one)
        );
        assert_ne!(
            canonical_heartbeat("n", "f", 1, "v", &two, &serde_json::json!({}), &[]),
            canonical_heartbeat("n", "f", 1, "v", &one, &serde_json::json!({}), &[])
        );
        let sessions_two = vec!["a".to_owned(), "b".to_owned()];
        let sessions_one = vec!["a,b".to_owned()];
        assert_ne!(
            canonical_heartbeat("n", "f", 1, "v", &[], &serde_json::json!({}), &sessions_two),
            canonical_heartbeat("n", "f", 1, "v", &[], &serde_json::json!({}), &sessions_one)
        );
    }
}
