use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use hmac::Hmac;
use rand::rngs::OsRng;
use rand::RngCore;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const COOKIE_NAME: &str = "foundry_session";
const SESSION_TTL_SECS: i64 = 7 * 24 * 60 * 60;
const PASSWORD_SCHEME: &str = "pbkdf2-sha256";
const MAX_PASSWORD_ITERATIONS: u32 = 10_000_000;
const SCHEMA_VERSION: u32 = 5;

#[cfg(not(test))]
const PASSWORD_ITERATIONS: u32 = 600_000;
#[cfg(test)]
const PASSWORD_ITERATIONS: u32 = 1_000;

#[derive(Clone)]
pub struct AppState {
    conn: Arc<Mutex<Connection>>,
}

#[derive(Debug)]
pub enum AppError {
    BadRequest(&'static str),
    Unauthorized(&'static str),
    Internal(String),
}

impl std::fmt::Display for AppError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AppError::BadRequest(message) | AppError::Unauthorized(message) => {
                formatter.write_str(message)
            }
            AppError::Internal(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for AppError {}

impl From<rusqlite::Error> for AppError {
    fn from(value: rusqlite::Error) -> Self {
        AppError::Internal(value.to_string())
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            AppError::BadRequest(message) => (StatusCode::BAD_REQUEST, message.to_string()),
            AppError::Unauthorized(message) => (StatusCode::UNAUTHORIZED, message.to_string()),
            AppError::Internal(message) => (StatusCode::INTERNAL_SERVER_ERROR, message),
        };
        (status, Json(ErrorResponse { error: message })).into_response()
    }
}

#[derive(Serialize)]
pub struct AuthStateResponse {
    pub needs_setup: bool,
    pub authenticated: bool,
}

#[derive(Deserialize)]
pub struct PasswordRequest {
    pub password: String,
    #[serde(default)]
    pub confirm: String,
}

#[derive(Serialize)]
pub struct OkResponse {
    pub ok: bool,
}

#[derive(Serialize)]
struct ErrorResponse {
    error: String,
}

enum PasswordCheck {
    Valid,
    ValidLegacy,
    Invalid,
}

fn pbkdf2_sha256(password: &[u8], salt: &[u8], iterations: u32) -> Result<[u8; 32], AppError> {
    let mut output = [0u8; 32];
    pbkdf2::pbkdf2::<Hmac<Sha256>>(password, salt, iterations, &mut output)
        .map_err(|error| AppError::Internal(format!("password hash failed: {error}")))?;
    Ok(output)
}

fn hash_password(password: &str) -> Result<String, AppError> {
    let mut salt = [0u8; 16];
    OsRng.fill_bytes(&mut salt);
    let hash = pbkdf2_sha256(password.as_bytes(), &salt, PASSWORD_ITERATIONS)?;
    Ok(format!(
        "{}${}${}${}",
        PASSWORD_SCHEME,
        PASSWORD_ITERATIONS,
        hex::encode(salt),
        hex::encode(hash)
    ))
}

fn legacy_hash(password: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(password.as_bytes());
    format!("{:x}", hasher.finalize())
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

fn verify_password(stored: &str, password: &str) -> Result<PasswordCheck, AppError> {
    let prefix = format!("{PASSWORD_SCHEME}$");
    if let Some(rest) = stored.strip_prefix(&prefix) {
        let mut parts = rest.split('$');
        let iterations = parts
            .next()
            .and_then(|value| value.parse::<u32>().ok())
            .filter(|value| (1..=MAX_PASSWORD_ITERATIONS).contains(value))
            .ok_or_else(|| AppError::Internal("stored password hash is invalid".to_string()))?;
        let salt = parts
            .next()
            .ok_or_else(|| AppError::Internal("stored password hash is invalid".to_string()))?;
        let expected = parts
            .next()
            .ok_or_else(|| AppError::Internal("stored password hash is invalid".to_string()))?;
        if parts.next().is_some() {
            return Err(AppError::Internal(
                "stored password hash is invalid".to_string(),
            ));
        }
        let salt = hex::decode(salt)
            .map_err(|error| AppError::Internal(format!("stored salt is invalid: {error}")))?;
        let expected = hex::decode(expected)
            .map_err(|error| AppError::Internal(format!("stored hash is invalid: {error}")))?;
        let actual = pbkdf2_sha256(password.as_bytes(), &salt, iterations)?;
        return Ok(if constant_time_eq(&actual, &expected) {
            PasswordCheck::Valid
        } else {
            PasswordCheck::Invalid
        });
    }
    let legacy = legacy_hash(password);
    Ok(if constant_time_eq(legacy.as_bytes(), stored.as_bytes()) {
        PasswordCheck::ValidLegacy
    } else {
        PasswordCheck::Invalid
    })
}

fn unix_seconds() -> i64 {
    match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(duration) => duration.as_secs() as i64,
        Err(_) => 0,
    }
}

fn random_token() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|byte| format!("{:02x}", byte)).collect()
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .filter_map(|part| part.trim().split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value.to_string())
}

