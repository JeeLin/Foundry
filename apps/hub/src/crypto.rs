//! Symmetric encryption for provider credentials stored in Hub SQLite.
//!
//! The master key lives only on disk in the Hub data directory (mode 0600),
//! never in the database or in logs. Stored values are
//! `v1:<hex nonce>:<hex ciphertext+tag>`.

use crate::api::AppError;
use rand::rngs::OsRng;
use rand::RngCore;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305};
use std::path::Path;

const KEY_FILE_NAME: &str = "credential-master.key";
const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 12;
const PREFIX: &str = "v1";

#[derive(Clone)]
pub struct CredentialCipher {
    key: LessSafeKey,
}

fn hex_encode(bytes: &[u8]) -> String {
    hex::encode(bytes)
}

fn hex_decode(value: &str) -> Result<Vec<u8>, AppError> {
    hex::decode(value)
        .map_err(|_| crate::api::internal_error("credential payload is not valid hex"))
}

fn restrict_key_permissions(path: &Path) -> Result<(), AppError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|error| AppError::Internal(error.to_string()))?;
    }
    Ok(())
}

fn load_or_create_key(key_path: &Path) -> Result<Vec<u8>, AppError> {
    if key_path.exists() {
        let raw = std::fs::read(key_path).map_err(|error| {
            crate::api::internal_error(format!("cannot read master key: {error}"))
        })?;
        restrict_key_permissions(key_path)?;
        let key = if raw.len() == KEY_LEN {
            raw
        } else {
            let text = String::from_utf8(raw)
                .map_err(|_| crate::api::internal_error("master key is not valid hex"))?;
            hex_decode(text.trim())?
        };
        if key.len() != KEY_LEN {
            return Err(crate::api::internal_error(
                "master key has the wrong length",
            ));
        }
        return Ok(key);
    }
    let mut key = vec![0u8; KEY_LEN];
    OsRng.fill_bytes(&mut key);
    let encoded = hex_encode(&key);
    write_new_key(key_path, encoded.as_bytes())?;
    Ok(key)
}

fn write_new_key(path: &Path, contents: &[u8]) -> Result<(), AppError> {
    if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|error| {
            crate::api::internal_error(format!("cannot create data directory: {error}"))
        })?;
    }
    // Create with 0600 from the start so the secret never exists with default
    // umask permissions; also overwrite an existing key file only atomically.
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .map_err(|error| {
                crate::api::internal_error(format!("cannot create master key file: {error}"))
            })?;
        std::io::Write::write_all(&mut file, contents).map_err(|error| {
            crate::api::internal_error(format!("cannot write master key: {error}"))
        })?;
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, contents).map_err(|error| {
            crate::api::internal_error(format!("cannot write master key: {error}"))
        })?;
    }
    restrict_key_permissions(path)
}

impl CredentialCipher {
    pub fn new(key_bytes: &[u8]) -> Result<Self, AppError> {
        let unbound = UnboundKey::new(&CHACHA20_POLY1305, key_bytes)
            .map_err(|_| crate::api::internal_error("invalid credential master key"))?;
        Ok(Self {
            key: LessSafeKey::new(unbound),
        })
    }

    pub fn from_data_dir(dir: &Path) -> Result<Self, AppError> {
        let key = load_or_create_key(&dir.join(KEY_FILE_NAME))?;
        Self::new(&key)
    }

    pub fn encrypt(&self, plaintext: &str) -> Result<String, AppError> {
        self.seal(plaintext.as_bytes())
    }

    fn seal(&self, bytes: &[u8]) -> Result<String, AppError> {
        let mut nonce = [0u8; NONCE_LEN];
        OsRng.fill_bytes(&mut nonce);
        let mut buffer = bytes.to_vec();
        let nonce_value = Nonce::assume_unique_for_key(nonce);
        // In-memory buffers cannot exceed ring's 2^36-byte sealing limit.
        let sealed = self
            .key
            .seal_in_place_append_tag(nonce_value, Aad::empty(), &mut buffer);
        let failure = crate::api::internal_error("credential encryption failed");
        sealed.map_err(|_| failure)?;
        Ok(format!(
            "{PREFIX}:{}:{}",
            hex_encode(&nonce),
            hex_encode(&buffer)
        ))
    }

    pub fn decrypt(&self, encoded: &str) -> Result<String, AppError> {
        let mut parts = encoded.split(':');
        let version = parts.next().unwrap_or_default();
        let nonce_hex = parts.next().unwrap_or_default();
        let body_hex = parts.next().unwrap_or_default();
        if version != PREFIX
            || parts.next().is_some()
            || nonce_hex.is_empty()
            || body_hex.is_empty()
        {
            return Err(crate::api::internal_error(
                "credential payload has an invalid format",
            ));
        }
        let nonce_bytes = hex_decode(nonce_hex)?;
        if nonce_bytes.len() != NONCE_LEN {
            return Err(crate::api::internal_error(
                "credential nonce has an invalid length",
            ));
        }
        let mut buffer = hex_decode(body_hex)?;
        let mut nonce_array = [0u8; NONCE_LEN];
        nonce_array.copy_from_slice(&nonce_bytes);
        let plaintext = self
            .key
            .open_in_place(
                Nonce::assume_unique_for_key(nonce_array),
                Aad::empty(),
                &mut buffer,
            )
            .map_err(|_| crate::api::internal_error("credential decryption failed"))?;
        String::from_utf8(plaintext.to_vec())
            .map_err(|_| crate::api::internal_error("credential plaintext is not valid UTF-8"))
    }
}

