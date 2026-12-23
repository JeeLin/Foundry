use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use std::path::PathBuf;
use std::sync::Arc;

const COOKIE_NAME: &str = "foundry_session";
const SESSION_TTL_SECS: i64 = 7 * 24 * 60 * 60;
const PASSWORD_SCHEME: &str = "pbkdf2-sha256";
const MAX_PASSWORD_ITERATIONS: u32 = 10_000_000;
#[cfg(not(test))]
const PASSWORD_ITERATIONS: u32 = 600_000;
#[cfg(test)]
const PASSWORD_ITERATIONS: u32 = 1_000;

#[derive(Clone)]
pub struct AppState {
    pool: SqlitePool,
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

impl From<sqlx::Error> for AppError {
    fn from(value: sqlx::Error) -> Self {
        AppError::Internal(value.to_string())
    }
}

impl From<sqlx::migrate::MigrateError> for AppError {
    fn from(value: sqlx::migrate::MigrateError) -> Self {
        AppError::Internal(value.to_string())
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = match &self {
            AppError::BadRequest(_) => StatusCode::BAD_REQUEST,
            AppError::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            AppError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        let error = ErrorResponse {
            error: self.to_string(),
        };
        (status, Json(error)).into_response()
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

fn pbkdf2_sha256(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    pbkdf2::pbkdf2_hmac_array::<Sha256, 32>(password, salt, iterations)
}

fn hash_password(password: &str) -> String {
    let mut salt = [0u8; 16];
    OsRng.fill_bytes(&mut salt);
    let hash = pbkdf2_sha256(password.as_bytes(), &salt, PASSWORD_ITERATIONS);
    format!(
        "{}${}${}${}",
        PASSWORD_SCHEME,
        PASSWORD_ITERATIONS,
        hex::encode(salt),
        hex::encode(hash)
    )
}

async fn run_blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, AppError> {
    match tokio::task::spawn_blocking(work).await {
        Ok(value) => Ok(value),
        Err(error) => Err(AppError::Internal(format!("blocking task failed: {error}"))),
    }
}

/// Key stretching deliberately burns CPU for hundreds of milliseconds; it must
/// not run on the async runtime or every other request stalls behind it.
async fn hash_password_async(password: String) -> Result<String, AppError> {
    run_blocking(move || hash_password(&password)).await
}

async fn verify_password_async(
    stored: String,
    password: String,
) -> Result<PasswordCheck, AppError> {
    run_blocking(move || verify_password(&stored, &password)).await?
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

fn invalid_hash() -> AppError {
    AppError::Internal("stored password hash is invalid".to_string())
}

fn verify_password(stored: &str, password: &str) -> Result<PasswordCheck, AppError> {
    let prefix = format!("{PASSWORD_SCHEME}$");
    if let Some(rest) = stored.strip_prefix(&prefix) {
        let mut parts = rest.split('$');
        let iterations = parts
            .next()
            .and_then(|value| value.parse::<u32>().ok())
            .filter(|value| (1..=MAX_PASSWORD_ITERATIONS).contains(value))
            .ok_or_else(invalid_hash)?;
        let salt = parts.next().ok_or_else(invalid_hash)?;
        let expected = parts.next().ok_or_else(invalid_hash)?;
        if parts.next().is_some() {
            return Err(invalid_hash());
        }
        let salt = hex::decode(salt)
            .map_err(|error| AppError::Internal(format!("stored salt is invalid: {error}")))?;
        let expected = hex::decode(expected)
            .map_err(|error| AppError::Internal(format!("stored hash is invalid: {error}")))?;
        let actual = pbkdf2_sha256(password.as_bytes(), &salt, iterations);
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

pub(crate) fn unix_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub(crate) fn random_token() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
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

impl AppState {
    pub fn from_pool(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub fn default_data_dir() -> PathBuf {
        std::env::var_os("FDHUB_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("data"))
    }

    pub fn default_path() -> PathBuf {
        Self::default_data_dir().join("foundry.db")
    }

    async fn password_hash(&self) -> Result<Option<String>, AppError> {
        Ok(
            sqlx::query_scalar("SELECT value FROM settings WHERE key = 'password_hash'")
                .fetch_optional(&self.pool)
                .await?,
        )
    }

    async fn session_valid(&self, token: Option<String>) -> Result<bool, AppError> {
        let Some(token) = token else {
            return Ok(false);
        };
        let found: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM sessions WHERE token = ?1 AND expires_at > ?2")
                .bind(token)
                .bind(unix_seconds())
                .fetch_optional(&self.pool)
                .await?;
        Ok(found.is_some())
    }

    pub async fn state(&self, headers: &HeaderMap) -> Result<AuthStateResponse, AppError> {
        let needs_setup = self.password_hash().await?.is_none();
        let token = cookie_value(headers, COOKIE_NAME);
        Ok(AuthStateResponse {
            needs_setup,
            authenticated: self.session_valid(token).await?,
        })
    }

    pub async fn setup(
        &self,
        request: PasswordRequest,
    ) -> Result<(HeaderMap, Json<OkResponse>), AppError> {
        if request.password.len() < 8 {
            return Err(AppError::BadRequest(
                "password must be at least 8 characters",
            ));
        }
        if request.password != request.confirm {
            return Err(AppError::BadRequest("passwords do not match"));
        }
        if self.password_hash().await?.is_some() {
            return Err(AppError::BadRequest("password is already set"));
        }
        let hash = hash_password_async(request.password.clone()).await?;
        sqlx::query("INSERT INTO settings (key, value) VALUES ('password_hash', ?1)")
            .bind(hash)
            .execute(&self.pool)
            .await?;
        Ok((self.issue_session().await?, Json(OkResponse { ok: true })))
    }

    async fn issue_session(&self) -> Result<HeaderMap, AppError> {
        let token = random_token();
        let now = unix_seconds();
        sqlx::query("DELETE FROM sessions WHERE expires_at <= ?1")
            .bind(now)
            .execute(&self.pool)
            .await?;
        sqlx::query("INSERT INTO sessions (token, created_at, expires_at) VALUES (?1, ?2, ?3)")
            .bind(&token)
            .bind(now)
            .bind(now + SESSION_TTL_SECS)
            .execute(&self.pool)
            .await?;
        session_cookie(&token, SESSION_TTL_SECS)
    }

    pub async fn login(
        &self,
        request: PasswordRequest,
    ) -> Result<(HeaderMap, Json<OkResponse>), AppError> {
        let stored = self
            .password_hash()
            .await?
            .ok_or(AppError::BadRequest("password is not set"))?;
        match verify_password_async(stored, request.password.clone()).await? {
            PasswordCheck::Valid => {}
            PasswordCheck::ValidLegacy => {
                let upgraded = hash_password_async(request.password.clone()).await?;
                sqlx::query("UPDATE settings SET value = ?1 WHERE key = 'password_hash'")
                    .bind(upgraded)
                    .execute(&self.pool)
                    .await?;
            }
            PasswordCheck::Invalid => {
                return Err(AppError::BadRequest("invalid password"));
            }
        }
        Ok((self.issue_session().await?, Json(OkResponse { ok: true })))
    }

    pub async fn renew(
        &self,
        request: PasswordRequest,
    ) -> Result<(HeaderMap, Json<OkResponse>), AppError> {
        self.login(request).await
    }

    pub async fn require_login(
        State(state): State<Arc<AppState>>,
        request: Request,
        next: Next,
    ) -> Result<axum::response::Response, AppError> {
        let token = cookie_value(request.headers(), COOKIE_NAME);
        if !state.session_valid(token).await? {
            return Err(AppError::Unauthorized("login required"));
        }
        Ok(next.run(request).await)
    }

    pub async fn logout(&self, headers: &HeaderMap) -> Result<HeaderMap, AppError> {
        if let Some(token) = cookie_value(headers, COOKIE_NAME) {
            sqlx::query("DELETE FROM sessions WHERE token = ?1")
                .bind(token)
                .execute(&self.pool)
                .await?;
        }
        session_cookie("", 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use std::sync::Mutex;

    async fn state() -> AppState {
        AppState::from_pool(db::open_in_memory().await.unwrap())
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

    #[tokio::test]
    async fn setup_login_renew_and_logout_flow() {
        let app = state().await;
        let empty = HeaderMap::new();
        assert!(app.state(&empty).await.unwrap().needs_setup);
        assert!(!app.state(&empty).await.unwrap().authenticated);

        let request = PasswordRequest {
            password: "foundry2026".to_string(),
            confirm: "foundry2026".to_string(),
        };
        let (setup_headers, _) = app.setup(request).await.unwrap();
        let setup_cookie = cookie_of(&setup_headers);
        assert!(
            app.state(&headers(&setup_cookie))
                .await
                .unwrap()
                .authenticated
        );
        assert!(!app.state(&empty).await.unwrap().needs_setup);

        let bad = PasswordRequest {
            password: "short".to_string(),
            confirm: "short".to_string(),
        };
        assert!(app.setup(bad).await.is_err());

        let mismatch = PasswordRequest {
            password: "foundry2026".to_string(),
            confirm: "different1".to_string(),
        };
        assert!(app.setup(mismatch).await.is_err());

        let already = PasswordRequest {
            password: "another-pass".to_string(),
            confirm: "another-pass".to_string(),
        };
        assert!(app.setup(already).await.is_err());

        let (login_headers, _) = app
            .login(PasswordRequest {
                password: "foundry2026".to_string(),
                confirm: String::new(),
            })
            .await
            .unwrap();
        assert!(login_headers
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("Max-Age="));
        let cookie = cookie_of(&login_headers);
        assert!(app.state(&headers(&cookie)).await.unwrap().authenticated);

        let invalid = app
            .login(PasswordRequest {
                password: "wrong-password".to_string(),
                confirm: String::new(),
            })
            .await;
        assert!(invalid.is_err());

        let (renew_headers, _) = app
            .renew(PasswordRequest {
                password: "foundry2026".to_string(),
                confirm: String::new(),
            })
            .await
            .unwrap();
        assert!(renew_headers.contains_key(header::SET_COOKIE));

        let logout_headers = app.logout(&headers(&cookie)).await.unwrap();
        assert!(logout_headers
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("Max-Age=0"));
        assert!(!app.state(&headers(&cookie)).await.unwrap().authenticated);
    }

    #[tokio::test]
    async fn login_without_setup_returns_error() {
        let app = state().await;
        let result = app
            .login(PasswordRequest {
                password: "anything1".to_string(),
                confirm: String::new(),
            })
            .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn logout_without_cookie_clears_cookie() {
        let app = state().await;
        let headers = app.logout(&HeaderMap::new()).await.unwrap();
        assert!(headers.contains_key(header::SET_COOKIE));
    }

    #[tokio::test]
    async fn expired_sessions_are_rejected() {
        let app = state().await;
        assert!(app
            .setup(PasswordRequest {
                password: "foundry2026".to_string(),
                confirm: "foundry2026".to_string(),
            })
            .await
            .is_ok());
        sqlx::query("INSERT INTO sessions (token, created_at, expires_at) VALUES ('stale', 1, 2)")
            .execute(&app.pool)
            .await
            .unwrap();
        assert!(
            !app.state(&headers("foundry_session=stale"))
                .await
                .unwrap()
                .authenticated
        );
    }

    #[tokio::test]
    async fn legacy_password_hash_is_upgraded_on_login() {
        let app = state().await;
        sqlx::query("INSERT INTO settings (key, value) VALUES ('password_hash', ?1)")
            .bind(legacy_hash("foundry2026"))
            .execute(&app.pool)
            .await
            .unwrap();
        assert!(app
            .login(PasswordRequest {
                password: "foundry2026".to_string(),
                confirm: String::new(),
            })
            .await
            .is_ok());
        let stored = app.password_hash().await.unwrap().unwrap();
        assert!(stored.starts_with(&format!("{PASSWORD_SCHEME}$")));
    }

    #[tokio::test]
    async fn malformed_stored_hash_is_an_error() {
        let app = state().await;
        for stored in [
            "pbkdf2-sha256$not-a-number$aa$bb",
            "pbkdf2-sha256$1000",
            "pbkdf2-sha256$1000$aa",
            "pbkdf2-sha256$1000$aa$bb",
            "pbkdf2-sha256$1000$aa$bb$cc",
            "pbkdf2-sha256$1000$zz$bb",
            "pbkdf2-sha256$1000$aa$zz",
            "pbkdf2-sha256$0$aa$bb",
        ] {
            sqlx::query("DELETE FROM settings WHERE key = 'password_hash'")
                .execute(&app.pool)
                .await
                .unwrap();
            sqlx::query("INSERT INTO settings (key, value) VALUES ('password_hash', ?1)")
                .bind(stored)
                .execute(&app.pool)
                .await
                .unwrap();
            assert!(
                app.login(PasswordRequest {
                    password: "foundry2026".to_string(),
                    confirm: String::new(),
                })
                .await
                .is_err(),
                "stored hash {stored} should be rejected"
            );
        }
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

    #[tokio::test]
    async fn legacy_hash_rejects_wrong_password() {
        let app = state().await;
        sqlx::query("INSERT INTO settings (key, value) VALUES ('password_hash', ?1)")
            .bind(legacy_hash("foundry2026"))
            .execute(&app.pool)
            .await
            .unwrap();
        let result = app
            .login(PasswordRequest {
                password: "not-the-password".to_string(),
                confirm: String::new(),
            })
            .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn blocking_task_failure_is_reported_as_internal_error() {
        let error = run_blocking(|| panic!("boom")).await.unwrap_err();
        assert!(matches!(error, AppError::Internal(_)));
    }

    #[tokio::test]
    async fn non_utf8_cookie_is_ignored() {
        let app = state().await;
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_bytes(b"foundry_session=\xff").unwrap(),
        );
        assert!(!app.state(&headers).await.unwrap().authenticated);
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
        let cleared = std::fs::remove_dir_all(&dir).is_ok();
        assert!(cleared || !dir.exists(), "cannot clear {dir:?}");
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn open_upgrades_legacy_database_schema() {
        let dir = temp_dir("migrate");
        let path = dir.join("foundry.db");
        let options = SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true);
        let legacy = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();
        sqlx::raw_sql(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE sessions (token TEXT PRIMARY KEY, created_at TEXT NOT NULL);
             CREATE TABLE resources (environment TEXT NOT NULL, id INTEGER NOT NULL, name TEXT NOT NULL, address TEXT NOT NULL, mcp INTEGER NOT NULL DEFAULT 0, mode TEXT NOT NULL DEFAULT '只读', fd_sensitive INTEGER NOT NULL DEFAULT 0, fd_task_grants INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (environment, id));
             INSERT INTO resources (environment, id, name, address, fd_task_grants) VALUES ('主环境', 1, 'db', 'mysql://db', '#42,#43');
             INSERT INTO sessions (token, created_at) VALUES ('legacy-token', '1000');
             INSERT INTO settings (key, value) VALUES ('password_hash', 'legacy');
             PRAGMA user_version = 5;",
        )
        .execute(&legacy)
        .await
        .unwrap();
        legacy.close().await;

        let state = AppState::from_pool(db::open(&path).await.unwrap());
        for table in [
            "settings",
            "sessions",
            "environments",
            "resources",
            "config_items",
            "projects",
            "project_tasks",
        ] {
            let found: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            )
            .bind(table)
            .fetch_one(&state.pool)
            .await
            .unwrap();
            assert_eq!(found, 1, "missing table {table}");
        }
        let applied: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE success = 1")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(applied, 6);
        for column in [
            "fd_step",
            "fd_review",
            "fd_bugs",
            "fd_report",
            "fd_git_ref",
            "fd_events",
        ] {
            let found: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM pragma_table_info('project_tasks') WHERE name = ?1",
            )
            .bind(column)
            .fetch_one(&state.pool)
            .await
            .unwrap();
            assert_eq!(found, 1, "missing column {column}");
        }
        for column in ["fd_kind", "fd_username", "fd_credential_ref"] {
            let found: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM pragma_table_info('resources') WHERE name = ?1",
            )
            .bind(column)
            .fetch_one(&state.pool)
            .await
            .unwrap();
            assert_eq!(found, 1, "missing column {column}");
        }
        let grants_type: String = sqlx::query_scalar(
            "SELECT type FROM pragma_table_info('resources') WHERE name = 'fd_task_grants'",
        )
        .fetch_one(&state.pool)
        .await
        .unwrap();
        assert_eq!(grants_type, "TEXT");
        let grants: String =
            sqlx::query_scalar("SELECT fd_task_grants FROM resources WHERE id = 1")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(grants, "#42,#43");
        let expires: i64 =
            sqlx::query_scalar("SELECT expires_at FROM sessions WHERE token = 'legacy-token'")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(expires, 1000 + SESSION_TTL_SECS);
        let hash: String =
            sqlx::query_scalar("SELECT value FROM settings WHERE key = 'password_hash'")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(hash, "legacy");
        state.pool.close().await;
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn login_sessions_survive_reopen() {
        let dir = temp_dir("session");
        let path = dir.join("foundry.db");
        let state = AppState::from_pool(db::open(&path).await.unwrap());
        let _setup = state
            .setup(PasswordRequest {
                password: "foundry2026".to_string(),
                confirm: "foundry2026".to_string(),
            })
            .await
            .unwrap();
        let (login_headers, _) = state
            .login(PasswordRequest {
                password: "foundry2026".to_string(),
                confirm: String::new(),
            })
            .await
            .unwrap();
        let cookie = cookie_of(&login_headers);
        assert!(state.state(&headers(&cookie)).await.unwrap().authenticated);
        state.pool.close().await;

        let reopened = AppState::from_pool(db::open(&path).await.unwrap());
        assert!(
            reopened
                .state(&headers(&cookie))
                .await
                .unwrap()
                .authenticated
        );
        reopened.logout(&headers(&cookie)).await.unwrap();
        assert!(
            !reopened
                .state(&headers(&cookie))
                .await
                .unwrap()
                .authenticated
        );
        reopened.pool.close().await;
        std::fs::remove_dir_all(dir).unwrap();
    }
}
