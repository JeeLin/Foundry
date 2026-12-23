use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256};

#[derive(Clone)]
pub struct KeyPair {
    signing: SigningKey,
}

/// SHA-256 fingerprint of an ed25519 public key, hex encoded.
pub fn fingerprint_for(public_key: &VerifyingKey) -> String {
    let mut hasher = Sha256::new();
    hasher.update(public_key.to_bytes());
    hex::encode(hasher.finalize())
}

/// Fingerprint of a hex-encoded ed25519 public key.
pub fn fingerprint_hex(public_key_hex: &str) -> Result<String, String> {
    let bytes =
        hex::decode(public_key_hex).map_err(|error| format!("invalid public key: {error}"))?;
    let bytes: [u8; 32] = bytes
        .try_into()
        .map_err(|_| "invalid public key length".to_string())?;
    let key =
        VerifyingKey::from_bytes(&bytes).map_err(|error| format!("invalid public key: {error}"))?;
    Ok(fingerprint_for(&key))
}

impl KeyPair {
    pub fn generate() -> Self {
        let mut bytes = [0u8; 32];
        OsRng.fill_bytes(&mut bytes);
        Self::from_bytes(bytes)
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self {
            signing: SigningKey::from_bytes(&bytes),
        }
    }

    pub fn private_hex(&self) -> String {
        hex::encode(self.signing.to_bytes())
    }

    pub fn public_hex(&self) -> String {
        hex::encode(self.signing.verifying_key().to_bytes())
    }

    pub fn fingerprint(&self) -> String {
        fingerprint_for(&self.signing.verifying_key())
    }

    /// Sign a message and return the hex-encoded signature.
    pub fn sign(&self, message: &[u8]) -> String {
        hex::encode(self.signing.sign(message).to_bytes())
    }
}

/// Verify a hex-encoded ed25519 signature against a hex-encoded public key.
pub fn verify(public_key_hex: &str, message: &[u8], signature_hex: &str) -> Result<bool, String> {
    let public_bytes =
        hex::decode(public_key_hex).map_err(|error| format!("invalid public key: {error}"))?;
    let public_bytes: [u8; 32] = public_bytes
        .try_into()
        .map_err(|_| "invalid public key length".to_string())?;
    let key = VerifyingKey::from_bytes(&public_bytes)
        .map_err(|error| format!("invalid public key: {error}"))?;
    let signature_bytes =
        hex::decode(signature_hex).map_err(|error| format!("invalid signature: {error}"))?;
    let signature = Signature::from_slice(&signature_bytes)
        .map_err(|error| format!("invalid signature: {error}"))?;
    Ok(key.verify(message, &signature).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_pair_is_stable_and_has_fingerprint() {
        let key = KeyPair::from_bytes([7u8; 32]);
        let same = KeyPair::from_bytes([7u8; 32]);
        assert_eq!(key.private_hex(), same.private_hex());
        assert_eq!(key.public_hex(), same.public_hex());
        assert_eq!(key.fingerprint(), same.fingerprint());
        assert_eq!(key.fingerprint().len(), 64);
    }

    #[test]
    fn generated_key_pair_has_expected_encoded_lengths() {
        let key = KeyPair::generate();
        assert_eq!(key.private_hex().len(), 64);
        assert_eq!(key.public_hex().len(), 64);
    }

    #[test]
    fn signatures_verify_only_for_the_right_key_and_message() {
        let key = KeyPair::from_bytes([9u8; 32]);
        let other = KeyPair::from_bytes([10u8; 32]);
        let signature = key.sign(b"join:token");
        assert_eq!(
            verify(&key.public_hex(), b"join:token", &signature),
            Ok(true)
        );
        assert_eq!(
            verify(&other.public_hex(), b"join:token", &signature),
            Ok(false)
        );
        assert_eq!(
            verify(&key.public_hex(), b"join:other", &signature),
            Ok(false)
        );
        assert!(verify("not-hex", b"join:token", &signature).is_err());
        assert!(verify(&key.public_hex(), b"join:token", "not-hex").is_err());
        assert!(verify("aa", b"join:token", &signature).is_err());
        assert!(verify(&key.public_hex(), b"join:token", "aa").is_err());
        // 32 bytes that do not decompress to a curve point.
        let not_a_point = format!("02{}", "00".repeat(31));
        assert!(verify(&not_a_point, b"join:token", &signature).is_err());
    }

    #[test]
    fn fingerprint_hex_validates_public_keys() {
        let key = KeyPair::from_bytes([7u8; 32]);
        assert_eq!(fingerprint_hex(&key.public_hex()), Ok(key.fingerprint()));
        assert!(fingerprint_hex("not-hex").is_err());
        assert!(fingerprint_hex("aa").is_err());
        assert!(fingerprint_hex(&format!("02{}", "00".repeat(31))).is_err());
    }
}
