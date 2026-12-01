//! Single-user web authentication state persisted next to the Hub database.
//!
//! Web credentials are independent from node key pairs: this module never
//! signs or verifies device messages, and node keys never unlock a session.
//!
//! A pending setup token is generated exactly once. Its hash is persisted and
//! reopening leaves it untouched; the raw token cannot be recovered from the
//! hash and is therefore never written to or regenerated from the state file.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use pbkdf2::pbkdf2_hmac_array;
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const AUTH_FILE: &str = "auth.json";
const SETUP_TOKEN_FILE: &str = "setup-token.txt";
const PASSWORD_KDF_ITERATIONS: u32 = 100_000;
const MAX_FAILED_ATTEMPTS: u32 = 5;
/// Shared with HTTP `Retry-After`; changing this must update that value too.
pub const LOGIN_LOCKOUT_MS: i64 = 60_000;

/// Failures raised while loading or updating the web auth state.
#[derive(Debug)]
pub enum AuthError {
    /// The auth directory could not be resolved from the database path.
    Path(String),
    /// The auth file could not be read or written.
    Io(String),
    /// The auth file did not contain valid state.
    State(String),
    /// System randomness was unavailable.
    Random(String),
    /// Too many failed password attempts; retry after the cooldown.
    RateLocked,
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Path(msg) | Self::Io(msg) | Self::State(msg) | Self::Random(msg) => {
                write!(f, "{msg}")
            }
            Self::RateLocked => write!(f, "too many failed password attempts; retry later"),
        }
    }
}

impl std::error::Error for AuthError {}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct StoredState {
    setup_token_hash: Option<String>,
    password_salt: Option<String>,
    password_hash: Option<String>,
    sessions: Vec<StoredSession>,
    #[serde(default)]
    failed_attempts: u32,
    #[serde(default)]
    locked_until: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct StoredSession {
    token_hash: String,
    expires_at: i64,
}

/// Durable single-user auth state. Only hashes are persisted; raw passwords,
/// setup tokens and session tokens never enter the state file or logs.
#[derive(Debug)]
pub struct AuthState {
    path: PathBuf,
    state: StoredState,
    write_sequence: AtomicU64,
}

impl AuthState {
    /// Rotate a pending setup token after its plaintext file disappeared.
    /// A new hash invalidates the old raw token before the replacement is
    /// published; a configured password is never changed by this path.
    fn rotate_setup_token(&mut self) -> Result<String, AuthError> {
        if self.state.setup_token_hash.is_none() || self.password_is_configured() {
            return Err(AuthError::State(
                "cannot rotate setup token without a pending token and no password".to_owned(),
            ));
        }
        let raw_token = random_hex(32)?;
        let mut next = self.state.clone();
        next.setup_token_hash = Some(hash_token(&raw_token));
        write_state(&self.path, &next, &self.write_sequence)?;
        self.state = next;
        Ok(raw_token)
    }

    /// Open the auth state beside `db_path`, generating a setup token on first
    /// use. `now` is injected so expiry can be tested deterministically.
    pub fn open(db_path: &Path, now: i64) -> Result<(Self, String), AuthError> {
        let parent = db_path.parent().ok_or_else(|| {
            AuthError::Path(format!(
                "database path has no parent directory: {}",
                db_path.display()
            ))
        })?;
        fs::create_dir_all(parent).map_err(|error| {
            AuthError::Io(format!("cannot create {}: {error}", parent.display()))
        })?;
        let path = parent.join(AUTH_FILE);
        let mut state = match fs::read_to_string(&path) {
            Ok(text) => {
                let stored: StoredState = serde_json::from_str(&text).map_err(|error| {
                    AuthError::State(format!("invalid {}: {error}", path.display()))
                })?;
                stored
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // Fresh DB: leave the token hash empty here so the common path
                // generates the raw token exactly once and persists it.
                StoredState::default()
            }
            Err(error) => {
                return Err(AuthError::Io(format!(
                    "cannot read {}: {error}",
                    path.display()
                )));
            }
        };
        // A pending setup token is never regenerated: the hash is the only
        // persisted form, so the raw token cannot be recovered on reopen.
        // Generate one only for a fresh DB or for a torn state where setup was
        // cleared but the password install never completed.
        let has_password = state.password_salt.is_some() && state.password_hash.is_some();
        let needs_setup = state.setup_token_hash.is_none() && !has_password;
        let before = state.clone();
        let setup_token = if needs_setup {
            let raw_token = random_hex(32)?;
            state.setup_token_hash = Some(hash_token(&raw_token));
            raw_token
        } else {
            String::new()
        };
        // Common side effects for both token states: expired sessions never
        // survive an open, and a half-installed credential pair is treated as
        // unconfigured and repaired on disk before any request is served.
        prune_expired_sessions(&mut state, now);
        clear_half_installed_password(&mut state);
        // Persist only when state actually changed. Reopening an uninitialized
        // store with a pending setup token must leave the file byte-for-byte
        // unchanged, both to preserve the stored hash and to avoid pointless
        // atomic rewrites.
        if needs_setup || state != before {
            write_state(&path, &state, &AtomicU64::new(0))?;
        }
        Ok((
            Self {
                path,
                state,
                write_sequence: AtomicU64::new(0),
            },
            setup_token,
        ))
    }

    /// Consume the setup token and set the single user's password.
    /// `Ok(None)` means the token is absent or does not match.
    pub fn setup(
        &mut self,
        token: &str,
        password: &str,
        now: i64,
    ) -> Result<Option<String>, AuthError> {
        if self.state.setup_token_hash.as_deref() != Some(hash_token(token).as_str()) {
            return Ok(None);
        }
        if password.is_empty() {
            return Ok(None);
        }
        // An already installed password must not be replaced through setup, even
        // when a setup token is present. Checking configuration runs no PBKDF2:
        // presence of the stored salt/hash is enough to reject a repeat setup.
        if self.password_is_configured() {
            return Ok(None);
        }
        let session = self.install_password_and_issue(password, now)?;
        if let Err(error) = remove_setup_token_file(&self.path) {
            // The password and session are already durable. Losing the
            // plaintext token cleanup must not turn a successful setup into a
            // failure; leave the reason on stderr for the operator.
            eprintln!("hub: setup token file removal failed: {error}");
        }
        Ok(Some(session))
    }

    /// Verify a password and issue a new session token. `Ok(None)` means the
    /// credentials are invalid; callers must not disclose which part failed.
    pub fn login(&mut self, password: &str, now: i64) -> Result<Option<String>, AuthError> {
        self.check_lockout(now)?;
        if !self.password_configured_and_matches(password) {
            self.record_failure(now)?;
            return Ok(None);
        }
        self.state.failed_attempts = 0;
        self.state.locked_until = 0;
        let token = new_session(&mut self.state, now)?;
        write_state(&self.path, &self.state, &self.write_sequence)?;
        Ok(Some(token))
    }

    /// Return true when the raw session token is present and unexpired.
    pub fn validate(&self, token: &str, now: i64) -> Result<bool, AuthError> {
        let hash = hash_token(token);
        let found = self
            .state
            .sessions
            .iter()
            .any(|session| constant_eq(&session.token_hash, &hash) && session.expires_at > now);
        Ok(found)
    }

    /// Drop a session. Unknown or expired tokens are a successful no-op.
    pub fn logout(&mut self, token: &str) -> Result<(), AuthError> {
        let hash = hash_token(token);
        let before = self.state.sessions.len();
        self.state
            .sessions
            .retain(|session| !constant_eq(&session.token_hash, &hash));
        if self.state.sessions.len() != before {
            write_state(&self.path, &self.state, &self.write_sequence)?;
        }
        Ok(())
    }

