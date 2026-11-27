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

/// Errors returned when parsing public keys or signatures from bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityError {
    /// Byte sequence is not a valid Ed25519 public key.
    InvalidPublicKey,
    /// Byte sequence is not a valid Ed25519 signature.
    InvalidSignature,
}

impl fmt::Display for IdentityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPublicKey => write!(f, "invalid Ed25519 public key"),
            Self::InvalidSignature => write!(f, "invalid Ed25519 signature"),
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
    format!("{}|{}|{}", node_id, fingerprint, capabilities.join(","))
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
        assert_eq!(first, "node-1|abc123|acp,ping");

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
}
