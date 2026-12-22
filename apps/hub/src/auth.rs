use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use rand::rngs::OsRng;
use rand::RngCore;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const COOKIE_NAME: &str = "foundry_session";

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
        match self {
            AppError::BadRequest(message) => (StatusCode::BAD_REQUEST, message).into_response(),
            AppError::Unauthorized(message) => (StatusCode::UNAUTHORIZED, message).into_response(),
            AppError::Internal(message) => {
                (StatusCode::INTERNAL_SERVER_ERROR, message).into_response()
            }
        }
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

fn hash_password(password: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(password.as_bytes());
    format!("{:x}", hasher.finalize())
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

fn set_cookie(token: &str) -> Result<HeaderMap, AppError> {
    let mut headers = HeaderMap::new();
    let value = format!("{}={}; HttpOnly; SameSite=Lax; Path=/", COOKIE_NAME, token);
    let header_value =
        HeaderValue::from_str(&value).map_err(|error| AppError::Internal(error.to_string()))?;
    headers.insert(header::SET_COOKIE, header_value);
    Ok(headers)
}

pub fn initialize(conn: &mut Connection) -> Result<(), AppError> {
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "busy_timeout", "5000")?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
        [],
    )?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS sessions (token TEXT PRIMARY KEY, created_at TEXT NOT NULL)",
        [],
    )?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS environments (name TEXT PRIMARY KEY, config_version INTEGER NOT NULL DEFAULT 1, sync_status TEXT NOT NULL DEFAULT '待同步', synced_at INTEGER NOT NULL DEFAULT 0, next_resource_id INTEGER NOT NULL DEFAULT 1)",
        [],
    )?;
    conn.execute(
        "CREATE TABLE IF NOT EXISTS resources (environment TEXT NOT NULL, id INTEGER NOT NULL, name TEXT NOT NULL, address TEXT NOT NULL, mcp INTEGER NOT NULL DEFAULT 0, mode TEXT NOT NULL DEFAULT '只读', PRIMARY KEY (environment, id))",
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
    for column in [
        "fd_step",
        "fd_review",
        "fd_bugs",
        "fd_report",
        "fd_git_ref",
        "fd_events",
    ] {
        conn.execute(
            &format!("ALTER TABLE project_tasks ADD COLUMN {column} TEXT NOT NULL DEFAULT ''"),
            [],
        )
        .or_else(|error| {
            if error.to_string().contains("duplicate column name") {
                Ok(0)
            } else {
                Err(error)
            }
        })?;
    }
    for column in ["fd_sensitive", "fd_task_grants"] {
        conn.execute(
            &format!("ALTER TABLE resources ADD COLUMN {column} INTEGER NOT NULL DEFAULT 0"),
            [],
        )
        .or_else(|error| {
            if error.to_string().contains("duplicate column name") {
                Ok(0)
            } else {
                Err(error)
            }
        })?;
    }
    conn.pragma_update(None, "user_version", 4)?;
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

    fn password_hash(&self) -> Result<Option<String>, AppError> {
        let conn = self
            .conn
            .lock()
            .map_err(|error| AppError::Internal(error.to_string()))?;
        let mut stmt = conn.prepare("SELECT value FROM settings WHERE key = 'password_hash'")?;
        let mut rows = stmt.query([])?;
        match rows.next()? {
            Some(row) => Ok(Some(row.get(0)?)),
            None => Ok(None),
        }
    }

    fn session_valid(&self, token: Option<String>) -> bool {
        let Some(token) = token else {
            return false;
        };
        let conn = match self.conn.lock() {
            Ok(conn) => conn,
            Err(_) => return false,
        };
        let found: Option<u8> = conn
            .query_row(
                "SELECT 1 FROM sessions WHERE token = ?1",
                params![token],
                |row| row.get(0),
            )
            .optional()
            .unwrap_or(None);
        found.is_some()
    }

    pub fn state(&self, headers: &HeaderMap) -> Result<AuthStateResponse, AppError> {
        let needs_setup = self.password_hash()?.is_none();
        let token = cookie_value(headers, COOKIE_NAME);
        Ok(AuthStateResponse {
            needs_setup,
            authenticated: self.session_valid(token),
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
        let conn = self
            .conn
            .lock()
            .map_err(|error| AppError::Internal(error.to_string()))?;
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES ('password_hash', ?1)",
            params![hash_password(&request.password)],
        )?;
        Ok(Json(OkResponse { ok: true }))
    }

    pub fn login(
        &self,
        request: PasswordRequest,
    ) -> Result<(HeaderMap, Json<OkResponse>), AppError> {
        let expected = self
            .password_hash()?
            .ok_or(AppError::BadRequest("password is not set"))?;
        if expected != hash_password(&request.password) {
            return Err(AppError::BadRequest("invalid password"));
        }
        let token = random_token();
        let conn = self
            .conn
            .lock()
            .map_err(|error| AppError::Internal(error.to_string()))?;
        conn.execute(
            "INSERT OR REPLACE INTO sessions (token, created_at) VALUES (?1, ?2)",
            params![token, unix_seconds()],
        )?;
        Ok((set_cookie(&token)?, Json(OkResponse { ok: true })))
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
        if !state.session_valid(token) {
            return Err(AppError::Unauthorized("login required"));
        }
        Ok(next.run(request).await)
    }

    pub fn logout(&self, headers: &HeaderMap) -> Result<HeaderMap, AppError> {
        if let Some(token) = cookie_value(headers, COOKIE_NAME) {
            let conn = self
                .conn
                .lock()
                .map_err(|error| AppError::Internal(error.to_string()))?;
            conn.execute("DELETE FROM sessions WHERE token = ?1", params![token])?;
        }
        let mut response_headers = set_cookie("")?;
        response_headers.insert(
            header::SET_COOKIE,
            HeaderValue::from_static("foundry_session=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0"),
        );
        Ok(response_headers)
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

        let (login_headers, _) = app
            .login(PasswordRequest {
                password: "foundry2026".to_string(),
                confirm: String::new(),
            })
            .unwrap();
        let cookie = login_headers
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();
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
        assert!(logout_headers.contains_key(header::SET_COOKIE));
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
    fn app_error_converts_to_response() {
        let bad = AppError::BadRequest("bad").into_response();
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
        let internal = AppError::Internal("oops".to_string()).into_response();
        assert_eq!(internal.status(), StatusCode::INTERNAL_SERVER_ERROR);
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

    #[test]
    fn open_upgrades_legacy_database_schema() {
        let dir = std::env::temp_dir().join(format!("foundry-migrate-{}", std::process::id()));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).unwrap();
        }
        std::fs::create_dir_all(&dir).unwrap();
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
        assert_eq!(version, 4);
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
        for column in ["fd_sensitive", "fd_task_grants"] {
            let found: Option<u8> = conn
                .query_row(
                    "SELECT 1 FROM pragma_table_info('resources') WHERE name = ?1",
                    params![column],
                    |row| row.get(0),
                )
                .optional()
                .unwrap();
            assert!(found.is_some(), "missing column {column}");
        }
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
        let dir = std::env::temp_dir().join(format!("foundry-session-{}", std::process::id()));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).unwrap();
        }
        std::fs::create_dir_all(&dir).unwrap();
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
        let cookie = login_headers
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();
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
        let dir = std::env::temp_dir().join(format!("foundry-auth-{}", std::process::id()));
        let path = dir.join("nested/foundry.db");
        let _state = AppState::open(&path).unwrap();
        assert!(path.is_file());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