fn session_cookie(token: &str, max_age: i64) -> Result<HeaderMap, AppError> {
    let mut headers = HeaderMap::new();
    let value = format!(
        "{}={}; HttpOnly; SameSite=Lax; Path=/; Max-Age={}",
        COOKIE_NAME, token, max_age
    );
    let header_value =
        HeaderValue::from_str(&value).map_err(|error| AppError::Internal(error.to_string()))?;
    headers.insert(header::SET_COOKIE, header_value);
    Ok(headers)
}

fn table_has_column(conn: &Connection, table: &str, column: &str) -> Result<bool, AppError> {
    let found: Option<u8> = conn
        .query_row(
            "SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2",
            params![table, column],
            |row| row.get(0),
        )
        .optional()?;
    Ok(found.is_some())
}

fn migrate_sessions(conn: &Connection) -> Result<(), AppError> {
    if table_has_column(conn, "sessions", "expires_at")? {
        return Ok(());
    }
    conn.execute_batch(&format!(
        "ALTER TABLE sessions RENAME TO sessions_legacy;
         CREATE TABLE sessions (
             token TEXT PRIMARY KEY,
             created_at INTEGER NOT NULL,
             expires_at INTEGER NOT NULL
         );
         INSERT INTO sessions (token, created_at, expires_at)
           SELECT token,
                  CASE WHEN CAST(created_at AS INTEGER) > 0
                       THEN CAST(created_at AS INTEGER)
                       ELSE strftime('%s', 'now') END,
                  CASE WHEN CAST(created_at AS INTEGER) > 0
                       THEN CAST(created_at AS INTEGER)
                       ELSE strftime('%s', 'now') END + {SESSION_TTL_SECS}
           FROM sessions_legacy;
         DROP TABLE sessions_legacy;"
    ))?;
    Ok(())
}

