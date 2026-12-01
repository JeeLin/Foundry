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
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

#[cfg(unix)]
fn insecure_private_key_mode(path: &Path) -> Result<Option<String>, IdentityError> {
    let mode = std::fs::metadata(path)
        .map_err(|error| IdentityError::KeyStore(error.to_string()))?
        .permissions()
        .mode()
        & 0o777;
    if mode & 0o077 != 0 {
        Ok(Some(format!("{mode:o}")))
    } else {
        Ok(None)
    }
}

#[cfg(not(unix))]
fn insecure_private_key_mode(_path: &Path) -> Result<Option<String>, IdentityError> {
    Ok(None)
}

#[cfg(unix)]
fn private_key_open_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true).mode(0o600);
    options
}

#[cfg(not(unix))]
fn private_key_open_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    options
}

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
            if let Some(mode) = insecure_private_key_mode(path)? {
                return Err(IdentityError::KeyStore(format!(
                    "{} has insecure permissions {mode}; expected 0600",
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
        let mut file = private_key_open_options()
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
    hex::encode(&prefix)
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

/// Byte-level view of a signed heartbeat. The node_id is claimed on the wire;
/// the fingerprint is derived from the public key and bound into the signature,
/// so it is deliberately absent from this struct.
pub struct HeartbeatClaim<'a> {
    pub public_key_bytes: &'a [u8],
    pub signature_bytes: &'a [u8],
    pub claimed_node_id: &'a str,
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
    if expected_id != claim.claimed_node_id {
        return Ok(false);
    }
    // The fingerprint travels inside the signature (via canonical_heartbeat),
    // not as an independent wire field. Derive it here from the public key;
    // there is no claimed value to compare against.
    let fp = fingerprint(&public_key);
    let msg = canonical_heartbeat(
        claim.claimed_node_id,
        &fp,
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

/// Byte-level fields covered by an agent-scan signature. The exact canonical
/// byte layout is shared with the node's packet builder so Hub verification
/// cannot drift from what the node signed.
pub struct AgentScanFields<'a> {
    pub node_id: &'a str,
    pub fingerprint: &'a str,
    pub agent_id: &'a str,
    pub state: &'a str,
    pub capabilities: &'a [String],
    pub note: Option<&'a str>,
    pub detected_bin: Option<&'a str>,
    pub is_custom: bool,
    pub scanned_at: i64,
}

/// Encode an optional wire string as `N` (None) or `S<byte-len>:<value>`.
/// The explicit tag separates `None` from `Some("")`, and the byte length
/// makes embedded `|` unambiguous inside the value.
fn canonical_optional_string(value: Option<&str>) -> String {
    match value {
        None => "N".to_owned(),
        Some(value) => format!("S{}:{}", value.len(), value),
    }
}

/// Build the canonical string covered by an agent-scan signature.
pub fn canonical_agent_scan(fields: &AgentScanFields<'_>) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        fields.node_id,
        fields.fingerprint,
        fields.agent_id,
        fields.state,
        canonical_strings(fields.capabilities),
        canonical_optional_string(fields.note),
        canonical_optional_string(fields.detected_bin),
        fields.is_custom,
        fields.scanned_at,
        canonical_hello(fields.node_id, fields.fingerprint, fields.capabilities),
    )
}

/// Byte-level view of a signed agent-scan report. The node_id is claimed on
/// the wire; the fingerprint is derived from the public key and bound into
/// the signature, so it is deliberately absent from this struct.
pub struct AgentScanClaim<'a> {
    pub public_key: &'a [u8],
    pub signature: &'a [u8],
    pub claimed_node_id: &'a str,
    pub agent_id: &'a str,
    pub state: &'a str,
    pub capabilities: &'a [String],
    pub note: Option<&'a str>,
    pub detected_bin: Option<&'a str>,
    pub is_custom: bool,
    pub scanned_at: i64,
}

/// Fully verify a signed agent-scan report from byte-level inputs.
///
/// The claimed node id is checked against the id derived from `public_key`;
/// a mismatch is a well-formed but invalid report (`Ok(false)`). The
/// fingerprint is likewise derived rather than trusted from the wire.
pub fn verify_agent_scan(claim: &AgentScanClaim<'_>) -> Result<bool, IdentityError> {
    let public_key = verifying_key_from_bytes(claim.public_key)?;
    let signature = signature_from_bytes(claim.signature)?;
    let derived_id = node_id(&public_key);
    if derived_id != claim.claimed_node_id {
        return Ok(false);
    }
    let derived_fp = fingerprint(&public_key);
    let msg = canonical_agent_scan(&AgentScanFields {
        node_id: &derived_id,
        fingerprint: &derived_fp,
        agent_id: claim.agent_id,
        state: claim.state,
        capabilities: claim.capabilities,
        note: claim.note,
        detected_bin: claim.detected_bin,
        is_custom: claim.is_custom,
        scanned_at: claim.scanned_at,
    });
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
        let dir = test_support::TempDb::new("fd-identity-key", |_| {}).expect("create temp dir");
        let path = dir.path();

        let first = KeyPair::load_or_generate(&path).expect("generate");
        let second = KeyPair::load_or_generate(&path).expect("reuse");
        assert_eq!(first.public_key(), second.public_key());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
            let loaded = KeyPair::load_or_generate(&path);
            assert!(matches!(
                loaded,
                Err(IdentityError::KeyStore(ref msg)) if msg.contains("insecure permissions 644")
            ));
        }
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
    fn canonical_agent_scan_verification_binds_every_field_and_identity() {
        let key_pair = KeyPair::generate();
        let public_key = key_pair.public_key();
        let id = node_id(&public_key);
        let fp = fingerprint(&public_key);
        let caps = vec!["prompt/image".to_owned(), "session/list".to_owned()];
        let canonical = canonical_agent_scan(&AgentScanFields {
            node_id: &id,
            fingerprint: &fp,
            agent_id: "agent-1",
            state: "ready",
            capabilities: &caps,
            note: Some("ok"),
            detected_bin: Some("/bin/agent"),
            is_custom: true,
            scanned_at: 1234,
        });
        let signature = signature_bytes(&sign(&key_pair, canonical.as_bytes()));
        let pub_bytes = public_key_bytes(&public_key);

        let verify_with = |claimed_node_id: &str,
                           agent_id: &str,
                           state: &str,
                           capabilities: &[String],
                           note: Option<&str>,
                           detected_bin: Option<&str>,
                           is_custom: bool,
                           scanned_at: i64|
         -> bool {
            verify_agent_scan(&AgentScanClaim {
                public_key: &pub_bytes,
                signature: &signature,
                claimed_node_id,
                agent_id,
                state,
                capabilities,
                note,
                detected_bin,
                is_custom,
                scanned_at,
            })
            .expect("well-formed scan report")
        };

        // Baseline must verify; every mutation below changes exactly one
        // signed field and must fail against the unchanged signature.
        assert!(verify_with(
            &id,
            "agent-1",
            "ready",
            &caps,
            Some("ok"),
            Some("/bin/agent"),
            true,
            1234
        ));
        // node_id is claimed on the wire and checked against the public key.
        assert!(!verify_with(
            "victim",
            "agent-1",
            "ready",
            &caps,
            Some("ok"),
            Some("/bin/agent"),
            true,
            1234
        ));
        assert!(!verify_with(
            &id,
            "agent-2",
            "ready",
            &caps,
            Some("ok"),
            Some("/bin/agent"),
            true,
            1234
        ));
        assert!(!verify_with(
            &id,
            "agent-1",
            "busy",
            &caps,
            Some("ok"),
            Some("/bin/agent"),
            true,
            1234
        ));
        let other_caps = vec!["prompt/image".to_owned()];
        assert!(!verify_with(
            &id,
            "agent-1",
            "ready",
            &other_caps,
            Some("ok"),
            Some("/bin/agent"),
            true,
            1234
        ));
        assert!(!verify_with(
            &id,
            "agent-1",
            "ready",
            &caps,
            Some("tampered"),
            Some("/bin/agent"),
            true,
            1234
        ));
        assert!(!verify_with(
            &id,
            "agent-1",
            "ready",
            &caps,
            Some("ok"),
            Some("/bin/tampered"),
            true,
            1234
        ));
        assert!(!verify_with(
            &id,
            "agent-1",
            "ready",
            &caps,
            Some("ok"),
            Some("/bin/agent"),
            false,
            1234
        ));
        assert!(!verify_with(
            &id,
            "agent-1",
            "ready",
            &caps,
            Some("ok"),
            Some("/bin/agent"),
            true,
            5678
        ));

        assert_eq!(
            verify_agent_scan(&AgentScanClaim {
                public_key: &[0u8; 5],
                signature: &signature,
                claimed_node_id: &id,
                agent_id: "agent-1",
                state: "ready",
                capabilities: &caps,
                note: None,
                detected_bin: None,
                is_custom: false,
                scanned_at: 1234,
            }),
            Err(IdentityError::InvalidPublicKey)
        );
        assert_eq!(
            verify_agent_scan(&AgentScanClaim {
                public_key: &pub_bytes,
                signature: &[0u8; 5],
                claimed_node_id: &id,
                agent_id: "agent-1",
                state: "ready",
                capabilities: &caps,
                note: None,
                detected_bin: None,
                is_custom: false,
                scanned_at: 1234,
            }),
            Err(IdentityError::InvalidSignature)
        );
    }

    #[test]
    fn agent_scan_optional_fields_do_not_move_pipe_boundaries() {
        let key_pair = KeyPair::generate();
        let public_key = key_pair.public_key();
        let id = node_id(&public_key);
        let fp = fingerprint(&public_key);
        let base = AgentScanFields {
            node_id: &id,
            fingerprint: &fp,
            agent_id: "agent",
            state: "ready",
            capabilities: &[],
            note: Some("a|b"),
            detected_bin: Some("c"),
            is_custom: false,
            scanned_at: 1,
        };
        let shifted = AgentScanFields {
            note: Some("a"),
            detected_bin: Some("b|c"),
            ..base
        };
        assert_ne!(canonical_agent_scan(&base), canonical_agent_scan(&shifted));

        let signature = signature_bytes(&sign(&key_pair, canonical_agent_scan(&base).as_bytes()));
        let pub_bytes = public_key_bytes(&public_key);
        assert!(verify_agent_scan(&AgentScanClaim {
            public_key: &pub_bytes,
            signature: &signature,
            claimed_node_id: &id,
            agent_id: "agent",
            state: "ready",
            capabilities: &[],
            note: Some("a|b"),
            detected_bin: Some("c"),
            is_custom: false,
            scanned_at: 1,
        })
        .expect("original report is valid"));
        assert!(!verify_agent_scan(&AgentScanClaim {
            public_key: &pub_bytes,
            signature: &signature,
            claimed_node_id: &id,
            agent_id: "agent",
            state: "ready",
            capabilities: &[],
            note: Some("a"),
            detected_bin: Some("b|c"),
            is_custom: false,
            scanned_at: 1,
        })
        .expect("pipe-shifted report must be rejected"));
    }

    #[test]
    fn canonical_agent_scan_distinguishes_none_from_some_empty() {
        let key_pair = KeyPair::generate();
        let public_key = key_pair.public_key();
        let id = node_id(&public_key);
        let fp = fingerprint(&public_key);
        let none_fields = AgentScanFields {
            node_id: &id,
            fingerprint: &fp,
            agent_id: "agent",
            state: "ready",
            capabilities: &[],
            note: None,
            detected_bin: None,
            is_custom: false,
            scanned_at: 1,
        };
        let some_empty_fields = AgentScanFields {
            note: Some(""),
            detected_bin: Some(""),
            ..none_fields
        };
        assert_ne!(
            canonical_agent_scan(&none_fields),
            canonical_agent_scan(&some_empty_fields)
        );
        let signature = signature_bytes(&sign(
            &key_pair,
            canonical_agent_scan(&none_fields).as_bytes(),
        ));
        let pub_bytes = public_key_bytes(&public_key);
        assert!(verify_agent_scan(&AgentScanClaim {
            public_key: &pub_bytes,
            signature: &signature,
            claimed_node_id: &id,
            agent_id: "agent",
            state: "ready",
            capabilities: &[],
            note: None,
            detected_bin: None,
            is_custom: false,
            scanned_at: 1,
        })
        .expect("None report matches signed canonical"));
        assert!(!verify_agent_scan(&AgentScanClaim {
            public_key: &pub_bytes,
            signature: &signature,
            claimed_node_id: &id,
            agent_id: "agent",
            state: "ready",
            capabilities: &[],
            note: Some(""),
            detected_bin: Some(""),
            is_custom: false,
            scanned_at: 1,
        })
        .expect("Some(\"\") must not match a None signature"));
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