    /// Change the password and invalidate all previously issued sessions.
    pub fn change_password(
        &mut self,
        current_password: &str,
        new_password: &str,
        now: i64,
    ) -> Result<Option<String>, AuthError> {
        self.check_lockout(now)?;
        if new_password.is_empty() {
            return Ok(None);
        }
        if !self.password_configured_and_matches(current_password) {
            self.record_failure(now)?;
            return Ok(None);
        }
        self.install_password_and_issue(new_password, now).map(Some)
    }

    /// True only when a full salt + hash pair is installed and `password`
    /// reproduces the stored hash. Half-installed credentials never match.
    fn password_configured_and_matches(&self, password: &str) -> bool {
        match self.installed_password() {
            Some((salt, expected)) => password_matches(salt, expected, password),
            None => false,
        }
    }

    /// True once this Hub has finished first-time setup, i.e. a full salt +
    /// hash pair is installed. Runs no key derivation. Callers use it to tell
    /// "nothing configured yet" apart from "configured but not signed in",
    /// which both surface as an unauthenticated request.
    pub fn is_initialized(&self) -> bool {
        self.password_is_configured()
    }

    /// True when a full salt + hash pair is installed. Runs no key derivation;
    /// `setup` only needs this boolean, not a throwaway PBKDF2 result.
    fn password_is_configured(&self) -> bool {
        self.installed_password().is_some()
    }

    fn installed_password(&self) -> Option<(&str, &str)> {
        match (
            self.state.password_salt.as_deref(),
            self.state.password_hash.as_deref(),
        ) {
            (Some(salt), Some(expected)) => Some((salt, expected)),
            _ => None,
        }
    }

    /// Reject authentication attempts while the cooldown is active, before
    /// any PBKDF2 work.
    fn check_lockout(&self, now: i64) -> Result<(), AuthError> {
        if now < self.state.locked_until {
            return Err(AuthError::RateLocked);
        }
        Ok(())
    }

    /// Increment the shared failure counter and persist it. Reaching the limit
    /// arms a cooldown that blocks both login and change_password.
    fn record_failure(&mut self, now: i64) -> Result<(), AuthError> {
        self.state.failed_attempts = self.state.failed_attempts.saturating_add(1);
        if self.state.failed_attempts >= MAX_FAILED_ATTEMPTS {
            self.state.locked_until = now.saturating_add(LOGIN_LOCKOUT_MS);
        }
        write_state(&self.path, &self.state, &self.write_sequence)
    }

    /// Install `password` by copy-then-swap: build the new state off to the
    /// side, persist it, and only then adopt it. If `write_state` fails the
    /// in-memory state is untouched, so this process keeps authenticating with
    /// exactly the password that is still on disk.
    fn install_password_and_issue(
        &mut self,
        password: &str,
        now: i64,
    ) -> Result<String, AuthError> {
        let salt = random_hex(32)?;
        let mut next = self.state.clone();
        next.setup_token_hash = None;
        next.password_salt = Some(salt.clone());
        next.password_hash = Some(hash_password(&salt, password));
        next.sessions.clear();
        next.failed_attempts = 0;
        next.locked_until = 0;
        let token = new_session(&mut next, now)?;
        write_state(&self.path, &next, &self.write_sequence)?;
        self.state = next;
        Ok(token)
    }
}

/// Path of the plaintext setup-token file beside the auth state. A database
/// path without a parent has no directory to place the file in, so the current
/// directory is used instead of failing before the token can be published.
pub fn setup_token_path(db_path: &Path) -> PathBuf {
    match db_path.parent() {
        Some(parent) => parent.join(SETUP_TOKEN_FILE),
        None => PathBuf::from(SETUP_TOKEN_FILE),
    }
}

fn setup_token_error(step: &str, path: &Path, error: std::io::Error) -> AuthError {
    AuthError::State(format!("cannot {step} {}: {error}", path.display()))
}

/// Check whether the plaintext setup-token file is present. Metadata failures
/// other than "not found" are surfaced so a missing plaintext is never assumed
/// from an error that merely made it unreadable.
fn setup_token_file_exists(path: &Path) -> Result<bool, AuthError> {
    match fs::metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(setup_token_error("check setup token file", path, error)),
    }
}

/// Map one setup-token filesystem syscall to the same typed error, with the
/// failing operation and path in the message. Extracted so both mapping arms
/// are directly covered even when the underlying syscall cannot be forced to
/// fail deterministically in a test.
fn setup_token_io(step: &str, path: &Path, result: std::io::Result<()>) -> Result<(), AuthError> {
    result.map_err(|error| setup_token_error(step, path, error))
}

fn create_setup_token_file(path: &Path) -> Result<fs::File, AuthError> {
    let opened = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|error| setup_token_error("create setup token file", path, error))?;
    Ok(opened)
}

/// Publish a freshly minted setup token as a `0600` file beside the database.
/// The file is created with `0600` from the first byte: removing any stale
/// plaintext first and using `create_new` prevents a readable window under a
/// permissive umask. Returns the path actually written.
fn write_setup_token_file_at(path: &Path, token: &str) -> Result<(), AuthError> {
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => setup_token_io("remove stale setup token file", path, Err(error))?,
    }
    let mut file = create_setup_token_file(path)?;
    setup_token_io("write", path, file.write_all(token.as_bytes()))?;
    Ok(())
}

pub fn write_setup_token_file(db_path: &Path, token: &str) -> Result<PathBuf, AuthError> {
    let path = setup_token_path(db_path);
    write_setup_token_file_at(&path, token)?;
    Ok(path)
}

/// Remove the plaintext setup token after setup succeeds. A missing file is
/// already the desired state; every other error is reported so the HTTP layer
/// can log it without undoing the password that is now durably installed.
fn remove_setup_token_file(auth_path: &Path) -> Result<(), AuthError> {
    let path = setup_token_path(auth_path);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(setup_token_error("remove setup token file", &path, error)),
    }
}

/// Open auth state and, when a new setup token was minted, publish it to the
/// `0600` file before returning it. Keeping this sequence out of `main` makes
/// the startup side effect and its error propagation directly testable.
pub fn open_and_publish_setup_token(
    db_path: &Path,
    now: i64,
) -> Result<(AuthState, Option<String>), AuthError> {
    let (mut state, mut token) = AuthState::open(db_path, now)?;
    if token.is_empty() {
        if state.is_initialized() || setup_token_file_exists(&setup_token_path(db_path))? {
            return Ok((state, None));
        }
        token = state.rotate_setup_token()?;
    }
    write_setup_token_file(db_path, &token)?;
    Ok((state, Some(token)))
}

fn prune_expired_sessions(state: &mut StoredState, now: i64) {
    state.sessions.retain(|session| session.expires_at > now);
}

/// A torn credential pair (salt without hash, or hash without salt) is not a
/// configured password. Clear it on load and persist the repaired state so a
/// later open never resurrects the half-installed pair.
fn clear_half_installed_password(state: &mut StoredState) {
    if state.password_salt.is_some() != state.password_hash.is_some() {
        state.password_salt = None;
        state.password_hash = None;
    }
}

fn new_session(state: &mut StoredState, now: i64) -> Result<String, AuthError> {
    let raw_token = random_hex(32)?;
    prune_expired_sessions(state, now);
    state.sessions.push(StoredSession {
        token_hash: hash_token(&raw_token),
        expires_at: now.saturating_add(crate::SESSION_TTL_MS),
    });
    Ok(raw_token)
}

