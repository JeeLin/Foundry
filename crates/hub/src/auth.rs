//! Single-user web authentication state persisted next to the Hub database.
//!
//! Web credentials are independent from node key pairs: this module never
//! signs or verifies device messages, and node keys never unlock a session.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const AUTH_FILE: &str = "auth.json";
const SESSION_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;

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
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Path(msg) | Self::Io(msg) | Self::State(msg) | Self::Random(msg) => {
                write!(f, "{msg}")
            }
        }
    }
}

impl std::error::Error for AuthError {}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredState {
    setup_token_hash: Option<String>,
    password_salt: Option<String>,
    password_hash: Option<String>,
    sessions: Vec<StoredSession>,
}

impl StoredState {
    fn new(setup_token_hash: String) -> Self {
        Self {
            setup_token_hash: Some(setup_token_hash),
            password_salt: None,
            password_hash: None,
            sessions: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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
}

impl AuthState {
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
                let raw_token = random_hex(32)?;
                let stored = StoredState::new(hash_token(&raw_token));
                write_state(&path, &stored)?;
                stored
            }
            Err(error) => {
                return Err(AuthError::Io(format!(
                    "cannot read {}: {error}",
                    path.display()
                )))
            }
        };
        let setup_token = match state.setup_token_hash.as_deref() {
            Some(_) => read_or_regen_setup_token(&path, &mut state, now)?,
            None => String::new(),
        };
        Ok((Self { path, state }, setup_token))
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
        let salt = random_hex(32)?;
        let password_hash = hash_password(&salt, password);
        self.state.setup_token_hash = None;
        self.state.password_salt = Some(salt);
        self.state.password_hash = Some(password_hash);
        self.state.sessions.clear();
        let token = new_session(&mut self.state, now)?;
        write_state(&self.path, &self.state)?;
        Ok(Some(token))
    }

    /// Verify a password and issue a new session token. `Ok(None)` means the
    /// credentials are invalid; callers must not disclose which part failed.
    pub fn login(&mut self, password: &str, now: i64) -> Result<Option<String>, AuthError> {
        let (Some(salt), Some(expected)) = (
            self.state.password_salt.as_deref(),
            self.state.password_hash.as_deref(),
        ) else {
            return Ok(None);
        };
        if !constant_eq(&hash_password(salt, password), expected) {
            return Ok(None);
        }
        let token = new_session(&mut self.state, now)?;
        write_state(&self.path, &self.state)?;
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
            write_state(&self.path, &self.state)?;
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
        if new_password.is_empty() {
            return Ok(None);
        }
        let (Some(salt), Some(expected)) = (
            self.state.password_salt.as_deref(),
            self.state.password_hash.as_deref(),
        ) else {
            return Ok(None);
        };
        if !constant_eq(&hash_password(salt, current_password), expected) {
            return Ok(None);
        }
        let new_salt = random_hex(32)?;
        self.state.password_salt = Some(new_salt.clone());
        self.state.password_hash = Some(hash_password(&new_salt, new_password));
        self.state.sessions.clear();
        let token = new_session(&mut self.state, now)?;
        write_state(&self.path, &self.state)?;
        Ok(Some(token))
    }
}

fn read_or_regen_setup_token(
    path: &Path,
    state: &mut StoredState,
    now: i64,
) -> Result<String, AuthError> {
    let raw_token = random_hex(32)?;
    state.setup_token_hash = Some(hash_token(&raw_token));
    state.sessions.retain(|session| session.expires_at > now);
    write_state(path, state)?;
    Ok(raw_token)
}

fn new_session(state: &mut StoredState, now: i64) -> Result<String, AuthError> {
    let raw_token = random_hex(32)?;
    state.sessions.push(StoredSession {
        token_hash: hash_token(&raw_token),
        expires_at: now.saturating_add(SESSION_TTL_MS),
    });
    Ok(raw_token)
}

fn write_state(path: &Path, state: &StoredState) -> Result<(), AuthError> {
    let text = serde_json::to_vec(state)
        .map_err(|error| AuthError::State(format!("cannot encode auth state: {error}")))?;
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|error| AuthError::Io(format!("cannot open {}: {error}", path.display())))?;
    file.write_all(&text)
        .map_err(|error| AuthError::Io(format!("cannot write {}: {error}", path.display())))?;
    file.flush()
        .map_err(|error| AuthError::Io(format!("cannot flush {}: {error}", path.display())))?;
    Ok(())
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

fn hash_password(salt: &str, password: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(salt.as_bytes());
    hasher.update(password.as_bytes());
    hex::encode(hasher.finalize())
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
    use test_support::TempDb;

    fn temp_db() -> TempDb {
        TempDb::new("af-hub-auth", |_error| {}).expect("create temp db dir")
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
    fn reopen_generates_a_fresh_setup_token() {
        let db = temp_db();
        let (_, first) = AuthState::open(&db.path(), 1000).expect("first open");
        let (_, second) = AuthState::open(&db.path(), 1001).expect("second open");
        assert_ne!(first, second);
    }

    #[test]
    fn setup_success_sets_password_and_returns_session() {
        let db = temp_db();
        let (mut state, token) = AuthState::open(&db.path(), 1000).expect("open auth state");
        let session = state
            .setup(&token, "pw", 1000)
            .expect("setup")
            .expect("session token");
        assert!(state.state.setup_token_hash.is_none());
        assert_eq!(state.state.sessions.len(), 1);
        assert!(state.validate(&session, 1001).expect("validate"));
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
    fn expired_session_is_not_valid() {
        let db = temp_db();
        let (mut state, token) = AuthState::open(&db.path(), 1000).expect("open auth state");
        let session = state
            .setup(&token, "pw", 1000)
            .expect("setup")
            .expect("session token");
        assert!(state
            .validate(&session, 999 + SESSION_TTL_MS)
            .expect("validate"));
        assert!(!state
            .validate(&session, 1001 + SESSION_TTL_MS)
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
    fn constant_eq_covers_all_branches() {
        assert!(constant_eq("abc", "abc"));
        assert!(!constant_eq("ab", "abc"));
        assert!(!constant_eq("abd", "abc"));
    }

    #[test]
    fn error_display_covers_all_variants() {
        assert_eq!(AuthError::Path("p".into()).to_string(), "p");
        assert_eq!(AuthError::Io("io".into()).to_string(), "io");
        assert_eq!(AuthError::State("state".into()).to_string(), "state");
        assert_eq!(AuthError::Random("random".into()).to_string(), "random");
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
        let db = TempDb::new("af-hub-auth-cleanup", move |_error| {
            observer.fetch_add(1, Ordering::Relaxed);
        })
        .expect("create temp db dir");
        db.sabotage_cleanup().expect("sabotage cleanup");
        drop(db);
        assert!(calls.load(Ordering::Relaxed) >= 1);
    }
}
