//! Shared HTTP-facing types. They live outside `auth` so the persistence and
//! runtime layers can use them without depending on the authentication module.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;

#[derive(Debug)]
pub enum AppError {
    InvalidRequest(String),
    Unauthorized(&'static str),
    Internal(String),
}

impl std::fmt::Display for AppError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AppError::InvalidRequest(message) => formatter.write_str(message),
            AppError::Unauthorized(message) => formatter.write_str(message),
            AppError::Internal(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for AppError {}

/// Wraps any non-HTTP failure into the shared internal error type so every
/// module reports deserialization and encoding failures the same way.
pub(crate) fn internal_error(error: impl std::fmt::Display) -> AppError {
    AppError::Internal(error.to_string())
}

/// Shorthand for a bad-request error shared by every Hub module.
pub(crate) fn bad(message: impl Into<String>) -> AppError {
    AppError::InvalidRequest(message.into())
}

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
            AppError::InvalidRequest(_) => StatusCode::BAD_REQUEST,
            AppError::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            AppError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        let error = ErrorResponse {
            error: self.to_string(),
        };
        (status, Json(error)).into_response()
    }
}

#[derive(Debug, Serialize)]
pub struct OkResponse {
    pub ok: bool,
}

#[derive(Serialize)]
struct ErrorResponse {
    error: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::header;

    #[tokio::test]
    async fn app_error_converts_to_response() {
        let bad = AppError::InvalidRequest("bad".to_string()).into_response();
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
        let invalid = AppError::InvalidRequest("标签不存在".to_string()).into_response();
        assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            axum::body::to_bytes(invalid.into_body(), 1024)
                .await
                .unwrap(),
            r#"{"error":"标签不存在"}"#
        );
        assert_eq!(
            AppError::InvalidRequest("标签不存在".to_string()).to_string(),
            "标签不存在"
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

    #[test]
    fn ok_response_serializes_as_a_flag() {
        assert_eq!(
            serde_json::to_string(&OkResponse { ok: true }).unwrap(),
            r#"{"ok":true}"#
        );
    }
}
