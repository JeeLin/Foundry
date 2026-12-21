use ed25519_dalek::SigningKey;
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256};

#[derive(Clone)]
pub struct KeyPair {
    signing: SigningKey,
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
        let mut hasher = Sha256::new();
        hasher.update(self.signing.verifying_key().to_bytes());
        hex::encode(hasher.finalize())
    }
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
}