fn auth_parent(path: &Path) -> Result<&Path, AuthError> {
    path.parent().ok_or_else(|| {
        AuthError::Path(format!(
            "auth state path has no parent directory: {}",
            path.display()
        ))
    })
}

fn temp_state_path(parent: &Path, sequence: &AtomicU64) -> PathBuf {
    let unique = sequence.fetch_add(1, Ordering::Relaxed);
    parent.join(format!(
        ".{}.{}.{}.tmp",
        AUTH_FILE,
        std::process::id(),
        unique
    ))
}

fn clean_temp_state(temp: &Path, error: AuthError) -> AuthError {
    match fs::remove_file(temp) {
        Ok(()) => error,
        Err(cleanup_error) => AuthError::Io(format!(
            "{error}; cleanup of {} failed: {cleanup_error}",
            temp.display()
        )),
    }
}

fn write_state(path: &Path, state: &StoredState, sequence: &AtomicU64) -> Result<(), AuthError> {
    let text = serde_json::to_vec(state)
        .map_err(|error| AuthError::State(format!("cannot encode auth state: {error}")))?;
    let parent = auth_parent(path)?;
    let temp = temp_state_path(parent, sequence);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp).map_err(|error| {
        AuthError::Io(format!("cannot open temporary {}: {error}", temp.display()))
    })?;
    let write_result = file
        .write_all(&text)
        .and_then(|()| file.flush())
        .and_then(|()| file.sync_all());
    finalize_temp_state(path, parent, &temp, file, write_result)
}

fn finalize_temp_state(
    path: &Path,
    parent: &Path,
    temp: &Path,
    file: fs::File,
    write_result: std::io::Result<()>,
) -> Result<(), AuthError> {
    if let Err(error) = write_result {
        drop(file);
        return Err(clean_temp_state(
            temp,
            AuthError::Io(format!(
                "cannot write temporary {}: {error}",
                temp.display()
            )),
        ));
    }
    drop(file);
    fs::rename(temp, path).map_err(|error| {
        clean_temp_state(
            temp,
            AuthError::Io(format!(
                "cannot rename temporary {} to {}: {error}",
                temp.display(),
                path.display()
            )),
        )
    })?;
    fs::File::open(parent)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| AuthError::Io(format!("cannot sync {}: {error}", parent.display())))
}

fn random_hex(bytes: usize) -> Result<String, AuthError> {
    let mut buffer = vec![0_u8; bytes];
    OsRng
        .try_fill_bytes(&mut buffer)
        .map_err(|error| AuthError::Random(format!("system randomness failed: {error}")))?;
    Ok(hex::encode(buffer))
}

fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// SHA-256 hex digest of a raw join token. Reuses the same hash as the web
/// auth tokens so no token ever needs to be stored in plaintext.
pub fn token_hash(token: &str) -> String {
    hash_token(token)
}

/// Generate a fresh raw join token: 32 random bytes encoded as lowercase hex.
/// Reuses the auth module's single randomness source.
pub fn generate_token() -> Result<String, AuthError> {
    random_hex(32)
}

fn hash_password(salt: &str, password: &str) -> String {
    let output = pbkdf2_hmac_array::<Sha256, 32>(
        password.as_bytes(),
        salt.as_bytes(),
        PASSWORD_KDF_ITERATIONS,
    );
    hex::encode(output)
}

fn password_matches(salt: &str, expected: &str, password: &str) -> bool {
    constant_eq(&hash_password(salt, password), expected)
}