/// Masked label shown in lists and settings instead of the secret itself.
pub fn credential_hint(plaintext: &str) -> String {
    let trimmed = plaintext.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let prefix: String = trimmed.chars().take(3).collect();
    format!("{prefix}… 已保存")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn round_trip_and_randomized_nonces() {
        let cipher = CredentialCipher::new(&[7u8; KEY_LEN]).unwrap();
        let first = cipher.encrypt("sk-secret-value").unwrap();
        let second = cipher.encrypt("sk-secret-value").unwrap();
        assert_ne!(first, second);
        assert!(!first.contains("sk-secret-value"));
        assert_eq!(cipher.decrypt(&first).unwrap(), "sk-secret-value");
        assert_eq!(cipher.decrypt(&second).unwrap(), "sk-secret-value");
        assert!(!cipher.encrypt("").unwrap().is_empty());
        assert_eq!(cipher.decrypt(&cipher.encrypt("").unwrap()).unwrap(), "");
    }

    #[test]
    fn wrong_key_or_tampering_fails_closed() {
        let cipher = CredentialCipher::new(&[1u8; KEY_LEN]).unwrap();
        let other = CredentialCipher::new(&[2u8; KEY_LEN]).unwrap();
        let sealed = cipher.encrypt("token").unwrap();
        assert!(other.decrypt(&sealed).is_err());

        let parts: Vec<&str> = sealed.split(':').collect();
        assert_eq!(parts.len(), 3);
        let mut body = hex_decode(parts[2]).unwrap();
        body[0] ^= 0xff;
        let tampered = format!("v1:{}:{}", parts[1], hex_encode(&body));
        assert!(cipher.decrypt(&tampered).is_err());

        assert!(cipher.decrypt("").is_err());
        assert!(cipher.decrypt("v1:zz:00").is_err());
        assert!(cipher.decrypt("v1:00:zz").is_err());
        assert!(cipher.decrypt("v2:000000000000000000000000:0011").is_err());
        assert!(cipher.decrypt("v1:00:0011:extra").is_err());
        assert!(cipher.decrypt("v1::0011").is_err());
        assert!(cipher.decrypt("v1:00:").is_err());
        assert!(cipher.decrypt("v1:abcd:0011").is_err());
        // A validly sealed non-UTF8 payload fails UTF-8 decoding on decrypt.
        let binary = cipher.seal(&[0xff, 0xfe]).unwrap();
        assert!(cipher.decrypt(&binary).is_err());
    }

    #[test]
    fn key_file_is_generated_with_0600_and_reused() {
        let dir = crate::db::temp_dir("crypto-key");
        let cipher = CredentialCipher::from_data_dir(&dir).unwrap();
        let sealed = cipher.encrypt("my-credential").unwrap();
        let reopened = CredentialCipher::from_data_dir(&dir).unwrap();
        assert_eq!(reopened.decrypt(&sealed).unwrap(), "my-credential");
        let key_path = dir.join(KEY_FILE_NAME);
        let mode = std::fs::metadata(&key_path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);

        // A hex-encoded file with a trailing newline and looser mode is
        // normalized back to raw bytes and 0600 permissions.
        let raw = std::fs::read_to_string(&key_path).unwrap();
        std::fs::write(&key_path, format!("{raw}\n")).unwrap();
        std::fs::set_permissions(&key_path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let again = CredentialCipher::from_data_dir(&dir).unwrap();
        assert_eq!(again.decrypt(&sealed).unwrap(), "my-credential");
        assert_eq!(
            std::fs::metadata(&key_path).unwrap().permissions().mode() & 0o777,
            0o600
        );

        // Raw binary key file is accepted as-is.
        std::fs::write(&key_path, [5u8; KEY_LEN]).unwrap();
        assert!(CredentialCipher::from_data_dir(&dir).is_ok());

        // Wrong length or non-hex text is rejected.
        std::fs::write(&key_path, "00".repeat(40)).unwrap();
        assert!(CredentialCipher::from_data_dir(&dir).is_err());
        std::fs::write(&key_path, b"too short").unwrap();
        assert!(CredentialCipher::from_data_dir(&dir).is_err());
        // Non-UTF8 text key file fails hex text decoding.
        std::fs::write(&key_path, [0xffu8, 0xfeu8]).unwrap();
        assert!(CredentialCipher::from_data_dir(&dir).is_err());
        // A directory where the key file should be cannot be read as a file.
        std::fs::remove_file(&key_path).unwrap();
        std::fs::create_dir(&key_path).unwrap();
        assert!(CredentialCipher::from_data_dir(&dir).is_err());
        std::fs::remove_dir(&key_path).unwrap();

        // Deterministic I/O failures for permission and write paths.
        assert!(restrict_key_permissions(Path::new("/proc/1/status")).is_err());
        assert!(write_new_key(Path::new("/dev/full"), b"key").is_err());
        assert!(write_new_key(Path::new("/proc/1/no-such-dir/key"), b"key").is_err());
        assert!(write_new_key(&dir, b"key").is_err());
        assert!(write_new_key(Path::new(""), b"key").is_err());
        std::fs::write(&key_path, "not-hex!").unwrap();
        assert!(CredentialCipher::from_data_dir(&dir).is_err());
        assert!(CredentialCipher::new(&[1u8; 8]).is_err());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn invalid_data_dir_path_is_an_error() {
        let dir = crate::db::temp_dir("crypto-bad-dir");
        let file = dir.join("file");
        std::fs::write(&file, b"x").unwrap();
        assert!(CredentialCipher::from_data_dir(&file).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn credential_hint_never_returns_full_secret() {
        assert_eq!(credential_hint("sk-123456"), "sk-… 已保存");
        assert_eq!(credential_hint("abc"), "abc… 已保存");
        assert_eq!(credential_hint("   "), "");
        assert_eq!(credential_hint(""), "");
    }
}