fn migrate_resources(conn: &Connection) -> Result<(), AppError> {
    if !table_has_column(conn, "resources", "fd_sensitive")? {
        conn.execute(
            "ALTER TABLE resources ADD COLUMN fd_sensitive INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    if !table_has_column(conn, "resources", "fd_task_grants")? {
        conn.execute(
            "ALTER TABLE resources ADD COLUMN fd_task_grants TEXT NOT NULL DEFAULT ''",
            [],
        )?;
        return Ok(());
    }
    let declared: String = conn.query_row(
        "SELECT type FROM pragma_table_info('resources') WHERE name = 'fd_task_grants'",
        [],
        |row| row.get(0),
    )?;
    if declared.eq_ignore_ascii_case("TEXT") {
        return Ok(());
    }
    // The column used to be declared INTEGER; grants are a comma-separated id
    // list, so rebuild the table with TEXT affinity and drop the old 0 default.
    conn.execute_batch(
        "ALTER TABLE resources RENAME TO resources_legacy;
         CREATE TABLE resources (
             environment TEXT NOT NULL,
             id INTEGER NOT NULL,
             name TEXT NOT NULL,
             address TEXT NOT NULL,
             mcp INTEGER NOT NULL DEFAULT 0,
             mode TEXT NOT NULL DEFAULT '只读',
             fd_sensitive INTEGER NOT NULL DEFAULT 0,
             fd_task_grants TEXT NOT NULL DEFAULT '',
             PRIMARY KEY (environment, id)
         );
         INSERT INTO resources (environment, id, name, address, mcp, mode, fd_sensitive, fd_task_grants)
           SELECT environment, id, name, address, mcp, mode, fd_sensitive,
                  CASE WHEN CAST(fd_task_grants AS TEXT) IN ('', '0') THEN ''
                       ELSE CAST(fd_task_grants AS TEXT) END
           FROM resources_legacy;
         DROP TABLE resources_legacy;",
    )?;
    Ok(())
}

fn migrate_task_columns(conn: &Connection) -> Result<(), AppError> {
    for column in [
        "fd_step",
        "fd_review",
        "fd_bugs",
        "fd_report",
        "fd_git_ref",
        "fd_events",
    ] {
        if !table_has_column(conn, "project_tasks", column)? {
            conn.execute(
                &format!("ALTER TABLE project_tasks ADD COLUMN {column} TEXT NOT NULL DEFAULT ''"),
                [],
            )?;
        }
    }
    Ok(())
}

pub fn initialize(conn: &mut Connection) -> Result<(), AppError> {
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "busy_timeout", "5000")?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
        [],
    )?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS sessions (token TEXT PRIMARY KEY, created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL)",
        [],
    )?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS environments (name TEXT PRIMARY KEY, config_version INTEGER NOT NULL DEFAULT 1, sync_status TEXT NOT NULL DEFAULT '待同步', synced_at INTEGER NOT NULL DEFAULT 0, next_resource_id INTEGER NOT NULL DEFAULT 1)",
        [],
    )?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS resources (environment TEXT NOT NULL, id INTEGER NOT NULL, name TEXT NOT NULL, address TEXT NOT NULL, mcp INTEGER NOT NULL DEFAULT 0, mode TEXT NOT NULL DEFAULT '只读', fd_sensitive INTEGER NOT NULL DEFAULT 0, fd_task_grants TEXT NOT NULL DEFAULT '', PRIMARY KEY (environment, id))",
        [],
    )?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS config_items (id INTEGER PRIMARY KEY AUTOINCREMENT, environment TEXT NOT NULL, group_name TEXT NOT NULL, name TEXT NOT NULL, value TEXT NOT NULL, secret INTEGER NOT NULL DEFAULT 0)",
        [],
    )?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS projects (name TEXT PRIMARY KEY, environment TEXT NOT NULL DEFAULT '', archived INTEGER NOT NULL DEFAULT 0)",
        [],
    )?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS project_tasks (id TEXT PRIMARY KEY, title TEXT NOT NULL, status TEXT NOT NULL, meta TEXT NOT NULL DEFAULT '', why TEXT NOT NULL DEFAULT '')",
        [],
    )?;
    migrate_sessions(conn)?;
    migrate_resources(conn)?;
    migrate_task_columns(conn)?;
    conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    Ok(())
}

