mod auth;
mod environments;
mod projects;
mod runtime;

use auth::{AppError, AppState, PasswordRequest};
use axum::extract::State;
use axum::http::HeaderMap;
use axum::middleware::from_fn_with_state;
use axum::routing::{get, post};
use axum::{Json, Router};
use include_dir::{include_dir, Dir};
use runtime::RuntimeState;
use std::net::SocketAddr;
use std::sync::Arc;
use tower_http::services::ServeDir;

const WEB_DIST: Dir = include_dir!("$FD_WEB_DIST");

async fn health() -> &'static str {
    "ok"
}

async fn index_html() -> &'static str {
    WEB_DIST
        .get_file("index.html")
        .and_then(|file| file.contents_utf8())
        .unwrap_or("<!doctype html><title>Foundry</title>")
}

async fn auth_state(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<auth::AuthStateResponse>, AppError> {
    Ok(Json(state.state(&headers)?))
}

async fn setup_password(
    State(state): State<Arc<AppState>>,
    Json(request): Json<PasswordRequest>,
) -> Result<Json<auth::OkResponse>, AppError> {
    state.setup(request)
}

async fn login(
    State(state): State<Arc<AppState>>,
    Json(request): Json<PasswordRequest>,
) -> Result<(HeaderMap, Json<auth::OkResponse>), AppError> {
    state.login(request)
}

async fn renew_token(
    State(state): State<Arc<AppState>>,
    Json(request): Json<PasswordRequest>,
) -> Result<(HeaderMap, Json<auth::OkResponse>), AppError> {
    state.renew(request)
}

async fn logout(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<HeaderMap, AppError> {
    state.logout(&headers)
}

fn build_app(
    state: Arc<AppState>,
    runtime: RuntimeState,
    environments: environments::EnvironmentState,
    projects: projects::ProjectState,
) -> Router {
    let assets = ServeDir::new(env!("FD_WEB_DIST"));
    let auth_router = Router::new()
        .route("/api/auth/state", get(auth_state))
        .route("/api/auth/setup", post(setup_password))
        .route("/api/auth/login", post(login))
        .route("/api/auth/renew", post(renew_token))
        .route("/api/auth/logout", post(logout))
        .with_state(state.clone());
    // Node-facing ingest routes authenticate with the admission token and the
    // node fingerprint inside the handlers; they must not require a web cookie.
    let node_router = Router::new()
        .route("/api/nodes/join", post(runtime::join))
        .route("/api/nodes/heartbeat", post(runtime::heartbeat))
        .route("/api/nodes/agents", post(runtime::report_agents))
        .route("/api/nodes/sessions", post(runtime::report_sessions))
        .with_state(runtime.clone());
    let runtime_router = Router::new()
        .route("/api/nodes", get(runtime::nodes))
        .route(
            "/api/nodes/tokens",
            get(runtime::list_tokens).post(runtime::create_token),
        )
        .route("/api/nodes/tokens/revoke", post(runtime::revoke_token))
        .route(
            "/api/registry",
            get(runtime::registry).post(runtime::set_registry),
        )
        .route("/api/registry/scan", post(runtime::request_scan))
        .route("/api/registry/bin", post(runtime::add_manual_bin))
        .route("/api/registry/bins", get(runtime::manual_bins))
        .route(
            "/api/sessions",
            get(runtime::sessions).post(runtime::create_session),
        )
        .route("/api/sessions/resume", post(runtime::resume_session))
        .route("/api/notifications", get(runtime::notifications))
        .route("/api/notifications/read-all", post(runtime::read_all))
        .route("/api/audit", get(runtime::audit))
        .layer(from_fn_with_state(state.clone(), AppState::require_login))
        .with_state(runtime.clone());
    let decision_router = Router::new()
        .route(
            "/api/projects/:name/tasks/:id/decision",
            post(runtime::decide_task),
        )
        .layer(from_fn_with_state(state.clone(), AppState::require_login))
        .with_state(runtime::DecisionState {
            runtime,
            projects: projects.clone(),
        });
    let environment_router = Router::new()
        .route(
            "/api/environments",
            get(environments::list).post(environments::create),
        )
        .route(
            "/api/environments/:name",
            axum::routing::put(environments::rename),
        )
        .route("/api/environments/:name/copy", post(environments::copy))
        .route(
            "/api/environments/:name/resources",
            post(environments::add_resource),
        )
        .route(
            "/api/environments/:name/resources/:id",
            axum::routing::put(environments::update_resource),
        )
        .route(
            "/api/environments/:name/resources/:id/grant",
            post(environments::grant_resource),
        )
        .route(
            "/api/environments/:name/resources/:id/access",
            get(environments::resource_access),
        )
        .route(
            "/api/environments/:name/agent-config",
            axum::routing::put(environments::update_config),
        )
        .route(
            "/api/environments/:name/copy-config",
            post(environments::copy_config),
        )
        .route("/api/environments/:name/sync", post(environments::sync))
        .layer(from_fn_with_state(state.clone(), AppState::require_login))
        .with_state(environments);
    let project_router = Router::new()
        .route(
            "/api/projects",
            get(projects::overview).post(projects::create_handler),
        )
        .route(
            "/api/projects/:name",
            axum::routing::put(projects::rename_handler),
        )
        .route(
            "/api/projects/:name/archive",
            axum::routing::put(projects::archive_handler),
        )
        .layer(from_fn_with_state(state.clone(), AppState::require_login))
        .with_state(projects);
    Router::new()
        .merge(auth_router)
        .merge(node_router)
        .merge(runtime_router)
        .merge(decision_router)
        .merge(environment_router)
        .merge(project_router)
        .route("/health", get(health))
        .route("/", get(index_html))
        .fallback_service(assets)
}

fn parse_bind(value: &str) -> Result<SocketAddr, AppError> {
    value
        .parse::<SocketAddr>()
        .map_err(|error| AppError::Internal(error.to_string()))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bind_value = std::env::var("FDHUB_BIND").unwrap_or_else(|_| "0.0.0.0:8080".to_string());
    let bind = parse_bind(&bind_value)?;
    let state = Arc::new(AppState::open(&AppState::default_path())?);
    let listener = tokio::net::TcpListener::bind(bind).await?;
    let environments = environments::EnvironmentState::open(&AppState::default_path())?;
    let projects = projects::ProjectState::open(&AppState::default_path())?;
    axum::serve(
        listener,
        build_app(state, RuntimeState::new(), environments, projects),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use rusqlite::Connection;
    use tower::ServiceExt;

    fn test_state() -> Arc<AppState> {
        Arc::new(AppState::from_connection(Connection::open_in_memory().unwrap()).unwrap())
    }

    #[tokio::test]
    async fn health_route_returns_ok() {
        let response = build_app(
            test_state(),
            RuntimeState::new(),
            environments::EnvironmentState::from_connection(Connection::open_in_memory().unwrap())
                .unwrap(),
            projects::ProjectState::from_connection(Connection::open_in_memory().unwrap()).unwrap(),
        )
        .oneshot(
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), 200);
    }

    #[tokio::test]
    async fn index_route_returns_embedded_html() {
        let response = build_app(
            test_state(),
            RuntimeState::new(),
            environments::EnvironmentState::from_connection(Connection::open_in_memory().unwrap())
                .unwrap(),
            projects::ProjectState::from_connection(Connection::open_in_memory().unwrap()).unwrap(),
        )
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
        assert_eq!(response.status(), 200);
    }

    #[tokio::test]
    async fn auth_state_route_returns_needs_setup() {
        let response = build_app(
            test_state(),
            RuntimeState::new(),
            environments::EnvironmentState::from_connection(Connection::open_in_memory().unwrap())
                .unwrap(),
            projects::ProjectState::from_connection(Connection::open_in_memory().unwrap()).unwrap(),
        )
        .oneshot(
            Request::builder()
                .uri("/api/auth/state")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), 200);
    }

    #[tokio::test]
    async fn runtime_api_requires_web_login() {
        let state = test_state();
        let response = build_app(
            state.clone(),
            RuntimeState::new(),
            environments::EnvironmentState::from_connection(Connection::open_in_memory().unwrap())
                .unwrap(),
            projects::ProjectState::from_connection(Connection::open_in_memory().unwrap()).unwrap(),
        )
        .oneshot(
            Request::builder()
                .uri("/api/nodes")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), 401);
    }

    #[tokio::test]
    async fn node_ingest_route_does_not_require_web_login() {
        let key = identity::KeyPair::from_bytes([5u8; 32]);
        let body = r#"{"token":"bad","node_name":"n"}"#;
        let response = build_app(
            test_state(),
            RuntimeState::new(),
            environments::EnvironmentState::from_connection(Connection::open_in_memory().unwrap())
                .unwrap(),
            projects::ProjectState::from_connection(Connection::open_in_memory().unwrap()).unwrap(),
        )
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/nodes/join")
                .header("content-type", "application/json")
                .header("x-foundry-node-key", key.public_hex())
                .header("x-foundry-node-signature", key.sign(body.as_bytes()))
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
        // A signed request reaches the handler (bad token = 400) instead of
        // being stopped by the web cookie middleware (401).
        assert_eq!(response.status(), 400);
    }

    #[tokio::test]
    async fn runtime_api_allows_authenticated_web_request() {
        let state = test_state();
        assert!(state
            .setup(auth::PasswordRequest {
                password: "foundry2026".to_string(),
                confirm: "foundry2026".to_string(),
            })
            .is_ok());
        let login = state
            .login(auth::PasswordRequest {
                password: "foundry2026".to_string(),
                confirm: "foundry2026".to_string(),
            })
            .unwrap();
        let cookie = login
            .0
            .get("set-cookie")
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();
        let response = build_app(
            state,
            RuntimeState::new(),
            environments::EnvironmentState::from_connection(Connection::open_in_memory().unwrap())
                .unwrap(),
            projects::ProjectState::from_connection(Connection::open_in_memory().unwrap()).unwrap(),
        )
        .oneshot(
            Request::builder()
                .uri("/api/nodes")
                .header("cookie", cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), 200);
    }

    #[tokio::test]
    async fn setup_route_accepts_valid_password() {
        let body = r#"{"password":"foundry2026","confirm":"foundry2026"}"#;
        let response = build_app(
            test_state(),
            RuntimeState::new(),
            environments::EnvironmentState::from_connection(Connection::open_in_memory().unwrap())
                .unwrap(),
            projects::ProjectState::from_connection(Connection::open_in_memory().unwrap()).unwrap(),
        )
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/setup")
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), 200);
    }

    #[tokio::test]
    async fn login_route_rejects_missing_password() {
        let body = r#"{"password":"foundry2026","confirm":""}"#;
        let response = build_app(
            test_state(),
            RuntimeState::new(),
            environments::EnvironmentState::from_connection(Connection::open_in_memory().unwrap())
                .unwrap(),
            projects::ProjectState::from_connection(Connection::open_in_memory().unwrap()).unwrap(),
        )
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login")
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), 400);
    }

    #[tokio::test]
    async fn renew_route_rejects_missing_password() {
        let body = r#"{"password":"foundry2026","confirm":""}"#;
        let response = build_app(
            test_state(),
            RuntimeState::new(),
            environments::EnvironmentState::from_connection(Connection::open_in_memory().unwrap())
                .unwrap(),
            projects::ProjectState::from_connection(Connection::open_in_memory().unwrap()).unwrap(),
        )
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/renew")
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), 400);
    }

    #[tokio::test]
    async fn logout_route_returns_cookie_header() {
        let response = build_app(
            test_state(),
            RuntimeState::new(),
            environments::EnvironmentState::from_connection(Connection::open_in_memory().unwrap())
                .unwrap(),
            projects::ProjectState::from_connection(Connection::open_in_memory().unwrap()).unwrap(),
        )
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/logout")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), 200);
        assert!(response.headers().contains_key("set-cookie"));
    }

    #[test]
    fn parse_bind_accepts_socket_address() {
        assert!(parse_bind("0.0.0.0:8080").is_ok());
    }

    #[test]
    fn parse_bind_rejects_bad_address() {
        assert!(parse_bind("not-an-address").is_err());
    }
}
