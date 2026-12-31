mod api;
mod attachments;
mod auth;
mod commands;
mod crypto;
mod db;
mod environments;
mod events;
mod git_oauth;
mod git_platforms;
mod history;
mod node_install;
mod objects;
mod permissions;
mod preview;
mod projects;
mod registry;
mod runtime;
mod status;
mod workbench;

use api::{AppError, OkResponse};
use auth::{AppState, PasswordRequest};
#[cfg(feature = "embed-web")]
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::middleware::{from_fn, from_fn_with_state, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
#[cfg(feature = "embed-web")]
use include_dir::{include_dir, Dir};
use protocol::{
    NODE_AGENTS_PATH, NODE_COMMANDS_PATH, NODE_EVENTS_PATH, NODE_HEARTBEAT_PATH, NODE_JOIN_PATH,
    NODE_PERMISSION_PATH, NODE_PLAN_PATH, NODE_REGISTRY_BINS_PATH, NODE_REGISTRY_PATH,
    NODE_SESSIONS_PATH, NODE_TUNNEL_PATH,
};
use runtime::RuntimeState;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

#[cfg(feature = "embed-web")]
const WEB_DIST: Dir = include_dir!("$FD_WEB_DIST");

async fn log_request(request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let started = Instant::now();
    let response = next.run(request).await;
    let status = response.status().as_u16();
    let elapsed_ms = started.elapsed().as_millis() as u64;
    tracing::info!(target: "foundry_hub::http", %method, %path, status, elapsed_ms, "request");
    response
}

async fn health() -> &'static str {
    "ok"
}