impl AppState {
    pub fn open(path: &Path) -> Result<Self, AppError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| AppError::Internal(error.to_string()))?;
        }
        let mut conn = Connection::open(path)?;
        initialize(&mut conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    #[cfg(test)]
    pub fn from_connection(conn: Connection) -> Result<Self, AppError> {
        let mut conn = conn;
        initialize(&mut conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn default_path() -> PathBuf {
        let base = std::env::var_os("FDHUB_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("data"));
        base.join("foundry.db")
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>, AppError> {
        self.conn
            .lock()
            .map_err(|error| AppError::Internal(error.to_string()))
    }

    fn password_hash(&self) -> Result<Option<String>, AppError> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare("SELECT value FROM settings WHERE key = 'password_hash'")?;
        let mut rows = stmt.query([])?;
        match rows.next()? {
            Some(row) => Ok(Some(row.get(0)?)),
            None => Ok(None),
        }
    }

    fn session_valid(&self, token: Option<String>) -> Result<bool, AppError> {
        let Some(token) = token else {
            return Ok(false);
        };
        let conn = self.lock()?;
        let found: Option<u8> = conn
            .query_row(
                "SELECT 1 FROM sessions WHERE token = ?1 AND expires_at > ?2",
                params![token, unix_seconds()],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    pub fn state(&self, headers: &HeaderMap) -> Result<AuthStateResponse, AppError> {
        let needs_setup = self.password_hash()?.is_none();
        let token = cookie_value(headers, COOKIE_NAME);
        Ok(AuthStateResponse {
            needs_setup,
            authenticated: self.session_valid(token)?,
        })
    }

    pub fn setup(&self, request: PasswordRequest) -> Result<Json<OkResponse>, AppError> {
        if request.password.len() < 8 {
            return Err(AppError::BadRequest(
                "password must be at least 8 characters",
            ));
        }
        if request.password != request.confirm {
            return Err(AppError::BadRequest("passwords do not match"));
        }
        if self.password_hash()?.is_some() {
            return Err(AppError::BadRequest("password is already set"));
        }
        let hash = hash_password(&request.password)?;
        let conn = self.lock()?;
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('password_hash', ?1)",
            params![hash],
        )?;
        Ok(Json(OkResponse { ok: true }))
    }

    pub fn login(
        &self,
        request: PasswordRequest,
    ) -> Result<(HeaderMap, Json<OkResponse>), AppError> {
        let stored = self
            .password_hash()?
            .ok_or(AppError::BadRequest("password is not set"))?;
        match verify_password(&stored, &request.password)? {
            PasswordCheck::Valid => {}
            PasswordCheck::ValidLegacy => {
                let upgraded = hash_password(&request.password)?;
                let conn = self.lock()?;
                conn.execute(
                    "UPDATE settings SET value = ?1 WHERE key = 'password_hash'",
                    params![upgraded],
                )?;
            }
            PasswordCheck::Invalid => {
                return Err(AppError::BadRequest("invalid password"));
            }
        }
        let token = random_token();
        let now = unix_seconds();
        let conn = self.lock()?;
        conn.execute("DELETE FROM sessions WHERE expires_at <= ?1", params![now])?;
        conn.execute(
            "INSERT INTO sessions (token, created_at, expires_at) VALUES (?1, ?2, ?3)",
            params![token, now, now + SESSION_TTL_SECS],
        )?;
        Ok((
            session_cookie(&token, SESSION_TTL_SECS)?,
            Json(OkResponse { ok: true }),
        ))
    }

    pub fn renew(
        &self,
        request: PasswordRequest,
    ) -> Result<(HeaderMap, Json<OkResponse>), AppError> {
        self.login(request)
    }

    pub async fn require_login(
        State(state): State<Arc<AppState>>,
        request: Request,
        next: Next,
    ) -> Result<axum::response::Response, AppError> {
        let token = cookie_value(request.headers(), COOKIE_NAME);
        if !state.session_valid(token)? {
            return Err(AppError::Unauthorized("login required"));
        }
        Ok(next.run(request).await)
    }

    pub fn logout(&self, headers: &HeaderMap) -> Result<HeaderMap, AppError> {
        if let Some(token) = cookie_value(headers, COOKIE_NAME) {
            let conn = self.lock()?;
            conn.execute("DELETE FROM sessions WHERE token = ?1", params![token])?;
        }
        session_cookie("", 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::OptionalExtension;

    fn state() -> AppState {
        AppState::from_connection(Connection::open_in_memory().unwrap()).unwrap()
    }

    fn headers(cookie: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, HeaderValue::from_str(cookie).unwrap());
        headers
    }

    fn cookie_of(headers: &HeaderMap) -> String {
        headers
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string()
    }

    #[test]
    fn setup_login_renew_and_logout_flow() {
        let app = state();
        let empty = HeaderMap::new();
        assert!(app.state(&empty).unwrap().needs_setup);
        assert!(!app.state(&empty).unwrap().authenticated);

        let request = PasswordRequest {
            password: "foundry2026".to_string(),
            confirm: "foundry2026".to_string(),
        };
        let _response = app.setup(request).unwrap();
        assert!(!app.state(&empty).unwrap().needs_setup);

        let bad = PasswordRequest {
            password: "short".to_string(),
            confirm: "short".to_string(),
        };
        assert!(app.setup(bad).is_err());

        let mismatch = PasswordRequest {
            password: "foundry2026".to_string(),
            confirm: "different1".to_string(),
        };
        assert!(app.setup(mismatch).is_err());

        let already = PasswordRequest {
            password: "another-pass".to_string(),
            confirm: "another-pass".to_string(),
        };
        assert!(app.setup(already).is_err());

        let (login_headers, _) = app
            .login(PasswordRequest {
                password: "foundry2026".to_string(),
                confirm: String::new(),
            })
            .unwrap();
        assert!(login_headers
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("Max-Age="));
        let cookie = cookie_of(&login_headers);
        assert!(app.state(&headers(&cookie)).unwrap().authenticated);

        let invalid = app.login(PasswordRequest {
            password: "wrong-password".to_string(),
            confirm: String::new(),
        });
        assert!(invalid.is_err());

        let (renew_headers, _) = app
            .renew(PasswordRequest {
                password: "foundry2026".to_string(),
                confirm: String::new(),
            })
            .unwrap();
        assert!(renew_headers.contains_key(header::SET_COOKIE));

        let logout_headers = app.logout(&headers(&cookie)).unwrap();
        assert!(logout_headers
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("Max-Age=0"));
        assert!(!app.state(&headers(&cookie)).unwrap().authenticated);
    }

    #[test]
    fn login_without_setup_returns_error() {
        let app = state();
        let result = app.login(PasswordRequest {
            password: "anything1".to_string(),
            confirm: String::new(),
        });
        assert!(result.is_err());
    }

    #[test]
    fn logout_without_cookie_clears_cookie() {
        let app = state();
        let headers = app.logout(&HeaderMap::new()).unwrap();
        assert!(headers.contains_key(header::SET_COOKIE));
    }

    #[test]
    fn expired_sessions_are_rejected() {
        let app = state();
        assert!(app
            .setup(PasswordRequest {
                password: "foundry2026".to_string(),
                confirm: "foundry2026".to_string(),
            })
            .is_ok());
        {
            let conn = app.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO sessions (token, created_at, expires_at) VALUES ('stale', 1, 2)",
                [],
            )
            .unwrap();
        }
        assert!(
            !app.state(&headers("foundry_session=stale"))
                .unwrap()
                .authenticated
        );
    }

    #[test]
    fn legacy_password_hash_is_upgraded_on_login() {
        let app = state();
        {
            let conn = app.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO settings (key, value) VALUES ('password_hash', ?1)",
                params![legacy_hash("foundry2026")],
            )
            .unwrap();
        }
        assert!(app
            .login(PasswordRequest {
                password: "foundry2026".to_string(),
                confirm: String::new(),
            })
            .is_ok());
        let stored = app.password_hash().unwrap().unwrap();
        assert!(stored.starts_with(&format!("{PASSWORD_SCHEME}$")));
    }

    #[test]
    fn malformed_stored_hash_is_an_error() {
        let app = state();
        for stored in [
            "pbkdf2-sha256$not-a-number$aa$bb",
            "pbkdf2-sha256$1000$aa",
            "pbkdf2-sha256$1000$aa$bb$cc",
            "pbkdf2-sha256$1000$zz$bb",
            "pbkdf2-sha256$1000$aa$zz",
            "pbkdf2-sha256$0$aa$bb",
        ] {
            let conn = app.conn.lock().unwrap();
            conn.execute("DELETE FROM settings WHERE key = 'password_hash'", [])
                .unwrap();
            conn.execute(
                "INSERT INTO settings (key, value) VALUES ('password_hash', ?1)",
                params![stored],
            )
            .unwrap();
            drop(conn);
            assert!(
                app.login(PasswordRequest {
                    password: "foundry2026".to_string(),
                    confirm: String::new(),
                })
                .is_err(),
                "stored hash {stored} should be rejected"
            );
        }
    }

    #[test]
    fn poisoned_lock_is_reported() {
        let app = state();
        let clone = app.clone();
        let handle = std::thread::spawn(move || {
            let _guard = clone.conn.lock().unwrap();
            panic!("poison");
        });
        assert!(handle.join().is_err());
        assert!(app.state(&HeaderMap::new()).is_err());
    }

    #[tokio::test]
    async fn app_error_converts_to_response() {
        let bad = AppError::BadRequest("bad").into_response();
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            bad.headers()
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("application/json")
        );
        assert_eq!(
            axum::body::to_bytes(bad.into_body(), 1024).await.unwrap(),
            r#"{"error":"bad"}"#
        );
        let unauthorized = AppError::Unauthorized("login required").into_response();
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            axum::body::to_bytes(unauthorized.into_body(), 1024)
                .await
                .unwrap(),
            r#"{"error":"login required"}"#
        );
        let internal = AppError::Internal("oops".to_string()).into_response();
        assert_eq!(internal.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            axum::body::to_bytes(internal.into_body(), 1024)
                .await
                .unwrap(),
            r#"{"error":"oops"}"#
        );
    }

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn default_path_is_stable() {
        let _guard = ENV_LOCK.lock().unwrap();
        std::env::remove_var("FDHUB_DATA_DIR");
        assert_eq!(AppState::default_path(), PathBuf::from("data/foundry.db"));
    }

    #[test]
    fn default_path_uses_data_dir_override() {
        let _guard = ENV_LOCK.lock().unwrap();
        std::env::set_var("FDHUB_DATA_DIR", "/tmp/foundry-data");
        assert_eq!(
            AppState::default_path(),
            PathBuf::from("/tmp/foundry-data/foundry.db")
        );
        std::env::remove_var("FDHUB_DATA_DIR");
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("foundry-{tag}-{}", std::process::id()));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).unwrap();
        }
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn open_upgrades_legacy_database_schema() {
        let dir = temp_dir("migrate");
        let path = dir.join("foundry.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute(
                "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
                [],
            )
            .unwrap();
            conn.execute(
                "CREATE TABLE sessions (token TEXT PRIMARY KEY, created_at TEXT NOT NULL)",
                [],
            )
            .unwrap();
            conn.execute(
                "CREATE TABLE resources (environment TEXT NOT NULL, id INTEGER NOT NULL, name TEXT NOT NULL, address TEXT NOT NULL, mcp INTEGER NOT NULL DEFAULT 0, mode TEXT NOT NULL DEFAULT '只读', fd_sensitive INTEGER NOT NULL DEFAULT 0, fd_task_grants INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (environment, id))",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO resources (environment, id, name, address, fd_task_grants) VALUES ('主环境', 1, 'db', 'mysql://db', '#42,#43')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO sessions (token, created_at) VALUES ('legacy-token', '1000')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO settings (key, value) VALUES ('password_hash', 'legacy')",
                [],
            )
            .unwrap();
        }
        let state = AppState::open(&path).unwrap();
        let conn = state.conn.lock().unwrap();
        for table in [
            "settings",
            "sessions",
            "environments",
            "resources",
            "config_items",
            "projects",
            "project_tasks",
        ] {
            let found: Option<u8> = conn
                .query_row(
                    "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    params![table],
                    |row| row.get(0),
                )
                .optional()
                .unwrap();
            assert!(found.is_some(), "missing table {table}");
        }
        let version: u32 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        for column in [
            "fd_step",
            "fd_review",
            "fd_bugs",
            "fd_report",
            "fd_git_ref",
            "fd_events",
        ] {
            let found: Option<u8> = conn
                .query_row(
                    "SELECT 1 FROM pragma_table_info('project_tasks') WHERE name = ?1",
                    params![column],
                    |row| row.get(0),
                )
                .optional()
                .unwrap();
            assert!(found.is_some(), "missing column {column}");
        }
        let grants_type: String = conn
            .query_row(
                "SELECT type FROM pragma_table_info('resources') WHERE name = 'fd_task_grants'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(grants_type, "TEXT");
        let grants: String = conn
            .query_row(
                "SELECT fd_task_grants FROM resources WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(grants, "#42,#43");
        let expires: i64 = conn
            .query_row(
                "SELECT expires_at FROM sessions WHERE token = 'legacy-token'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(expires, 1000 + SESSION_TTL_SECS);
        let hash: String = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'password_hash'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(hash, "legacy");
        drop(conn);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn login_sessions_survive_reopen() {
        let dir = temp_dir("session");
        let path = dir.join("foundry.db");
        let state = AppState::open(&path).unwrap();
        let _setup = state
            .setup(PasswordRequest {
                password: "foundry2026".to_string(),
                confirm: "foundry2026".to_string(),
            })
            .unwrap();
        let (login_headers, _) = state
            .login(PasswordRequest {
                password: "foundry2026".to_string(),
                confirm: String::new(),
            })
            .unwrap();
        let cookie = cookie_of(&login_headers);
        assert!(state.state(&headers(&cookie)).unwrap().authenticated);
        drop(state);

        let reopened = AppState::open(&path).unwrap();
        assert!(reopened.state(&headers(&cookie)).unwrap().authenticated);
        reopened.logout(&headers(&cookie)).unwrap();
        assert!(!reopened.state(&headers(&cookie)).unwrap().authenticated);
        drop(reopened);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn open_creates_database_file() {
        let dir = temp_dir("auth");
        let path = dir.join("nested/foundry.db");
        let _state = AppState::open(&path).unwrap();
        assert!(path.is_file());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