fn constant_eq(left: &str, right: &str) -> bool {
    let left = left.as_bytes();
    let right = right.as_bytes();
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0_u8;
    for index in 0..left.len() {
        diff |= left[index] ^ right[index];
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::os::unix::fs::PermissionsExt;
    use test_support::TempDb;

    #[test]
    fn token_hash_matches_fixed_sha256_vectors() {
        // Fixed golden values: independent of hash_token's implementation.
        assert_eq!(
            token_hash(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            token_hash("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            token_hash("join-token"),
            "932e09cdf7ff5a3f6e533aaf0cea93c1d582dd4de4e6aabb406e7574ccafcf37"
        );
        let digest = token_hash("join-token");
        assert_eq!(digest.len(), 64);
        assert!(digest.bytes().all(|byte| byte.is_ascii_hexdigit()));
    }

    #[test]
    fn generate_token_returns_32_random_bytes_as_64_hex_chars() {
        let first = generate_token().expect("generate first token");
        let second = generate_token().expect("generate second token");
        assert_eq!(first.len(), 64);
        assert!(first.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(second.len(), 64);
        assert!(second.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_ne!(first, second, "two random tokens must differ");
        assert_eq!(
            hash_token("random-token"),
            "a67fa39caab4a23f78752354d1927f69d4e367be6229afb97c3aaddf7d138739"
        );
    }

    #[test]
    fn setup_token_path_uses_db_parent_or_current_directory_fallback() {
        let db = temp_db();
        assert_eq!(
            setup_token_path(&db.path()),
            db.path()
                .parent()
                .expect("db parent")
                .join(SETUP_TOKEN_FILE)
        );
        assert_eq!(
            setup_token_path(Path::new("/")),
            PathBuf::from(SETUP_TOKEN_FILE)
        );
    }

    #[test]
    fn write_setup_token_file_writes_plaintext_with_0600_permissions() {
        let db = temp_db();
        let path = write_setup_token_file(&db.path(), "raw-token").expect("write setup token");
        assert_eq!(path, setup_token_path(&db.path()));
        assert_eq!(
            fs::read_to_string(&path).expect("read setup token"),
            "raw-token"
        );
        let mode = fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn create_setup_token_file_sets_0600_before_first_write() {
        let db = temp_db();
        let db_path = db.path();
        let path = db_path
            .parent()
            .expect("db parent")
            .join("atomic-setup-token.txt");
        let file = create_setup_token_file(&path).expect("create setup token file");
        assert_eq!(fs::read_to_string(&path).expect("read empty token"), "");
        let mode = fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        drop(file);
    }

    #[test]
    fn write_setup_token_file_replaces_loose_file_with_0600() {
        let db = temp_db();
        let path = write_setup_token_file(&db.path(), "old-token").expect("seed setup token");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("loosen permissions");

        let replaced = write_setup_token_file(&db.path(), "new-token").expect("replace token");
        assert_eq!(replaced, path);
        assert_eq!(
            fs::read_to_string(&path).expect("read replaced token"),
            "new-token"
        );
        let mode = fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn write_setup_token_file_reports_remove_and_create_errors() {
        let db = temp_db();
        let db_path = db.path();
        let parent = db_path.parent().expect("db parent");
        let blocked = parent.join("blocked-token-path");
        fs::create_dir(&blocked).expect("create blocking directory");
        let error = write_setup_token_file_at(&blocked, "token").expect_err("remove must fail");
        assert!(
            matches!(&error, AuthError::State(message) if message.contains("remove stale setup token file")),
            "unexpected error: {error}"
        );

        let missing = parent.join("missing-parent").join("setup-token.txt");
        let error = write_setup_token_file_at(&missing, "token").expect_err("create must fail");
        assert!(
            matches!(&error, AuthError::State(message) if message.contains("cannot create setup token file")),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn setup_token_io_reports_remove_and_write_steps() {
        let path = Path::new("/tmp/setup-token.txt");
        setup_token_io("remove stale setup token file", path, Ok(())).expect("successful removal");
        let error = setup_token_io(
            "remove stale setup token file",
            path,
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "nope",
            )),
        )
        .expect_err("removal failure");
        assert!(
            matches!(&error, AuthError::State(message) if message.contains("cannot remove stale setup token file"))
        );

        setup_token_io("write", path, Ok(())).expect("successful write");
        let error = setup_token_io(
            "write",
            path,
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "nope",
            )),
        )
        .expect_err("write failure");
        assert!(matches!(&error, AuthError::State(message) if message.contains("cannot write")));
    }

    #[test]
    fn setup_success_removes_the_published_token_file() {
        let db = temp_db();
        let db_path = db.path();
        let (mut state, token) = AuthState::open(&db_path, 1000).expect("open auth state");
        let path = write_setup_token_file(&db_path, &token).expect("publish setup token");
        assert!(path.exists());

        let session = state
            .setup(&token, "pw", 1000)
            .expect("setup")
            .expect("session");
        assert!(!path.exists(), "setup must delete the plaintext file");
        assert!(state.validate(&session, 1001).expect("validate"));
    }

    #[test]
    fn failed_setup_keeps_the_published_token_file() {
        let db = temp_db();
        let db_path = db.path();
        let (mut state, correct) = AuthState::open(&db_path, 1000).expect("open auth state");
        let path = write_setup_token_file(&db_path, &correct).expect("publish token");

        assert!(state
            .setup("wrong", "pw", 1000)
            .expect("wrong-token setup")
            .is_none());
        assert_eq!(
            fs::read_to_string(&path).expect("token file survives wrong token"),
            correct
        );
        assert!(state
            .setup(&correct, "", 1000)
            .expect("empty-password setup")
            .is_none());
        assert_eq!(
            fs::read_to_string(&path).expect("token file survives empty password"),
            correct
        );
    }

    #[test]
    fn setup_returns_session_when_token_file_removal_fails() {
        let db = temp_db();
        let db_path = db.path();
        let (mut state, token) = AuthState::open(&db_path, 1000).expect("open auth state");
        let path = setup_token_path(&db_path);
        fs::create_dir(&path).expect("block removal with a directory");

        let session = state
            .setup(&token, "pw", 1000)
            .expect("setup must not fail on token cleanup")
            .expect("session must still be issued");
        assert!(
            state.password_is_configured(),
            "the password is installed even though cleanup failed"
        );
        assert!(state.is_initialized(), "the password is still installed");
        assert!(state.validate(&session, 1001).expect("validate"));
        assert!(state.login("pw", 1001).expect("login").is_some());
    }

    #[test]
    fn open_and_publish_writes_once_then_returns_no_plaintext_on_reopen() {
        let db = temp_db();
        let db_path = db.path();
        let (mut state, token) = open_and_publish_setup_token(&db_path, 1000).expect("first open");
        let token = token.expect("fresh setup token");
        let path = setup_token_path(&db_path);
        assert_eq!(fs::read_to_string(&path).expect("published token"), token);

        let (reopened, repeated) = open_and_publish_setup_token(&db_path, 1001).expect("reopen");
        assert!(repeated.is_none(), "raw token is not recoverable");
        assert_eq!(
            fs::read_to_string(&path).expect("published token remains"),
            token
        );
        assert!(state.setup(&token, "pw", 1002).expect("setup").is_some());
        assert!(!reopened.is_initialized());
    }

    #[test]
    fn open_and_publish_reports_publish_failure_after_open_succeeds() {
        let db = temp_db();
        let db_path = db.path();
        fs::create_dir(setup_token_path(&db_path)).expect("block token file");

        let error = open_and_publish_setup_token(&db_path, 1000).expect_err("publish must fail");
        assert!(matches!(error, AuthError::State(_)));
        assert!(
            db_path.parent().expect("parent").join(AUTH_FILE).exists(),
            "auth state was opened before publication failed"
        );
    }

    #[test]
    fn setup_token_file_exists_reports_missing_present_and_metadata_errors() {
        let db = temp_db();
        let path = setup_token_path(&db.path());
        assert!(!setup_token_file_exists(&path).expect("missing token file"));
        fs::write(&path, "pending").expect("write token file");
        assert!(setup_token_file_exists(&path).expect("present token file"));

        let blocker = db.path().parent().expect("parent").join("blocker");
        fs::write(&blocker, "not a directory").expect("write blocker");
        let blocked = blocker.join(SETUP_TOKEN_FILE);
        let error = setup_token_file_exists(&blocked).expect_err("metadata failure");
        assert!(matches!(error, AuthError::State(_)));
    }

    #[test]
    fn rotate_setup_token_requires_a_pending_hash_and_no_password() {
        let db = temp_db();
        let (mut state, token) = AuthState::open(&db.path(), 1000).expect("open auth state");
        assert!(state.setup(&token, "pw", 1000).expect("setup").is_some());
        assert!(matches!(
            state.rotate_setup_token(),
            Err(AuthError::State(_))
        ));

        state.state.setup_token_hash = Some(hash_token("pending"));
        assert!(matches!(
            state.rotate_setup_token(),
            Err(AuthError::State(_))
        ));

        state.state.setup_token_hash = None;
        state.state.password_salt = None;
        state.state.password_hash = None;
        assert!(matches!(
            state.rotate_setup_token(),
            Err(AuthError::State(_))
        ));
    }

    #[test]
    fn deleted_setup_token_file_rotates_the_pending_token() {
        let db = temp_db();
        let db_path = db.path();
        let (_, old_token) = open_and_publish_setup_token(&db_path, 1000).expect("first open");
        let old_token = old_token.expect("first raw token");
        let path = setup_token_path(&db_path);
        fs::remove_file(&path).expect("delete plaintext file");

        let (mut state, new_token) =
            open_and_publish_setup_token(&db_path, 1001).expect("rotation open");
        let new_token = new_token.expect("rotated raw token");
        assert_ne!(new_token, old_token);
        assert_eq!(
            fs::read_to_string(&path).expect("rotated plaintext file"),
            new_token
        );
        assert!(state
            .setup(&old_token, "pw", 1002)
            .expect("old token must be rejected")
            .is_none());
        assert!(state
            .setup(&new_token, "pw", 1003)
            .expect("new token must be accepted")
            .is_some());
        assert!(!path.exists(), "successful setup removes rotated file");
    }

    #[test]
    fn initialized_hub_does_not_rotate_when_setup_token_file_is_missing() {
        let db = temp_db();
        let db_path = db.path();
        let (mut first, token) = open_and_publish_setup_token(&db_path, 1000).expect("first open");
        let token = token.expect("raw token");
        let path = setup_token_path(&db_path);
        assert!(first.setup(&token, "pw", 1001).expect("setup").is_some());
        assert!(!path.exists());

        let (second, rotated) = open_and_publish_setup_token(&db_path, 1002).expect("reopen");
        assert!(rotated.is_none(), "initialized hub has no setup token");
        assert!(second.is_initialized());
        assert!(!path.exists(), "no file is written after setup");
    }

    fn test_state() -> StoredState {
        StoredState {
            setup_token_hash: Some(hash_token("test")),
            ..StoredState::default()
        }
    }

    fn temp_db() -> TempDb {
        TempDb::new("fd-hub-auth", |_error| {}).expect("create temp db dir")
    }

    #[test]
    fn first_open_generates_setup_token() {
        let db = temp_db();
        let (state, token) = AuthState::open(&db.path(), 1000).expect("open auth state");
        assert!(!token.is_empty());
        assert!(state.state.setup_token_hash.is_some());
        assert!(state.state.password_hash.is_none());
        assert!(db.path().parent().expect("parent").join(AUTH_FILE).exists());
    }

    #[test]
    fn reopen_with_pending_setup_token_is_idempotent() {
        let db = temp_db();
        let db_path = db.path();
        let auth_path = db_path.parent().expect("parent").join(AUTH_FILE);
        let preset_hash = hash_token("fixed-token");
        let preset = serde_json::json!({
            "setup_token_hash": preset_hash,
            "password_salt": null,
            "password_hash": null,
            "sessions": [],
        });
        fs::write(
            &auth_path,
            serde_json::to_vec(&preset).expect("encode preset"),
        )
        .expect("write preset auth state");
        let bytes_before = fs::read(&auth_path).expect("read preset auth state");

        let (state, token) = AuthState::open(&db_path, 1001).expect("reopen");
        assert!(
            token.is_empty(),
            "raw token cannot be recovered from a hash"
        );
        assert_eq!(
            state.state.setup_token_hash.as_deref(),
            Some(preset_hash.as_str())
        );
        assert_eq!(
            fs::read(&auth_path).expect("read auth state after reopen"),
            bytes_before
        );
    }

    #[test]
    fn torn_state_regenerates_setup_token() {
        let db = temp_db();
        let db_path = db.path();
        let auth_path = db_path.parent().expect("parent").join(AUTH_FILE);
        let torn = serde_json::json!({
            "setup_token_hash": null,
            "password_salt": "orphan-salt",
            "password_hash": null,
            "sessions": [],
        });
        fs::write(&auth_path, serde_json::to_vec(&torn).expect("encode torn"))
            .expect("write torn auth state");

        let (mut state, token) = AuthState::open(&db_path, 1001).expect("open torn state");
        assert!(!token.is_empty());
        assert_eq!(
            state.state.setup_token_hash.as_deref(),
            Some(hash_token(&token).as_str())
        );
        assert!(state.state.password_salt.is_none());
        assert!(state.state.password_hash.is_none());
        // Newly generated setup token is usable.
        assert!(state.setup(&token, "pw", 1001).expect("setup").is_some());
    }

    #[test]
    fn setup_success_sets_password_and_returns_session() {
        let db = temp_db();
        let (mut state, token) = AuthState::open(&db.path(), 1000).expect("open auth state");
        assert!(!state.is_initialized(), "fresh state is not initialized");
        let session = state
            .setup(&token, "pw", 1000)
            .expect("setup")
            .expect("session token");
        assert!(state.is_initialized(), "setup installs the password");
        assert!(state.state.setup_token_hash.is_none());
        assert_eq!(state.state.sessions.len(), 1);
        assert!(state.validate(&session, 1001).expect("validate"));
    }

    #[test]
    fn is_initialized_requires_a_full_salt_and_hash_pair() {
        let db = temp_db();
        let (mut state, _) = AuthState::open(&db.path(), 1000).expect("open auth state");
        // Each half alone is not configuration: a torn write must not make the
        // hub advertise itself as initialized (or accept a login).
        state.state.password_salt = Some("salt".to_owned());
        assert!(!state.is_initialized());
        state.state.password_salt = None;
        state.state.password_hash = Some("hash".to_owned());
        assert!(!state.is_initialized());
        // Neither half is a hash of a known password here; the predicate must
        // not depend on verification, only on completeness.
        state.state.password_salt = Some("salt".to_owned());
        assert!(state.is_initialized());
    }

    #[test]
    fn setup_rejects_wrong_token_empty_password_and_replay() {
        let db = temp_db();
        let (mut state, token) = AuthState::open(&db.path(), 1000).expect("open auth state");
        assert!(state
            .setup("wrong", "pw", 1000)
            .expect("wrong token")
            .is_none());
        assert!(state
            .setup(&token, "", 1000)
            .expect("empty password")
            .is_none());
        let session = state
            .setup(&token, "pw", 1000)
            .expect("setup")
            .expect("session token");
        assert!(state.setup(&token, "pw", 1000).expect("replay").is_none());
        assert!(state.validate(&session, 1001).expect("validate"));
    }

    #[test]
    fn setup_rejects_different_password_after_password_is_installed() {
        let db = temp_db();
        let (mut state, token) = AuthState::open(&db.path(), 1000).expect("open auth state");
        let session = state
            .setup(&token, "pw", 1000)
            .expect("setup")
            .expect("session token");
        let replay = state
            .setup(&token, "another-password", 1001)
            .expect("replay with different password");
        assert!(replay.is_none());
        assert!(state
            .validate(&session, 1002)
            .expect("original session stays valid"));
        assert!(state
            .login("another-password", 1002)
            .expect("wrong login")
            .is_none());
    }

    #[test]
    fn setup_rejects_existing_password_when_setup_token_still_present() {
        let db = temp_db();
        let (mut state, token) = AuthState::open(&db.path(), 1000).expect("open auth state");
        let installed = state
            .install_password_and_issue("pw", 1000)
            .expect("install password");
        state.state.setup_token_hash = Some(hash_token(&token));

        let replay = state
            .setup(&token, "another-password", 1001)
            .expect("setup must reject an already installed password");

        assert!(replay.is_none());
        assert!(state.validate(&installed, 1002).expect("validate"));
        assert!(state.login("pw", 1003).expect("login").is_some());
    }

    #[test]
    fn login_accepts_correct_password_and_rejects_wrong() {
        let db = temp_db();
        let (mut state, token) = AuthState::open(&db.path(), 1000).expect("open auth state");
        state.setup(&token, "pw", 1000).expect("setup");
        let session = state
            .login("pw", 2000)
            .expect("login")
            .expect("session token");
        assert!(state.validate(&session, 2001).expect("validate"));
        assert!(state.login("bad", 2000).expect("bad login").is_none());
    }

    #[test]
    fn five_wrong_logins_then_sixth_is_rate_limited() {
        let db = temp_db();
        let (mut state, token) = AuthState::open(&db.path(), 1000).expect("open auth state");
        state.setup(&token, "pw", 1000).expect("setup");
        for i in 0..MAX_FAILED_ATTEMPTS {
            assert!(state
                .login("bad", 2000 + i as i64)
                .expect("wrong login")
                .is_none());
        }
        assert_eq!(state.state.failed_attempts, MAX_FAILED_ATTEMPTS);
        assert_eq!(state.state.locked_until, 2000 + 4 + LOGIN_LOCKOUT_MS);
        // The sixth attempt is blocked before any password check.
        assert!(matches!(
            state.login("pw", 2004).expect_err("rate locked"),
            AuthError::RateLocked
        ));
    }

    #[test]
    fn correct_password_during_lockout_still_fails_rate_limited() {
        let db = temp_db();
        let (mut state, token) = AuthState::open(&db.path(), 1000).expect("open auth state");
        state.setup(&token, "pw", 1000).expect("setup");
        for i in 0..MAX_FAILED_ATTEMPTS {
            state.login("bad", 2000 + i as i64).expect("wrong login");
        }
        // Still inside the cooldown, even the correct password cannot pass.
        assert!(matches!(
            state
                .login("pw", 2000 + 4 + LOGIN_LOCKOUT_MS - 1)
                .expect_err("locked"),
            AuthError::RateLocked
        ));
        // change_password shares the same counter/lockout.
        assert!(matches!(
            state
                .change_password("pw", "next", 2000 + 4 + LOGIN_LOCKOUT_MS - 1)
                .expect_err("locked"),
            AuthError::RateLocked
        ));
    }

    #[test]
    fn after_lockout_expiry_correct_login_succeeds_and_counters_reset() {
        let db = temp_db();
        let (mut state, token) = AuthState::open(&db.path(), 1000).expect("open auth state");
        state.setup(&token, "pw", 1000).expect("setup");
        for i in 0..MAX_FAILED_ATTEMPTS {
            state.login("bad", 2000 + i as i64).expect("wrong login");
        }
        let after = 2000 + 4 + LOGIN_LOCKOUT_MS;
        // Exactly at expiry: lockout is over (strict `<` comparison).
        let session = state
            .login("pw", after)
            .expect("login after expiry")
            .expect("session");
        assert!(state.validate(&session, after + 1).expect("validate"));
        assert_eq!(state.state.failed_attempts, 0);
        assert_eq!(state.state.locked_until, 0);
        // Counters were persisted with the rest of the state.
        let (reloaded, _) = AuthState::open(&db.path(), after + 2).expect("reload");
        assert_eq!(reloaded.state.failed_attempts, 0);
        assert_eq!(reloaded.state.locked_until, 0);
    }

    #[test]
    fn failed_change_password_increments_the_same_counter() {
        let db = temp_db();
        let (mut state, token) = AuthState::open(&db.path(), 1000).expect("open auth state");
        state.setup(&token, "pw", 1000).expect("setup");
        assert!(state
            .change_password("bad", "next", 2000)
            .expect("bad current password")
            .is_none());
        assert_eq!(state.state.failed_attempts, 1);
        // A bad login adds to the same counter.
        assert!(state.login("bad", 2001).expect("bad login").is_none());
        assert_eq!(state.state.failed_attempts, 2);
        // A successful change_password clears the counter.
        assert!(state
            .change_password("pw", "next", 2002)
            .expect("change")
            .is_some());
        assert_eq!(state.state.failed_attempts, 0);
        assert_eq!(state.state.locked_until, 0);
    }

    #[test]
    fn login_without_setup_is_rejected() {
        let db = temp_db();
        let (mut state, _) = AuthState::open(&db.path(), 1000).expect("open auth state");
        assert!(state.login("pw", 1000).expect("no password").is_none());
    }

    #[test]
    fn logout_removes_session_and_ignores_unknown_token() {
        let db = temp_db();
        let (mut state, token) = AuthState::open(&db.path(), 1000).expect("open auth state");
        let session = state
            .setup(&token, "pw", 1000)
            .expect("setup")
            .expect("session token");
        state.logout("unknown").expect("logout unknown");
        assert!(state.validate(&session, 1001).expect("validate"));
        state.logout(&session).expect("logout");
        assert!(!state.validate(&session, 1001).expect("validate"));
    }

    #[test]
    fn failed_persistence_leaves_memory_state_unchanged() {
        let db = temp_db();
        let db_path = db.path();
        let auth_path = db_path.parent().expect("parent").join(AUTH_FILE);
        let (mut state, setup_token) = AuthState::open(&db_path, 1001).expect("open");
        state
            .setup(&setup_token, "old-pw", 1001)
            .expect("install old password")
            .expect("session token");
        // Re-arm a setup token in memory so the test can prove it survives a
        // failed write, just as a pending setup token survives a reopen.
        let armed = random_hex(32).expect("setup token");
        state.state.setup_token_hash = Some(hash_token(&armed));
        let disk_before = state.state.clone();
        let write_sequence = AtomicU64::new(0);
        write_state(&auth_path, &disk_before, &write_sequence).expect("persist armed state");
        state.write_sequence = write_sequence;

        // Writes use a temp file plus rename, so replacing auth.json with a
        // directory does not block the temp file. A regular file named as the
        // temp path blocks create_new for every user, including uid 0.
        let blocker = db_path.parent().expect("parent").join(format!(
            ".{}.{}.{}.tmp",
            AUTH_FILE,
            std::process::id(),
            state.write_sequence.load(Ordering::Relaxed)
        ));
        fs::write(&blocker, b"blocker").expect("block temporary state file");

        let error = state
            .install_password_and_issue("new-pw", 2000)
            .expect_err("write_state must fail");
        assert!(matches!(error, AuthError::Io(_)));

        // The old password is still the one in memory, exactly as on disk.
        assert!(state.password_configured_and_matches("old-pw"));
        assert!(!state.password_configured_and_matches("new-pw"));
        // The original setup token is still present after the failed write.
        assert_eq!(
            state.state.setup_token_hash.as_deref(),
            Some(hash_token(&armed).as_str())
        );
        assert_eq!(
            fs::read(&auth_path).expect("prior auth state"),
            serde_json::to_vec(&disk_before).expect("encode prior state")
        );
        // Remove the blocker so TempDb's recursive cleanup succeeds.
        fs::remove_file(&blocker).expect("remove blocker file");
    }

    #[test]
    fn failed_persistence_leaves_memory_state_unchanged_on_change_password() {
        let db = temp_db();
        let db_path = db.path();
        let auth_path = db_path.parent().expect("parent").join(AUTH_FILE);
        let (mut state, setup_token) = AuthState::open(&db_path, 1000).expect("open");
        state.setup(&setup_token, "old-pw", 1000).expect("setup");
        let disk_before = fs::read(&auth_path).expect("read auth state");

        // Same deterministic temp-file sabotage as the setup-path test.
        let blocker = db_path.parent().expect("parent").join(format!(
            ".{}.{}.{}.tmp",
            AUTH_FILE,
            std::process::id(),
            state.write_sequence.load(Ordering::Relaxed)
        ));
        fs::write(&blocker, b"blocker").expect("block temporary state file");
        assert!(state
            .change_password("old-pw", "new-pw", 2000)
            .expect_err("change_password must fail when persistence fails")
            .to_string()
            .contains("cannot open"));

        assert!(state.password_configured_and_matches("old-pw"));
        assert!(!state.password_configured_and_matches("new-pw"));
        assert_eq!(fs::read(&auth_path).expect("prior auth state"), disk_before);
        fs::remove_file(&blocker).expect("remove blocker file");
    }

    #[test]
    fn expired_sessions_are_pruned_on_open() {
        let db = temp_db();
        let db_path = db.path();
        let auth_path = db_path.parent().expect("parent").join(AUTH_FILE);
        let (mut state, _) = AuthState::open(&db_path, 1000).expect("first open");
        // Install the password directly so the setup token is consumed and
        // `open` takes the `setup_token_hash == None` branch we want to test.
        state
            .install_password_and_issue("pw", 1000)
            .expect("install password");
        const COUNT: i64 = 3;
        // Sessions are issued one second apart starting at 1000, so their
        // expiries are base + 1..=COUNT + SESSION_TTL_MS. Re-open one
        // millisecond past the LAST expiry: every session must be gone.
        for step in 0..COUNT {
            let now = 1000 + step;
            assert!(state.login("pw", now).expect("login").is_some());
        }
        assert_eq!(
            state.state.sessions.len(),
            usize::try_from(COUNT + 1).expect("count")
        );
        let beyond = 1000 + COUNT + crate::SESSION_TTL_MS + 1;
        drop(state);

        // Every persisted session has expired. Re-open: `open` must prune in
        // its `setup_token_hash == None` branch (the `Some` branch is covered
        // by `prune_expired_sessions_on_open_with_setup_token_present`).
        let (reopened, setup_token) =
            AuthState::open(&db_path, beyond).expect("reopen after expiry");
        assert!(setup_token.is_empty());
        assert!(reopened.state.sessions.is_empty());

        let persisted: serde_json::Value =
            serde_json::from_slice(&fs::read(&auth_path).expect("read auth state"))
                .expect("parse auth state");
        assert_eq!(
            persisted
                .get("sessions")
                .and_then(serde_json::Value::as_array)
                .expect("sessions array"),
            &Vec::<serde_json::Value>::new()
        );
    }

    #[test]
    fn prune_expired_sessions_on_open_with_setup_token_present() {
        let db = temp_db();
        let db_path = db.path();
        let auth_path = db_path.parent().expect("parent").join(AUTH_FILE);
        let (state, _setup_token) = AuthState::open(&db_path, 1000).expect("first open");
        // Prepare a stale session directly in the persisted JSON: pre-setup
        // stores have no password to log in with. This exercises the pending
        // setup-token branch of `open`, where pruning must run even though the
        // stored token hash is left untouched.
        let persisted_path = auth_path.clone();
        let mut stored: serde_json::Value =
            serde_json::from_slice(&fs::read(&persisted_path).expect("read auth state"))
                .expect("parse auth state");
        let stale = serde_json::json!({
            "token_hash": "deadbeef",
            "expires_at": 1000 + crate::SESSION_TTL_MS - 1,
        });
        stored
            .get_mut("sessions")
            .and_then(serde_json::Value::as_array_mut)
            .expect("sessions array")
            .push(stale);
        fs::write(
            &persisted_path,
            serde_json::to_vec(&stored).expect("encode auth state"),
        )
        .expect("write auth state");
        drop(state);

        let beyond = 1000 + crate::SESSION_TTL_MS + 1;
        let (reopened, fresh) =
            AuthState::open(&db_path, beyond).expect("reopen with stale session");
        assert!(fresh.is_empty());
        assert!(reopened.state.sessions.is_empty());
        let persisted: serde_json::Value =
            serde_json::from_slice(&fs::read(&auth_path).expect("read auth state"))
                .expect("parse auth state");
        assert_eq!(
            persisted
                .get("sessions")
                .and_then(serde_json::Value::as_array)
                .expect("sessions array"),
            &Vec::<serde_json::Value>::new()
        );
    }

    #[test]
    fn expired_session_is_not_valid() {
        let db = temp_db();
        let (mut state, token) = AuthState::open(&db.path(), 1000).expect("open auth state");
        let session = state
            .setup(&token, "pw", 1000)
            .expect("setup")
            .expect("session token");
        assert!(state
            .validate(&session, 999 + crate::SESSION_TTL_MS)
            .expect("validate"));
        assert!(!state
            .validate(&session, 1001 + crate::SESSION_TTL_MS)
            .expect("validate"));
    }

    #[test]
    fn password_change_invalidates_old_sessions() {
        let db = temp_db();
        let (mut state, token) = AuthState::open(&db.path(), 1000).expect("open auth state");
        let old = state
            .setup(&token, "pw", 1000)
            .expect("setup")
            .expect("session token");
        let fresh = state
            .change_password("pw", "next", 2000)
            .expect("change password")
            .expect("new session token");
        assert!(!state.validate(&old, 2001).expect("validate old"));
        assert!(state.validate(&fresh, 2001).expect("validate fresh"));
        assert!(state.login("pw", 2002).expect("old password").is_none());
        assert!(state.login("next", 2002).expect("new password").is_some());
    }

    #[test]
    fn password_change_rejects_bad_current_and_empty_next() {
        let db = temp_db();
        let (mut state, token) = AuthState::open(&db.path(), 1000).expect("open auth state");
        state.setup(&token, "pw", 1000).expect("setup");
        assert!(state
            .change_password("pw", "", 1000)
            .expect("empty new password")
            .is_none());
        assert!(state
            .change_password("bad", "next", 1000)
            .expect("bad current password")
            .is_none());
    }

    #[test]
    fn password_change_without_setup_is_rejected() {
        let db = temp_db();
        let (mut state, _) = AuthState::open(&db.path(), 1000).expect("open auth state");
        assert!(state
            .change_password("pw", "next", 1000)
            .expect("no password")
            .is_none());
    }

    #[test]
    fn half_installed_credentials_are_repaired_on_open() {
        for (salt, hash) in [
            (Some("orphan-salt".to_owned()), None),
            (None, Some("orphan-hash".to_owned())),
        ] {
            let db = temp_db();
            let db_path = db.path();
            let auth_path = db_path.parent().expect("parent").join(AUTH_FILE);
            AuthState::open(&db_path, 1000).expect("open auth state");

            let mut stored: serde_json::Value =
                serde_json::from_slice(&fs::read(&auth_path).expect("read auth state"))
                    .expect("parse auth state");
            stored["password_salt"] = serde_json::json!(salt);
            stored["password_hash"] = serde_json::json!(hash);
            // Clear the pending setup token too: a torn state where setup was
            // consumed but the password install never completed regenerates.
            stored["setup_token_hash"] = serde_json::Value::Null;
            fs::write(
                &auth_path,
                serde_json::to_vec(&stored).expect("encode half-installed state"),
            )
            .expect("write half-installed state");

            let (mut state, fresh_token) =
                AuthState::open(&db_path, 2000).expect("open repaired state");
            assert!(!fresh_token.is_empty());
            assert!(!state.is_initialized());
            assert!(state.state.password_salt.is_none());
            assert!(state.state.password_hash.is_none());
            let session = state
                .setup(&fresh_token, "pw", 1001)
                .expect("setup after repair")
                .expect("session token");
            assert!(state.validate(&session, 1002).expect("validate"));
            assert!(state.login("pw", 1003).expect("login").is_some());
        }
    }

    #[test]
    fn persisted_state_can_be_reloaded() {
        let db = temp_db();
        let path = db.path();
        let (mut state, token) = AuthState::open(&path, 1000).expect("open auth state");
        let session = state
            .setup(&token, "pw", 1000)
            .expect("setup")
            .expect("session token");
        let (mut reloaded, setup_token) = AuthState::open(&path, 1001).expect("reload");
        assert!(setup_token.is_empty());
        assert!(reloaded.validate(&session, 1002).expect("validate"));
        assert!(reloaded.login("pw", 1002).expect("login").is_some());
    }

    #[test]
    fn password_hash_uses_pbkdf2_and_salted_output_differs() {
        let hash_a = hash_password("salt-a", "correct horse battery staple");
        let hash_b = hash_password("salt-b", "correct horse battery staple");
        assert_ne!(hash_a, hash_b);
        assert_eq!(
            hash_a,
            hash_password("salt-a", "correct horse battery staple")
        );
        assert_ne!(hash_a, hash_password("salt-a", "wrong password"));
        assert_eq!(hash_a.len(), 64);
    }

    #[test]
    fn password_predicates_cover_every_credential_shape() {
        let db = temp_db();
        let (mut state, original_token) =
            AuthState::open(&db.path(), 1000).expect("open auth state");
        // Unconfigured: no hash, no salt; neither predicate burns PBKDF2.
        assert!(state.installed_password().is_none());
        assert!(!state.password_configured_and_matches("pw"));

        // Salt only: half-written credentials never match.
        state.state.password_salt = Some("salt".to_owned());
        assert!(state.installed_password().is_none());
        assert!(!state.password_configured_and_matches("pw"));

        // Hash only: still half-written.
        state.state.password_salt = None;
        state.state.password_hash = Some(hash_password("salt", "pw"));
        assert!(state.installed_password().is_none());
        assert!(!state.password_configured_and_matches("pw"));

        // Installed: the same predicate distinguishes match from mismatch, and
        // both the setup guard and the login guard use it. Setup must happen
        // with the token minted on the first open; reopening a pending token is
        // idempotent and returns no raw token. Restore a complete credential
        // pair in memory using the first-open token, then install it properly.
        let (mut configured, token) = AuthState::open(&db.path(), 1001).expect("reopen auth state");
        assert!(token.is_empty(), "pending setup token is not recoverable");
        configured.state.setup_token_hash = Some(hash_token(&original_token));
        configured
            .setup(&original_token, "pw", 1002)
            .expect("setup password")
            .expect("session token");
        assert!(configured.installed_password().is_some());
        assert!(configured.password_configured_and_matches("pw"));
        assert!(!configured.password_configured_and_matches("bad"));
    }

    #[test]
    fn constant_eq_covers_all_branches() {
        assert!(constant_eq("a1b2c3", "a1b2c3"));
        assert!(constant_eq(
            &hash_token("fixed"),
            "992a93455c71fedd36ac9bbc439952c041cf61445958472af479269b8d873513"
        ));
        assert!(!constant_eq("a1b2", "a1b2c3")); // mismatched length
        assert!(!constant_eq("a1b2c4", "a1b2c3")); // same length, different byte
    }

    #[test]
    fn password_matches_rejects_wrong_password_and_hash() {
        let hash = hash_password("salt", "pw");
        assert!(password_matches("salt", &hash, "pw"));
        assert!(!password_matches("salt", &hash, "bad"));
        assert!(!password_matches("salt", "short", "pw"));
    }

    #[test]
    fn write_state_helper_covers_parent_and_rename_failures() {
        assert!(matches!(
            auth_parent(Path::new("/")),
            Err(AuthError::Path(_))
        ));

        let db = temp_db();
        let db_path = db.path();
        let auth_path = db_path.parent().expect("parent").join(AUTH_FILE);
        let state = test_state();
        let temp = temp_state_path(db_path.parent().expect("parent"), &AtomicU64::new(0));
        File::create(&temp).expect("create temp state file");
        let cleanup = clean_temp_state(
            &temp,
            AuthError::Io("cannot rename temporary state".to_owned()),
        );
        assert!(
            matches!(cleanup, AuthError::Io(message) if message.contains("cannot rename temporary state"))
        );

        fs::create_dir(&auth_path).expect("create directory at auth path");
        let error = write_state(&auth_path, &state, &AtomicU64::new(1))
            .expect_err("rename into a directory must fail");
        assert!(
            matches!(error, AuthError::Io(message) if message.contains("cannot rename temporary"))
        );
        fs::remove_dir(&auth_path).expect("remove blocker directory");
    }

    #[test]
    fn write_state_reports_write_and_cleanup_failures() {
        let db = temp_db();
        let db_path = db.path();
        let parent = db_path.parent().expect("parent");

        let write_temp = temp_state_path(parent, &AtomicU64::new(99));
        let write_file = File::create(&write_temp).expect("create write-failure temp file");
        let write_error = finalize_temp_state(
            &db_path,
            parent,
            &write_temp,
            write_file,
            Err(std::io::Error::other("injected write failure")),
        )
        .expect_err("injected write failure must be reported");
        assert!(
            matches!(&write_error, AuthError::Io(message) if message.contains("cannot write temporary") && message.contains("injected write failure")),
            "unexpected error: {write_error:?}"
        );
        assert!(
            !write_temp.exists(),
            "write-failure temp file must be cleaned"
        );

        let state = test_state();
        let temp = temp_state_path(parent, &AtomicU64::new(0));
        fs::create_dir(&temp).expect("create directory at temporary path");
        let cleanup = clean_temp_state(
            &temp,
            AuthError::Io("cannot write temporary state".to_owned()),
        );
        assert!(
            matches!(cleanup, AuthError::Io(message) if message.contains("cleanup of") && message.contains("failed"))
        );
        fs::remove_dir(&temp).expect("remove blocker directory");

        let rename_temp = temp_state_path(parent, &AtomicU64::new(1));
        fs::create_dir(&rename_temp).expect("create directory at rename temp path");
        let cleanup = clean_temp_state(
            &rename_temp,
            AuthError::Io("cannot rename temporary state".to_owned()),
        );
        assert!(
            matches!(cleanup, AuthError::Io(message) if message.contains("cleanup of") && message.contains("failed"))
        );
        fs::remove_dir(&rename_temp).expect("remove blocker directory");

        let blocked = parent.join(format!("blocked-{}", AUTH_FILE));
        fs::create_dir(&blocked).expect("create blocked auth directory");
        let error = write_state(&blocked, &state, &AtomicU64::new(2))
            .expect_err("rename to a directory must fail");
        assert!(
            matches!(error, AuthError::Io(message) if message.contains("cannot rename temporary"))
        );
        fs::remove_dir(&blocked).expect("remove blocked auth directory");

        let write_failure_dir = parent.join("write-failure");
        fs::create_dir(&write_failure_dir).expect("create write failure directory");
        let reserved =
            write_failure_dir.join(format!(".{}.{}.{}.tmp", AUTH_FILE, std::process::id(), 6));
        fs::write(&reserved, b"reserved").expect("reserve temp name");
        let error = write_state(
            &write_failure_dir.join("reserved"),
            &state,
            &AtomicU64::new(6),
        )
        .expect_err("reserved temporary file must fail");
        assert!(
            matches!(&error, AuthError::Io(message) if message.contains("cannot open temporary")),
            "unexpected error: {error:?}"
        );
        fs::remove_dir_all(&write_failure_dir).expect("remove write failure directory");
    }

    #[test]
    fn error_display_covers_all_variants() {
        assert_eq!(AuthError::Path("p".into()).to_string(), "p");
        assert_eq!(AuthError::Io("io".into()).to_string(), "io");
        assert_eq!(AuthError::State("state".into()).to_string(), "state");
        assert_eq!(AuthError::Random("random".into()).to_string(), "random");
        assert_eq!(
            AuthError::RateLocked.to_string(),
            "too many failed password attempts; retry later"
        );
    }

    #[test]
    fn open_rejects_path_without_parent() {
        let error = AuthState::open(Path::new("/"), 1000).expect_err("missing parent");
        assert!(matches!(error, AuthError::Path(_)));
    }

    #[test]
    fn open_rejects_uncreatable_parent() {
        let db = temp_db();
        let blocker = db.path().parent().expect("parent").join("blocker");
        fs::write(&blocker, b"not a directory").expect("write blocker");
        let error = AuthState::open(&blocker.join("db.sqlite"), 1000).expect_err("bad parent");
        assert!(matches!(error, AuthError::Io(_)));
    }

    #[test]
    fn open_rejects_invalid_state_json() {
        let db = temp_db();
        let auth_path = db.path().parent().expect("parent").join(AUTH_FILE);
        fs::write(&auth_path, "{").expect("write invalid auth state");
        let error = AuthState::open(&db.path(), 1000).expect_err("invalid json");
        assert!(matches!(error, AuthError::State(_)));
    }

    #[test]
    fn open_rejects_unreadable_state_file() {
        let db = temp_db();
        let auth_path = db.path().parent().expect("parent").join(AUTH_FILE);
        fs::create_dir(&auth_path).expect("create directory at auth path");
        let error = AuthState::open(&db.path(), 1000).expect_err("unreadable state");
        assert!(matches!(error, AuthError::Io(_)));
    }

    #[test]
    fn temp_db_reports_cleanup_failure() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let calls = Arc::new(AtomicUsize::new(0));
        let observer = Arc::clone(&calls);
        let db = TempDb::new("fd-hub-auth-cleanup", move |_error| {
            observer.fetch_add(1, Ordering::Relaxed);
        })
        .expect("create temp db dir");
        db.sabotage_cleanup().expect("sabotage cleanup");
        drop(db);
        assert!(calls.load(Ordering::Relaxed) >= 1);
    }
}