/// Serves the frontend from the assets embedded at compile time when the
/// `embed-web` feature is on. Reading the same directory from disk at runtime
/// would break as soon as the binary runs on a machine without the build tree.
async fn static_asset(method: Method, uri: Uri) -> Response {
    if method != Method::GET && method != Method::HEAD {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    serve_asset(uri)
}

#[cfg(feature = "embed-web")]
fn serve_asset(uri: Uri) -> Response {
    use axum::http::header;
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    match WEB_DIST.get_file(path) {
        Some(file) => {
            let mime = content_type(path);
            (
                StatusCode::OK,
                [(header::CONTENT_TYPE, mime)],
                Body::from(file.contents().to_vec()),
            )
                .into_response()
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// No frontend was embedded in this build: say so instead of a bare 404.
#[cfg(not(feature = "embed-web"))]
fn serve_asset(uri: Uri) -> Response {
    (
        StatusCode::NOT_FOUND,
        format!(
            "{} is not available: this Hub build does not embed the web frontend \
             (enable the embed-web feature)",
            uri.path()
        ),
    )
        .into_response()
}

/// Content types for the asset kinds the web build actually emits. Anything
/// else falls back to a generic binary type instead of guessing.
#[cfg(feature = "embed-web")]
fn content_type(path: &str) -> &'static str {
    const TYPES: &[(&str, &str)] = &[
        ("html", "text/html; charset=utf-8"),
        ("js", "text/javascript; charset=utf-8"),
        ("css", "text/css; charset=utf-8"),
        ("svg", "image/svg+xml"),
    ];
    let extension = path.rsplit('.').next().unwrap_or_default();
    TYPES
        .iter()
        .find(|(candidate, _)| *candidate == extension)
        .map(|(_, mime)| *mime)
        .unwrap_or("application/octet-stream")
}

async fn auth_state(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<auth::AuthStateResponse>, AppError> {
    Ok(Json(state.state(&headers).await?))
}

async fn setup_password(
    State(state): State<Arc<AppState>>,
    Json(request): Json<PasswordRequest>,
) -> Result<(HeaderMap, Json<OkResponse>), AppError> {
    state.setup(request).await
}

async fn login(
    State(state): State<Arc<AppState>>,
    Json(request): Json<PasswordRequest>,
) -> Result<(HeaderMap, Json<OkResponse>), AppError> {
    state.login(request).await
}

async fn logout(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<HeaderMap, AppError> {
    state.logout(&headers).await
}

fn build_app(
    state: Arc<AppState>,
    runtime: RuntimeState,
    environments: environments::EnvironmentState,
    objects: objects::ObjectStore,
) -> Router {
    let auth_router = Router::new()
        .route("/api/auth/state", get(auth_state))
        .route("/api/auth/setup", post(setup_password))
        .route("/api/auth/login", post(login))
        // Renewal re-authenticates with the password and issues a fresh
        // session, which is exactly what login does.
        .route("/api/auth/renew", post(login))
        .route("/api/auth/logout", post(logout))
        .with_state(state.clone());
    // Node-facing ingest routes authenticate with the admission token and the
    // node fingerprint inside the handlers; they must not require a web cookie.
    let node_router = Router::new()
        .route(NODE_JOIN_PATH, post(runtime::join))
        .route(NODE_HEARTBEAT_PATH, post(runtime::heartbeat))
        .route(NODE_AGENTS_PATH, post(runtime::report_agents))
        .route(NODE_SESSIONS_PATH, post(runtime::report_sessions))
        .route(NODE_COMMANDS_PATH, post(runtime::report_commands))
        .route(NODE_EVENTS_PATH, post(runtime::report_events))
        .route(NODE_PLAN_PATH, post(runtime::report_plan))
        .route(NODE_PERMISSION_PATH, post(runtime::report_permission))
        .route(NODE_TUNNEL_PATH, get(runtime::tunnel))
        .route(NODE_REGISTRY_PATH, get(runtime::node_registry))
        .route(NODE_REGISTRY_BINS_PATH, get(runtime::node_manual_bins))
        .with_state(runtime.clone());
    let runtime = runtime.with_cipher(objects.cipher());
    let runtime_router = Router::new()
        .route("/api/nodes", get(runtime::nodes))
        .route("/api/nodes/:id/logs", get(runtime::node_logs))
        .route("/api/nodes/:id/activity", get(runtime::node_activity))
        .route(
            "/api/nodes/tokens",
            get(runtime::list_tokens).post(runtime::create_token),
        )
        .route("/api/nodes/tokens/revoke", post(runtime::revoke_token))
        .route("/api/registry", get(runtime::registry))
        .route("/api/registry/refresh", post(runtime::refresh_registry))
        .route("/api/registry/scan", post(runtime::request_scan))
        .route("/api/registry/bin", post(runtime::add_manual_bin))
        .route(
            "/api/sessions",
            get(runtime::sessions).post(runtime::create_session),
        )
        .route(
            "/api/attachments",
            post(runtime::upload_attachment).layer(DefaultBodyLimit::max(8 * 1024 * 1024)),
        )
        .route(
            "/api/sessions/:id/attachments",
            post(runtime::upload_session_attachment).layer(DefaultBodyLimit::max(8 * 1024 * 1024)),
        )
        .route(
            "/api/projects/:id/issues",
            get(runtime::list_project_issues),
        )
        .route("/api/sessions/resume", post(runtime::resume_session))
        .route(
            "/api/sessions/importable",
            get(runtime::importable_sessions),
        )
        .route("/api/sessions/import", post(runtime::import_session))
        .route("/api/session-options", get(runtime::session_options))
        .route("/api/sessions/:id/events", get(runtime::session_events))
        .route("/api/sessions/:id/steps", get(runtime::session_steps))
        .route(
            "/api/sessions/:id/permission",
            get(runtime::session_permission),
        )
        .route(
            "/api/sessions/:id/permission/decision",
            post(runtime::decide_permission),
        )
        .route("/api/sessions/:id/bypass", post(runtime::toggle_bypass))
        .route(
            "/api/sessions/:id/complete",
            post(runtime::complete_session),
        )
        .route("/api/sessions/:id/handoff", post(runtime::handoff_session))
        .route(
            "/api/sessions/:id/switch-model",
            post(runtime::switch_session_model),
        )
        .route(
            "/api/sessions/:id/switch-agent",
            post(runtime::switch_session_agent),
        )
        .route(
            "/api/sessions/:id/sync-branch",
            post(runtime::sync_session_branch),
        )
        .route("/api/sessions/:id/merge", post(runtime::merge_session))
        .route(
            "/api/sessions/:id/cleanup-worktree",
            post(runtime::cleanup_worktree),
        )
        .route("/api/sessions/:id/archive", post(runtime::archive_session))
        .route("/api/sessions/:id/restore", post(runtime::restore_session))
        .route(
            "/api/sessions/:id",
            axum::routing::delete(runtime::delete_session),
        )
        .route(
            "/api/sessions/:id/resources/:resource_id/grant",
            post(runtime::grant_session_resource),
        )
        .route("/api/notifications", get(runtime::notifications))
        .route("/api/notifications/read-all", post(runtime::read_all))
        .route("/api/audit", get(runtime::audit))
        .with_state(runtime.clone());
    let project_store = projects::ProjectStore::new(runtime.pool().clone());
    let project_router = Router::new()
        .route(
            "/api/projects",
            get(projects::list_projects).post(projects::create_project),
        )
        .route(
            "/api/projects/:id",
            get(projects::get_project).put(projects::update_project),
        )
        .route("/api/projects/:id/archive", post(projects::archive_project))
        .route("/api/projects/:id/restore", post(projects::restore_project))
        .with_state(project_store);
    let git_platform_store =
        git_platforms::GitPlatformStore::new(runtime.pool().clone(), objects.cipher());
    let git_oauth_state = git_oauth::GitOAuthState::new(
        git_platform_store.clone(),
        git_oauth::OAuthConfig::from_env(),
    );
    let git_oauth_router = Router::new()
        .route("/api/git-platforms/oauth/start", post(git_oauth::start))
        .with_state(git_oauth_state.clone());
    let git_oauth_callback_router = Router::new()
        .route(
            "/api/git-platforms/oauth/callback",
            get(git_oauth::callback),
        )
        .with_state(git_oauth_state);
    let git_platform_router = Router::new()
        .route(
            "/api/git-platforms",
            get(git_platforms::list_git_platforms_handler)
                .post(git_platforms::create_git_platform_handler),
        )
        .route(
            "/api/git-platforms/:id",
            axum::routing::put(git_platforms::update_git_platform_handler)
                .delete(git_platforms::delete_git_platform_handler),
        )
        .with_state(git_platform_store);
    let object_router = Router::new()
        .route(
            "/api/providers",
            get(objects::list_providers).post(objects::create_provider),
        )
        .route(
            "/api/providers/:name",
            axum::routing::put(objects::update_provider).delete(objects::delete_provider),
        )
        .route(
            "/api/skills",
            get(objects::list_skills).post(objects::create_skill),
        )
        .route(
            "/api/skills/:name",
            axum::routing::put(objects::update_skill).delete(objects::delete_skill),
        )
        .route(
            "/api/preferences",
            get(objects::list_preferences).post(objects::create_preference),
        )
        .route(
            "/api/preferences/:id",
            axum::routing::put(objects::update_preference).delete(objects::delete_preference),
        )
        .route(
            "/api/approval-rules",
            get(objects::list_approval_rules).post(objects::create_approval_rule),
        )
        .route(
            "/api/approval-rules/:id",
            axum::routing::delete(objects::delete_approval_rule),
        )
        .route(
            "/api/settings",
            get(objects::get_settings).put(objects::update_settings),
        )
        .with_state(objects);
    let workbench_state = workbench::WorkbenchState::new(runtime.clone(), environments.clone());
    let workbench_router = Router::new()
        .route("/api/workbench/open", post(workbench::open))
        .route("/api/workbench/sql/query", post(workbench::sql_query))
        .route("/api/workbench/s3/objects", get(workbench::s3_objects))
        .route("/api/workbench/s3/download", get(workbench::s3_download))
        .route("/api/workbench/sftp/list", post(workbench::sftp_list))
        .route(
            "/api/workbench/sftp/download",
            post(workbench::sftp_download),
        )
        .route(
            "/api/workbench/sftp/upload",
            post(workbench::sftp_upload).layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route("/api/workbench/redis/keys", post(workbench::redis_keys))
        .route("/api/workbench/redis/get", post(workbench::redis_get))
        .route("/api/workbench/ssh/ws", get(workbench::ssh_ws))
        .route("/api/workbench/close", post(workbench::close))
        .with_state(workbench_state);
    let environment_router = Router::new()
        .route(
            "/api/environments",
            get(environments::list).post(environments::create),
        )
        .route(
            "/api/environments/:name",
            axum::routing::put(environments::rename).delete(environments::delete),
        )
        .route(
            "/api/environments/:name/available-resources",
            get(environments::available_resources).put(environments::set_available_resources),
        )
        .route(
            "/api/resources",
            get(environments::list_resources).post(environments::add_resource),
        )
        .route(
            "/api/resources/:id",
            axum::routing::put(environments::update_resource).delete(environments::remove_resource),
        )
        .route(
            "/api/environments/:name/resources/:id/access",
            get(environments::resource_access),
        )
        .route(
            "/api/environments/:name/resources/:id/workbench",
            get(environments::resource_workbench_access),
        )
        .with_state(environments);
    let web_router = Router::new()
        .merge(runtime_router)
        .merge(git_platform_router)
        .merge(git_oauth_router)
        .merge(project_router)
        .merge(object_router)
        .merge(environment_router)
        .merge(workbench_router)
        .layer(from_fn_with_state(state.clone(), AppState::require_login));
    Router::new()
        .merge(auth_router)
        .merge(node_router)
        .merge(git_oauth_callback_router)
        .merge(web_router)
        .route("/install.sh", get(node_install::install_script))
        .route("/install.ps1", get(node_install::install_ps1))
        .merge(node_install::node_install_router(
            node_install::NodeInstallState::from_env(),
        ))
        .route("/health", get(health))
        .route("/", get(static_asset))
        .fallback(static_asset)
        .layer(from_fn(log_request))
}

fn parse_bind(value: &str) -> Result<SocketAddr, AppError> {
    value
        .parse::<SocketAddr>()
        .map_err(|error| AppError::Internal(error.to_string()))
}

fn wants_version<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    args.into_iter().any(|arg| {
        let arg = arg.as_ref();
        arg == std::ffi::OsStr::new("--version") || arg == std::ffi::OsStr::new("-V")
    })
}

fn version_text() -> String {
    format!("fdhub {}", env!("CARGO_PKG_VERSION"))
}

#[tokio::main]
#[cfg(not(test))]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if wants_version(std::env::args_os().skip(1)) {
        println!("{}", version_text());
        return Ok(());
    }
    let _log = logging::init("hub", &AppState::default_data_dir())?;
    let bind_value = std::env::var("FDHUB_BIND")
        .unwrap_or_else(|_| format!("0.0.0.0:{}", protocol::DEFAULT_HUB_PORT));
    let bind = parse_bind(&bind_value)?;
    let pool = db::open(&AppState::default_path()).await?;
    let state = Arc::new(AppState::from_pool(pool.clone()));
    let objects =
        objects::ObjectStore::from_pool_in_dir(pool.clone(), &AppState::default_data_dir())?;
    let environments =
        environments::EnvironmentState::from_pool(pool.clone()).with_cipher(objects.cipher());
    let runtime = RuntimeState::from_pool(pool.clone());
    if runtime.registry().await?.is_empty() {
        // A fresh Hub has no cached metadata yet: pull it once in the
        // background so the first visit shows entries. A failed pull only
        // logs; the manual refresh button stays available.
        let startup = runtime.clone();
        tokio::spawn(async move {
            if let Err(error) = startup.refresh_registry().await {
                tracing::warn!(%error, "registry refresh on startup failed");
            }
        });
    }
    let listener = tokio::net::TcpListener::bind(bind).await?;
    tracing::info!(%bind, "hub listening");
    let runtime = runtime.with_cipher(objects.cipher());
    let poller = runtime.clone();
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(15));
        loop {
            ticker.tick().await;
            if let Err(error) = poller.process_git_transitions_once().await {
                tracing::warn!(%error, "git transition processing failed");
            }
        }
    });
    axum::serve(listener, build_app(state, runtime, environments, objects)).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use protocol::{NODE_KEY_HEADER, NODE_SIGNATURE_HEADER};
    use tower::ServiceExt;

    async fn test_state() -> Arc<AppState> {
        Arc::new(AppState::from_pool(db::open_in_memory().await.unwrap()))
    }

    async fn test_app() -> Router {
        let pool = db::open_in_memory().await.unwrap();
        let objects = objects::ObjectStore::with_cipher(
            pool.clone(),
            crypto::CredentialCipher::new(&[4u8; 32]).unwrap(),
        );
        let environments =
            environments::EnvironmentState::from_pool(pool.clone()).with_cipher(objects.cipher());
        build_app(
            test_state().await,
            RuntimeState::from_pool(pool),
            environments,
            objects,
        )
    }

    #[tokio::test]
    async fn health_route_returns_ok() {
        let response = test_app()
            .await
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
    async fn node_install_routes_are_public() {
        let app = test_app().await;
        for path in ["/install.sh", "/install.ps1"] {
            let script = app
                .clone()
                .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(script.status(), 200, "{path}");
        }
        for path in ["/api/node-binary", "/api/node-binary.sha256"] {
            let response = app
                .clone()
                .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert!(
                response.status() == 200 || response.status() == 400,
                "{path} returned {}",
                response.status()
            );
        }
    }

    #[cfg(feature = "embed-web")]
    #[tokio::test]
    async fn index_route_returns_embedded_html() {
        let response = test_app()
            .await
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let content_type = response
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_string();
        assert!(content_type.starts_with("text/html"), "{content_type}");
    }

    #[cfg(feature = "embed-web")]
    #[tokio::test]
    async fn static_assets_come_from_the_embedded_directory() {
        let response = test_app()
            .await
            .oneshot(
                Request::builder()
                    .uri("/index.html")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let content_type = response
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_string();
        assert!(content_type.starts_with("text/html"), "{content_type}");
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let embedded = WEB_DIST
            .get_file("index.html")
            .map(|file| file.contents())
            .unwrap_or_default();
        assert_eq!(body.as_ref(), embedded);

        let missing = test_app()
            .await
            .oneshot(
                Request::builder()
                    .uri("/assets/does-not-exist.js")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(missing.status(), 404);

        let head = test_app()
            .await
            .oneshot(
                Request::builder()
                    .method("HEAD")
                    .uri("/")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(head.status(), 200);
        let rejected = test_app()
            .await
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/not-a-page")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(rejected.status(), 405);
    }

    #[cfg(feature = "embed-web")]
    #[tokio::test]
    async fn embedded_assets_are_served_with_their_content_type() {
        for (extension, expected) in [
            ("js", "text/javascript"),
            ("css", "text/css"),
            ("svg", "image/svg+xml"),
        ] {
            let path = embedded_file_with_extension(extension);
            let Some(path) = path else { continue };
            let response = test_app()
                .await
                .oneshot(
                    Request::builder()
                        .uri(format!("/{path}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), 200, "{path}");
            let content_type = response
                .headers()
                .get(axum::http::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_string();
            assert!(content_type.starts_with(expected), "{path}: {content_type}");
        }
    }

    #[cfg(feature = "embed-web")]
    fn embedded_file_with_extension(extension: &str) -> Option<String> {
        WEB_DIST
            .files()
            .find(|file| {
                file.path().extension().and_then(|value| value.to_str()) == Some(extension)
            })
            .map(|file| file.path().to_string_lossy().into_owned())
    }

    #[cfg(feature = "embed-web")]
    #[tokio::test]
    async fn static_assets_ignore_files_added_to_the_runtime_directory() {
        let dir = WEB_DIST.path();
        let probe = dir.join("__runtime_only_probe__.txt");
        // The fallback web dir lives in the source tree; never write there.
        let in_source_tree = dir.starts_with(env!("CARGO_MANIFEST_DIR"));
        let probe_written = !in_source_tree && std::fs::write(&probe, b"runtime only").is_ok();
        assert!(probe_written || in_source_tree, "probe write failed");
        let response = test_app()
            .await
            .oneshot(
                Request::builder()
                    .uri("/__runtime_only_probe__.txt")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        if probe_written {
            std::fs::remove_file(&probe).unwrap();
        }
        assert_eq!(response.status(), 404);
    }

    #[cfg(not(feature = "embed-web"))]
    #[tokio::test]
    async fn static_routes_report_the_missing_web_build() {
        let response = test_app()
            .await
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), 404);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("does not embed the web frontend"), "{text}");
        assert!(text.contains("embed-web"), "{text}");

        let rejected = test_app()
            .await
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/not-a-page")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(rejected.status(), 405);
    }

    #[tokio::test]
    async fn auth_state_route_returns_needs_setup() {
        let response = test_app()
            .await
            .oneshot(
                Request::builder()
                    .uri("/api/auth/state")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let state: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(state["needs_setup"], true);
        assert_eq!(state["authenticated"], false);
    }

    #[tokio::test]
    async fn runtime_api_requires_web_login() {
        let state = test_state().await;
        let pool = db::open_in_memory().await.unwrap();
        let response = build_app(
            state.clone(),
            RuntimeState::from_pool(pool.clone()),
            environments::EnvironmentState::from_pool(pool.clone()),
            objects::ObjectStore::with_cipher(
                pool,
                crypto::CredentialCipher::new(&[4u8; 32]).unwrap(),
            ),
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
        let response = test_app()
            .await
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/nodes/join")
                    .header("content-type", "application/json")
                    .header(NODE_KEY_HEADER, key.public_hex())
                    .header(
                        NODE_SIGNATURE_HEADER,
                        key.sign(&protocol::signing_payload(
                            "POST",
                            "/api/nodes/join",
                            body.as_bytes(),
                        )),
                    )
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
        let state = test_state().await;
        assert!(state
            .setup(auth::PasswordRequest {
                password: "foundry2026".to_string(),
                confirm: "foundry2026".to_string(),
            })
            .await
            .is_ok());
        let login = state
            .login(auth::PasswordRequest {
                password: "foundry2026".to_string(),
                confirm: "foundry2026".to_string(),
            })
            .await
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
        let pool = db::open_in_memory().await.unwrap();
        let response = build_app(
            state,
            RuntimeState::from_pool(pool.clone()),
            environments::EnvironmentState::from_pool(pool.clone()),
            objects::ObjectStore::with_cipher(
                pool,
                crypto::CredentialCipher::new(&[4u8; 32]).unwrap(),
            ),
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
        let response = test_app()
            .await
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
        assert!(response.headers().contains_key("set-cookie"));
    }

    #[tokio::test]
    async fn login_route_rejects_missing_password() {
        let body = r#"{"password":"foundry2026","confirm":""}"#;
        let response = test_app()
            .await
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
        let response = test_app()
            .await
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
        let response = test_app()
            .await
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

    async fn authenticated_app() -> (Router, String) {
        let pool = db::open_in_memory().await.unwrap();
        // Nodes and admission tokens are bound to an environment; most route
        // tests need one to admit a node into.
        sqlx::raw_sql("INSERT INTO environments (name) VALUES ('主环境');")
            .execute(&pool)
            .await
            .unwrap();
        let state = Arc::new(AppState::from_pool(pool.clone()));
        let password = || auth::PasswordRequest {
            password: "foundry2026".to_string(),
            confirm: "foundry2026".to_string(),
        };
        let (headers, _) = state.setup(password()).await.unwrap();
        let cookie = headers
            .get("set-cookie")
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();
        let objects = objects::ObjectStore::with_cipher(
            pool.clone(),
            crypto::CredentialCipher::new(&[4u8; 32]).unwrap(),
        );
        let app = build_app(
            state,
            RuntimeState::from_pool(pool.clone()).with_cipher(objects.cipher()),
            environments::EnvironmentState::from_pool(pool).with_cipher(objects.cipher()),
            objects,
        );
        (app, cookie)
    }

    async fn send(app: &Router, method: &str, uri: &str, cookie: &str, body: Option<&str>) -> u16 {
        call(app, method, uri, cookie, body).await.status().as_u16()
    }

    async fn call(
        app: &Router,
        method: &str,
        uri: &str,
        cookie: &str,
        body: Option<&str>,
    ) -> axum::response::Response {
        let builder = Request::builder()
            .method(method)
            .uri(uri)
            .header("cookie", cookie);
        let builder = if body.is_some() {
            builder.header("content-type", "application/json")
        } else {
            builder
        };
        let request = builder
            .body(
                body.map(|value| Body::from(value.to_string()))
                    .unwrap_or_else(Body::empty),
            )
            .unwrap();
        app.clone().oneshot(request).await.unwrap()
    }

    async fn send_json<T: serde::de::DeserializeOwned>(
        app: &Router,
        method: &str,
        uri: &str,
        cookie: &str,
        body: Option<&str>,
    ) -> (u16, T) {
        let response = call(app, method, uri, cookie, body).await;
        let status = response.status().as_u16();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    /// Admits a node through the real HTTP flow so runtime routes that need a
    /// known node can be exercised end to end.
    async fn join_node(app: &Router, cookie: &str, environment: &str) -> identity::KeyPair {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/nodes/tokens")
                    .header("cookie", cookie)
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({ "environment": environment }).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let token: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let key = identity::KeyPair::from_bytes([9u8; 32]);
        let payload =
            serde_json::json!({ "token": token["token"], "node_name": "devbox" }).to_string();
        let status = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/nodes/join")
                    .header("content-type", "application/json")
                    .header(NODE_KEY_HEADER, key.public_hex())
                    .header(
                        NODE_SIGNATURE_HEADER,
                        key.sign(&protocol::signing_payload(
                            "POST",
                            "/api/nodes/join",
                            payload.as_bytes(),
                        )),
                    )
                    .body(Body::from(payload))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status();
        assert_eq!(status, 200);
        key
    }

    async fn signed_post(
        app: &Router,
        uri: &str,
        key: &identity::KeyPair,
        body: &str,
    ) -> (u16, serde_json::Value) {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(uri)
                    .header("content-type", "application/json")
                    .header(NODE_KEY_HEADER, key.public_hex())
                    .header(
                        NODE_SIGNATURE_HEADER,
                        key.sign(&protocol::signing_payload("POST", uri, body.as_bytes())),
                    )
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status().as_u16();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    #[tokio::test]
    async fn node_command_route_round_trips() {
        let (app, cookie) = authenticated_app().await;
        let key = join_node(&app, &cookie, "主环境").await;
        let (status, _) = signed_post(
            &app,
            "/api/nodes/agents",
            &key,
            r#"{"node_name":"devbox","agents":[{"id":"opencode","name":"OpenCode","status":"能用","fd_node":"devbox"}]}"#,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(
            send(
                &app,
                "POST",
                "/api/sessions",
                &cookie,
                Some(r#"{"message":"查一下慢查询","agent":"opencode","node":"devbox"}"#)
            )
            .await,
            200
        );
        let (status, heartbeat) = signed_post(
            &app,
            "/api/nodes/heartbeat",
            &key,
            r#"{"node_name":"devbox","last_scan_epoch":0}"#,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(heartbeat["commands"][0]["kind"], "start_session");
        let command_id = heartbeat["commands"][0]["id"].as_i64().unwrap();
        let results = serde_json::json!({
            "node_name": "devbox",
            "results": [{ "id": command_id, "ok": true, "detail": "started", "fd_agent_session_id": "agent-s1" }],
        })
        .to_string();
        let (status, body) = signed_post(&app, "/api/nodes/commands", &key, &results).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["ok"], true);
    }

    #[tokio::test]
    async fn environment_routes_manage_resources_and_session_grants() {
        let (app, cookie) = authenticated_app().await;
        assert_eq!(
            send(
                &app,
                "POST",
                "/api/environments",
                &cookie,
                Some(r#"{"name":"main"}"#)
            )
            .await,
            200
        );
        assert_eq!(
            send(&app, "GET", "/api/environments", &cookie, None).await,
            200
        );
        assert_eq!(
            send(
                &app,
                "PUT",
                "/api/environments/main",
                &cookie,
                Some(r#"{"name":"renamed"}"#)
            )
            .await,
            200
        );
        assert_eq!(
            send(
                &app,
                "POST",
                "/api/resources",
                &cookie,
                Some(r#"{"environment":"renamed","name":"db","address":"mysql://db","fd_username":"reader","fd_credential_ref":"secret-pass"}"#)
            )
            .await,
            200
        );
        let (status, available): (u16, serde_json::Value) = send_json(
            &app,
            "GET",
            "/api/environments/renamed/available-resources",
            &cookie,
            None,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(available.as_array().map(Vec::len), Some(1));
        assert_eq!(available[0]["enabled"], true);
        assert_eq!(
            send(
                &app,
                "PUT",
                "/api/environments/renamed/available-resources",
                &cookie,
                Some(r#"{"resource_ids":[]}"#)
            )
            .await,
            200
        );
        assert_eq!(
            send(
                &app,
                "GET",
                "/api/environments/renamed/resources/1/workbench",
                &cookie,
                None
            )
            .await,
            400
        );
        assert_eq!(
            send(
                &app,
                "PUT",
                "/api/environments/renamed/available-resources",
                &cookie,
                Some(r#"{"resource_ids":[1]}"#)
            )
            .await,
            200
        );
        let (status, workbench): (u16, serde_json::Value) = send_json(
            &app,
            "GET",
            "/api/environments/renamed/resources/1/workbench",
            &cookie,
            None,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(workbench["fd_username"], "reader");
        assert_eq!(workbench["fd_credential_ready"], true);
        assert_eq!(workbench["fd_credential_hint"], "sec… 已保存");
        assert!(!workbench.to_string().contains("secret-pass"));
        assert_eq!(
            send(
                &app,
                "GET",
                "/api/environments/renamed/resources/999/workbench",
                &cookie,
                None
            )
            .await,
            400
        );
        assert_eq!(
            send(
                &app,
                "PUT",
                "/api/resources/1",
                &cookie,
                Some(r#"{"environment":"renamed","name":"db2","address":"mysql://db2","fd_sensitive":true}"#)
            )
            .await,
            200
        );
        let (status, denied): (u16, serde_json::Value) = send_json(
            &app,
            "GET",
            "/api/environments/renamed/resources/1/access?session=s1",
            &cookie,
            None,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(denied["allowed"], false);
        assert_eq!(
            send(
                &app,
                "PUT",
                "/api/resources/1",
                &cookie,
                Some(r#"{"environment":"renamed","name":"db2","address":"mysql://db2","fd_sensitive":true,"fd_session_grants":"s1"}"#)
            )
            .await,
            200
        );
        let (status, access): (u16, serde_json::Value) = send_json(
            &app,
            "GET",
            "/api/environments/renamed/resources/1/access?session=s1",
            &cookie,
            None,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(access["allowed"], true);
        let (_, denied): (u16, serde_json::Value) = send_json(
            &app,
            "GET",
            "/api/environments/renamed/resources/1/access?session=other",
            &cookie,
            None,
        )
        .await;
        assert_eq!(denied["allowed"], false);
        assert_eq!(
            send(&app, "DELETE", "/api/resources/1", &cookie, None).await,
            200
        );
        assert_eq!(
            send(&app, "DELETE", "/api/resources/1", &cookie, None).await,
            400
        );
        assert_eq!(
            send(&app, "DELETE", "/api/resources/999", &cookie, None).await,
            400
        );
        assert_eq!(
            send(&app, "DELETE", "/api/environments/missing", &cookie, None).await,
            400
        );
        let (status, all_resources): (u16, serde_json::Value) =
            send_json(&app, "GET", "/api/resources", &cookie, None).await;
        assert_eq!(status, 200);
        assert_eq!(all_resources.as_array().map(Vec::len), Some(0));
        assert_eq!(send(&app, "GET", "/api/projects", &cookie, None).await, 200);
        assert_eq!(
            send(&app, "DELETE", "/api/environments/renamed", &cookie, None).await,
            200
        );
    }

    #[tokio::test]
    async fn session_resource_grant_route_binds_grant_to_session_environment() {
        let (app, cookie) = authenticated_app().await;
        let key = join_node(&app, &cookie, "主环境").await;
        let (status, _) = signed_post(
            &app,
            "/api/nodes/agents",
            &key,
            r#"{"node_name":"devbox","agents":[{"id":"opencode","name":"OpenCode","status":"能用","fd_node":"devbox"}]}"#,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(
            send(
                &app,
                "POST",
                "/api/environments",
                &cookie,
                Some(r#"{"name":"other"}"#)
            )
            .await,
            200
        );
        assert_eq!(
            send(
                &app,
                "POST",
                "/api/resources",
                &cookie,
                Some(r#"{"environment":"主环境","name":"db","address":"mysql://db","fd_sensitive":true}"#)
            )
            .await,
            200
        );
        assert_eq!(
            send(
                &app,
                "POST",
                "/api/resources",
                &cookie,
                Some(r#"{"environment":"other","name":"far","address":"mysql://far","fd_sensitive":true}"#)
            )
            .await,
            200
        );
        let (status, created): (u16, serde_json::Value) = send_json(
            &app,
            "POST",
            "/api/sessions",
            &cookie,
            Some(r#"{"message":"查一下慢查询","agent":"opencode","node":"devbox","environment":"主环境"}"#),
        )
        .await;
        assert_eq!(status, 200, "{created}");
        let session_id = created["session"]["id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let (status, granted): (u16, serde_json::Value) = send_json(
            &app,
            "POST",
            &format!("/api/sessions/{session_id}/resources/1/grant"),
            &cookie,
            None,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(granted["fd_session_grants"], session_id);
        assert_eq!(
            send(
                &app,
                "POST",
                &format!("/api/sessions/{session_id}/resources/2/grant"),
                &cookie,
                None
            )
            .await,
            400
        );
        assert_eq!(
            send(
                &app,
                "POST",
                "/api/sessions/missing/resources/1/grant",
                &cookie,
                None
            )
            .await,
            400
        );
    }

    #[tokio::test]
    async fn node_token_routes_list_and_create() {
        let (app, cookie) = authenticated_app().await;
        assert_eq!(
            send(&app, "GET", "/api/nodes/tokens", &cookie, None).await,
            200
        );
        let (status, created): (u16, serde_json::Value) = send_json(
            &app,
            "POST",
            "/api/nodes/tokens",
            &cookie,
            Some(r#"{"environment":"主环境"}"#),
        )
        .await;
        assert_eq!(status, 200);
        let token = created["token"].as_str().unwrap_or_default().to_string();
        assert!(!token.is_empty());
        let (_, listed): (u16, Vec<serde_json::Value>) =
            send_json(&app, "GET", "/api/nodes/tokens", &cookie, None).await;
        // The list masks tokens but still shows the new one's prefix.
        let masked = listed
            .iter()
            .filter_map(|entry| entry["token"].as_str())
            .any(|entry| token.starts_with(entry.trim_end_matches('…')));
        assert!(masked, "{listed:?}");
    }

    #[test]
    fn parse_bind_accepts_socket_address() {
        assert!(parse_bind("0.0.0.0:8080").is_ok());
    }

    #[test]
    fn parse_bind_rejects_bad_address() {
        assert!(parse_bind("not-an-address").is_err());
    }

    #[test]
    fn version_flag_is_recognized() {
        assert!(wants_version(["--version"]));
        assert!(wants_version(["-V"]));
        assert!(!wants_version(["--help"]));
        assert!(!wants_version(Vec::<String>::new()));
        assert!(version_text().starts_with("fdhub "));
        assert!(version_text().contains(env!("CARGO_PKG_VERSION")));
    }

    #[tokio::test]
    async fn session_archive_restore_and_delete_routes_work() {
        let (app, cookie) = authenticated_app().await;
        let key = join_node(&app, &cookie, "主环境").await;
        assert_eq!(
            signed_post(
                &app,
                "/api/nodes/agents",
                &key,
                r#"{"node_name":"devbox","agents":[{"id":"opencode","name":"OpenCode","status":"能用","fd_node":"devbox"}]}"#,
            )
            .await
            .0,
            200
        );
        let (status, created): (u16, serde_json::Value) = send_json(
            &app,
            "POST",
            "/api/sessions",
            &cookie,
            Some(r#"{"message":"归档测试","agent":"opencode","node":"devbox","environment":"主环境"}"#),
        )
        .await;
        assert_eq!(status, 200, "{created}");
        let id = created["session"]["id"].as_str().unwrap().to_string();

        let (status, _): (u16, serde_json::Value) = send_json(
            &app,
            "DELETE",
            &format!("/api/sessions/{id}"),
            &cookie,
            None,
        )
        .await;
        assert_eq!(status, 400);
        let (status, archived): (u16, serde_json::Value) = send_json(
            &app,
            "POST",
            &format!("/api/sessions/{id}/archive"),
            &cookie,
            None,
        )
        .await;
        assert_eq!(
            status, 400,
            "running session archive must be refused: {archived}"
        );
        let (status, listed): (u16, Vec<serde_json::Value>) = send_json(
            &app,
            "GET",
            "/api/sessions?include_archived=1",
            &cookie,
            None,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(listed.len(), 1);
        let (status, restored): (u16, serde_json::Value) = send_json(
            &app,
            "POST",
            &format!("/api/sessions/{id}/restore"),
            &cookie,
            None,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(restored["archived"], false);
        let (status, _): (u16, serde_json::Value) =
            send_json(&app, "POST", "/api/sessions/missing/archive", &cookie, None).await;
        assert_eq!(status, 400);

        // Import a completed session from the node, archive it, then delete it
        // through the real HTTP route.
        let (status, _) = signed_post(
            &app,
            "/api/nodes/sessions",
            &key,
            r#"{"node_name":"devbox","sessions":[{"id":"acp-1","title":"导入归档","cwd":"/work/acp-1","fd_agent":"opencode"}]}"#,
        )
        .await;
        assert_eq!(status, 200);
        let (status, imported): (u16, serde_json::Value) = send_json(
            &app,
            "POST",
            "/api/sessions/import",
            &cookie,
            Some(r#"{"session_id":"acp-1","node":"devbox"}"#),
        )
        .await;
        assert_eq!(status, 200, "{imported}");
        let imported_id = imported["id"].as_str().unwrap().to_string();
        let (status, archived): (u16, serde_json::Value) = send_json(
            &app,
            "POST",
            &format!("/api/sessions/{imported_id}/archive"),
            &cookie,
            None,
        )
        .await;
        assert_eq!(status, 200, "{archived}");
        let (status, deleted): (u16, serde_json::Value) = send_json(
            &app,
            "DELETE",
            &format!("/api/sessions/{imported_id}"),
            &cookie,
            None,
        )
        .await;
        assert_eq!(status, 200, "{deleted}");
        assert_eq!(deleted["ok"], true);
    }

    #[tokio::test]
    async fn project_and_git_platform_routes_cover_crud() {
        let (app, cookie) = authenticated_app().await;
        let (status, platform): (u16, serde_json::Value) = send_json(
            &app,
            "POST",
            "/api/git-platforms",
            &cookie,
            Some(r#"{"name":"GitHub","kind":"github","base_url":"https://github.com","credential":"ghp_secret","clone_protocol":"https"}"#),
        )
        .await;
        assert_eq!(status, 200);
        assert!(!platform.to_string().contains("ghp_secret"));
        let platform_id = platform["id"].as_str().unwrap().to_string();

        let (status, platforms): (u16, serde_json::Value) =
            send_json(&app, "GET", "/api/git-platforms", &cookie, None).await;
        assert_eq!(status, 200);
        assert_eq!(platforms.as_array().map(Vec::len), Some(1));

        let (status, updated): (u16, serde_json::Value) = send_json(
            &app,
            "PUT",
            &format!("/api/git-platforms/{platform_id}"),
            &cookie,
            Some(r#"{"name":"GitHub","kind":"github","base_url":"https://github.com","clone_protocol":"ssh"}"#),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(updated["clone_protocol"], "ssh");

        let (status, project): (u16, serde_json::Value) = send_json(
            &app,
            "POST",
            "/api/projects",
            &cookie,
            Some(r#"{"name":"Docs","environments":["主环境"],"base_branch":"main","merge_strategy":"pr_manual"}"#),
        )
        .await;
        assert_eq!(status, 200);
        let project_id = project["id"].as_str().unwrap().to_string();

        let (status, fetched): (u16, serde_json::Value) = send_json(
            &app,
            "GET",
            &format!("/api/projects/{project_id}"),
            &cookie,
            None,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(fetched["name"], "Docs");

        let (status, _): (u16, serde_json::Value) = send_json(
            &app,
            "PUT",
            &format!("/api/projects/{project_id}"),
            &cookie,
            Some(r#"{"name":"Docs2","environments":["主环境"],"base_branch":"develop","merge_strategy":"local_merge"}"#),
        )
        .await;
        assert_eq!(status, 200);

        let (status, archived): (u16, serde_json::Value) = send_json(
            &app,
            "POST",
            &format!("/api/projects/{project_id}/archive"),
            &cookie,
            Some(r#"{"confirm_running":false}"#),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(archived["archived"], true);

        let (status, restored): (u16, serde_json::Value) = send_json(
            &app,
            "POST",
            &format!("/api/projects/{project_id}/restore"),
            &cookie,
            None,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(restored["archived"], false);

        let (status, _): (u16, serde_json::Value) = send_json(
            &app,
            "DELETE",
            &format!("/api/git-platforms/{platform_id}"),
            &cookie,
            None,
        )
        .await;
        assert_eq!(status, 200);
    }

    #[tokio::test]
    async fn workbench_sftp_upload_accepts_bodies_larger_than_axum_default() {
        let (app, cookie) = authenticated_app().await;
        let data = "A".repeat(3 * 1024 * 1024 * 4 / 3);
        let body = serde_json::json!({
            "channel_id": "missing",
            "path": "/big.bin",
            "data": data
        })
        .to_string();
        let status = send(
            &app,
            "POST",
            "/api/workbench/sftp/upload",
            &cookie,
            Some(&body),
        )
        .await;
        assert_eq!(status, 400);
    }
}

#[cfg(test)]
mod object_route_tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    #[tokio::test]
    async fn object_routes_are_wired_and_require_login() {
        let pool = db::open_in_memory().await.unwrap();
        sqlx::query("INSERT INTO environments (name) VALUES ('work')")
            .execute(&pool)
            .await
            .unwrap();
        let state = Arc::new(AppState::from_pool(pool.clone()));
        let (headers, _) = state
            .setup(auth::PasswordRequest {
                password: "foundry2026".to_string(),
                confirm: "foundry2026".to_string(),
            })
            .await
            .unwrap();
        let cookie = headers
            .get("set-cookie")
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();
        let objects = objects::ObjectStore::with_cipher(
            pool.clone(),
            crypto::CredentialCipher::new(&[8u8; 32]).unwrap(),
        );
        let app = build_app(
            state,
            RuntimeState::from_pool(pool.clone()).with_cipher(objects.cipher()),
            environments::EnvironmentState::from_pool(pool),
            objects,
        );

        for (method, path, body) in [
            ("GET", "/api/providers", None),
            (
                "POST",
                "/api/providers",
                Some(r#"{"name":"P","endpoint":"e"}"#),
            ),
            (
                "PUT",
                "/api/providers/P",
                Some(r#"{"name":"P","endpoint":"e2"}"#),
            ),
            ("DELETE", "/api/providers/P", None),
            ("GET", "/api/skills", None),
            ("POST", "/api/skills", Some(r#"{"name":"s","body":"b"}"#)),
            ("PUT", "/api/skills/s", Some(r#"{"name":"s","body":"b2"}"#)),
            ("DELETE", "/api/skills/s", None),
            ("GET", "/api/preferences", None),
            ("POST", "/api/preferences", Some(r#"{"text":"short"}"#)),
            ("PUT", "/api/preferences/1", Some(r#"{"text":"shorter"}"#)),
            ("DELETE", "/api/preferences/1", None),
            ("GET", "/api/approval-rules", None),
            (
                "POST",
                "/api/approval-rules",
                Some(r#"{"environment":"work","action":"push"}"#),
            ),
            ("DELETE", "/api/approval-rules/1", None),
            ("GET", "/api/settings", None),
            (
                "PUT",
                "/api/settings",
                Some(r#"{"default_environment":"work"}"#),
            ),
        ] {
            let builder = Request::builder()
                .method(method)
                .uri(path)
                .header("cookie", &cookie)
                .header("content-type", "application/json");
            let response = app
                .clone()
                .oneshot(builder.body(Body::from(body.unwrap_or(""))).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), 200, "{method} {path}");
        }

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/sessions")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 401);
    }
}
