//! Hub HTTP surface: health, single-user auth and device WebSocket ingress.
//!
//! HTTP and device ingress share one `FDHUB_BIND` listener, which may bind
//! loopback for local use or a wildcard address for an externally reachable
//! Hub behind a TLS reverse proxy. Node identity remains a separate key-pair
//! handshake implemented in `ingress`; this module only transports its frames
//! and never signs web credentials.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use axum::extract::ws::{
    rejection::WebSocketUpgradeRejection, Message, WebSocket, WebSocketUpgrade,
};
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{self, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use storage::{AgentScan, Binding, Device, Execution, Project, Session, Storage, StorageError};
use tokio::sync::mpsc;
use tower_cookies::cookie::time::Duration;
use tower_cookies::cookie::SameSite;
use tower_cookies::{Cookie, CookieManagerLayer, Cookies};

use crate::auth::{AuthError, AuthState};
use crate::ingress::{self, IngressError};
use crate::scheduling;
use crate::scheduling::{PROJECT_MISSING, RETRY_HISTORY_MISSING, RETRY_UNCHANGED};
use protocol::NODE_UPDATE_SHA256_FROM_HEADER;

mod profiles;
mod resources;

/// `X-Forwarded-Proto` set by a trusted reverse proxy when the client-facing
/// hop is HTTPS. Only this signal drives the session cookie `Secure` flag.
const FORWARDED_PROTO_HEADER: &str = "x-forwarded-proto";
const FORWARDED_PROTO_HTTPS: &str = "https";
const SESSION_COOKIE: &str = "fd_session";
/// Nodes connect to `protocol::DEFAULT_HUB_BIND` (unless `FDHUB_BIND`
/// overrides it) and upgrade the root path, so `/` stays authoritative.
/// `/ws` is only an explicit alias for the Vite dev proxy; both paths are
/// declared together here. Hard-coded `ws://` URLs exist in tests only.
const WS_PATHS: [&str; 2] = ["/", "/ws"];
/// Embedded assets are content-hashed by Vite, so they can be cached forever.
/// The same policy is applied to every embedded asset path: the Hub only
/// serves files from its build-time embedded bundle, never mutable uploads.
const ASSET_CACHE_CONTROL: &str = "public, max-age=31536000, immutable";
/// The root document is re-validated on every load so a new Hub version's
/// hashed bundles are picked up immediately.
const ROOT_CACHE_CONTROL: &str = "no-store";
const UNAUTHORIZED: &str = "unauthorized";
/// Response header an unauthenticated `GET /api/me` carries when the hub has a
/// password installed. A 401 without it means "first-time setup required";
/// a 401 with it means "initialized, sign in". Status codes stay 200/401/500.
const INITIALIZED_HEADER: &str = "x-foundry-initialized";
const INITIALIZED_HEADER_VALUE: &str = "1";
/// Body text for paths that exist in neither the API nor the static bundle.
const NOT_FOUND_MESSAGE: &str = "not found";
const NOSNIFF: &str = "nosniff";
/// Defense in depth for embedded static responses: only same-origin script
/// and style, `data:` images, and no framing or base rewriting.
const CSP_STATIC: &str =
    "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; script-src 'self'";
const CONTENT_TYPE_HTML: &str = "text/html; charset=utf-8";
const CONTENT_TYPE_JS: &str = "text/javascript; charset=utf-8";
const CONTENT_TYPE_CSS: &str = "text/css; charset=utf-8";
const CONTENT_TYPE_JSON: &str = "application/json; charset=utf-8";
const CONTENT_TYPE_SVG: &str = "image/svg+xml";
const CONTENT_TYPE_BINARY: &str = "application/octet-stream";
/// One-click installers are plain text so a browser can show them and `curl`
/// can pipe them straight to `sh` / PowerShell.
const CONTENT_TYPE_PLAIN: &str = "text/plain; charset=utf-8";
/// Compile-time embedded installers: no runtime filesystem dependency and no
/// external fetch. Any edit to `scripts/install.{sh,ps1}` is picked up at rebuild.
const INSTALL_SH_SCRIPT: &str = include_str!("../../../scripts/install.sh");
const INSTALL_PS1_SCRIPT: &str = include_str!("../../../scripts/install.ps1");
/// Anonymous endpoints share the router with WebSocket upgrades, so the
/// explicit cap protects them instead of disabling body limits globally.
const MAX_REQUEST_BODY_BYTES: usize = 2 * 1024 * 1024;
/// Maximum size of a single WebSocket text frame accepted from a node. Larger
/// frames are a protocol violation and terminate the connection.
const MAX_WS_FRAME_BYTES: usize = 64 * 1024;
/// Production idle timeout for a node WebSocket: a connection that carries no
/// frame for this long is considered dead and the device is marked offline.
const WS_IDLE_TIMEOUT: tokio::time::Duration = tokio::time::Duration::from_secs(90);
/// Capability advertised by a node that can run the ACP initialize probe.
const SCAN_CAPABILITY: &str = "acp";
/// Fixed agent id for a Hub-triggered rescan of the supported-bin list.
const RESCAN_AGENT_ID: &str = "acp";
/// Directory holding Hub-hosted node binaries. The Docker image sets this to
/// its built-in `/app/node-binaries`; binary deployments may point it at a
/// local mirror. The handler never fetches binaries from any external source.
const NODE_BINARIES_DIR_ENV: &str = "FD_NODE_BINARIES_DIR";
/// Closed target sets: exact lowercase matches only. `..`, absolute paths and
/// case variants fail here before any filesystem path is assembled.
const NODE_BINARY_OSES: [&str; 3] = ["linux", "windows", "darwin"];
const NODE_BINARY_ARCHES: [&str; 3] = ["amd64", "arm64", "armv7"];
const NODE_BINARY_FILENAME: &str = "fdnode";
const NODE_BINARY_FILENAME_WINDOWS: &str = "fdnode.exe";
/// Deterministic prefix for Hub-generated stage-1 resource ids. The nanosecond
/// component keeps ids unique within one millisecond without a UUID dependency.
const STAGE1_ID_PREFIX: &str = "fd-stage1";
/// Directory inside a project's fixed root that holds per-execution worktrees.
const WORKTREE_DIR: &str = ".worktrees";
pub(crate) const PROJECT_NOT_FOUND: &str = "项目不存在";
const PROJECT_ARCHIVED: &str = "项目已归档，不能继续写入";
pub(crate) const TASK_NOT_FOUND: &str = "任务不存在";
const TASK_NAME_REQUIRED: &str = "项目名称不能为空";
const TASK_TITLE_REQUIRED: &str = "任务标题不能为空";
const TASK_PROMPT_REQUIRED: &str = "任务提示词不能为空";
const TASK_DONE_WHEN_REQUIRED: &str = "完成描述不能为空";
const TASK_STATE_INVALID: &str = "非法任务状态迁移";
const TASK_RETRY_REQUIRES_FAILED: &str = "只有失败任务可以重试";
const NODE_OFFLINE: &str = "目标设备不在线，任务未下发";
const ARCHIVE_CONFLICT: &str = "项目已归档，不能重复归档";
const RESTORE_CONFLICT: &str = "项目未归档，不能还原";
const STAGE1_STATUS_INVALID: &str = "项目状态无效";
const BINDING_NODE_REQUIRED: &str = "设备 node_id 不能为空";
const BINDING_ROOT_REQUIRED: &str = "固定根目录不能为空";
const BINDING_NODE_NOT_FOUND: &str = "设备不存在";
const BINDING_NODE_OFFLINE: &str = "目标设备不在线，不能绑定";
const BINDING_CONFLICT: &str = "该设备已绑定到其他固定目录";
const SESSION_PROMOTE_NO_PROJECT: &str = "会话尚未归入项目，请先归入项目";
const SESSION_DEMOTE_INVALID: &str = "只有待办或复核中的任务可以退回对话";
const SESSION_PROMOTE_INVALID: &str = "只有对话状态的会话可以转为任务";
const SESSION_CWD_REQUIRED: &str = "创建会话必须指定工作目录 cwd";
const TASK_PROMPT_MISSING: &str = "任务缺少 prompt";
const TASK_DONE_WHEN_MISSING: &str = "任务缺少完成标准描述";
const HOME_RECENT_LIMIT: usize = 20;
/// Result of reading the system clock, injected by tests through [`AppState`].
type ClockResult = Result<i64, protocol::ClockError>;

/// Read the request timestamp or return the concrete 500 response. Every
/// clock-dependent handler shares this preamble so failure behavior cannot
/// drift between endpoints.
macro_rules! now_or_return {
    ($state:expr) => {
        match crate::http::now_for($state) {
            Ok(now) => now,
            Err(response) => return *response,
        }
    };
}
pub(crate) use now_or_return;

/// Unwrap an `HttpError` result in a `Response`-returning handler. All callers
/// share the macro body's `return` line, which is covered by any one concrete
/// error test (clock, poisoned storage, rescan encode) instead of leaving a
/// separate unreachable `return` at each call site.
macro_rules! http_try {
    ($result:expr) => {
        match $result {
            Ok(value) => value,
            Err(response) => return *response,
        }
    };
}
pub(crate) use http_try;

/// Shared application state for HTTP and WebSocket handlers.
#[derive(Clone)]
pub struct AppState {
    auth: Arc<Mutex<AuthState>>,
    storage: Arc<Mutex<Storage>>,
    /// True when the configured bind exposes the Hub beyond loopback. Used by
    /// `/api/me` to render the plaintext-access warning in the web client.
    external_access: bool,
    /// Production always reads the real clock; tests inject a concrete error
    /// value so every handler's clock-failure response is exercised for real.
    clock: Arc<dyn Fn() -> ClockResult + Send + Sync>,
    /// WebSocket idle timeout. Production uses [`WS_IDLE_TIMEOUT`]; tests inject
    /// a short duration to exercise the idle-close path without waiting 90s.
    ws_idle_timeout: tokio::time::Duration,
    /// Live node sockets, keyed by the node id established in their hello.
    /// Each sender is cloned briefly while a rescan frame is queued; the map
    /// lock is never held across an await or a socket write.
    live_txs: Arc<Mutex<HashMap<String, mpsc::UnboundedSender<String>>>>,
    /// In-memory cache of the newest `session_list_result` frame received
    /// from each `(node_id, agent_id)`. These results have no Hub session row,
    /// so they bypass event persistence and are served directly to the HTTP
    /// listing endpoint.
    agent_session_lists: Arc<Mutex<HashMap<String, AgentSessionListCache>>>,
    /// Hub-local git engine (bare repos, remotes, outbox worker). Shared by
    /// every code-area handler; credential plaintext never leaves it.
    git: Arc<crate::git::GitEngine>,
}

/// One node's most recent answer to a `SessionList` command. `updated_at`
/// uses the Hub clock so a request can wait until a strictly newer answer
/// arrives instead of returning a stale cached list.
#[derive(Debug, Clone)]
struct AgentSessionListCache {
    /// Either a serialized list or a serialized error object; `error` is
    /// `Some` for the latter so the endpoint can surface the real cause.
    sessions_json: String,
    error: Option<String>,
    updated_at: i64,
}

impl AppState {
    /// Construct application state from an already opened auth state and store.
    /// Production constructor that carries the bind scope into HTTP handlers.
    pub fn with_external_access(
        auth: AuthState,
        storage: Storage,
        external_access: bool,
        git: Arc<crate::git::GitEngine>,
    ) -> Self {
        Self::with_clock_ws_git(
            auth,
            storage,
            Arc::new(protocol::now_millis),
            WS_IDLE_TIMEOUT,
            external_access,
            git,
        )
    }

    fn with_clock_ws_git(
        auth: AuthState,
        storage: Storage,
        clock: Arc<dyn Fn() -> ClockResult + Send + Sync>,
        ws_idle_timeout: tokio::time::Duration,
        external_access: bool,
        git: Arc<crate::git::GitEngine>,
    ) -> Self {
        Self {
            auth: Arc::new(Mutex::new(auth)),
            storage: Arc::new(Mutex::new(storage)),
            external_access,
            clock,
            ws_idle_timeout,
            live_txs: Arc::new(Mutex::new(HashMap::new())),
            agent_session_lists: Arc::new(Mutex::new(HashMap::new())),
            git,
        }
    }

    /// Shared git engine for code-area handlers.
    pub(crate) fn git_engine(&self) -> Arc<crate::git::GitEngine> {
        self.git.clone()
    }

    /// Locked storage guard shared with the git handlers. `Err` carries the
    /// poisoned-lock response so no handler unwraps the lock.
    pub(crate) fn storage_guard(
        &self,
    ) -> Result<std::sync::MutexGuard<'_, Storage>, Box<Response>> {
        self.storage.lock().map_err(|_| {
            Box::new(json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "storage unavailable",
            ))
        })
    }
}

/// Selector for the HTML served by non-upgrade page requests.
type HtmlSource = Arc<dyn Fn() -> Option<&'static [u8]> + Send + Sync>;
/// Selector for an embedded asset by its path relative to `packages/web/dist`.
type AssetSource = Arc<dyn Fn(&str) -> Option<&'static [u8]> + Send + Sync>;

/// Source for the embedded web bundle. Production reads `include_dir` assets;
/// tests inject stable in-memory bytes so no checked-out build output is
/// required and every response branch can be asserted without cfg exclusions.
struct WebSource {
    html: HtmlSource,
    asset: AssetSource,
}

impl WebSource {
    fn embedded() -> Self {
        Self {
            html: Arc::new(crate::index_html),
            asset: Arc::new(crate::asset),
        }
    }
}

#[derive(Deserialize)]
struct SetupRequest {
    token: String,
    password: String,
}

#[derive(Deserialize)]
struct LoginRequest {
    password: String,
}

#[derive(Deserialize)]
struct PasswordRequest {
    current_password: String,
    new_password: String,
}

#[derive(Serialize)]
struct DeviceListPayload {
    devices: Vec<DevicePayload>,
}

#[derive(Serialize)]
struct DevicePayload {
    node_id: String,
    fingerprint: String,
    display_name: String,
    status: String,
    /// Last node-reported version, read from the device's metadata object.
    node_version: Option<String>,
    /// Last discrete update stage, read from the same metadata object.
    update_phase: Option<String>,
    /// Latest validated load ratios from the node heartbeat metadata.
    load_avg: Option<f64>,
    memory_free_ratio: Option<f64>,
    cpu_usage: Option<f64>,
    last_heartbeat: Option<i64>,
    created_at: i64,
}

#[derive(Deserialize)]
struct RenameDeviceRequest {
    display_name: String,
}

#[derive(Deserialize)]
struct ProjectRequest {
    name: String,
    #[serde(default)]
    has_code: Option<bool>,
}

#[derive(Serialize)]
struct ProjectPayload {
    project_id: String,
    name: String,
    has_code: bool,
    status: String,
    created_at: i64,
    archived_at: Option<i64>,
}

/// Partial update for a pending task's device/agent allow-lists. Each field
/// is `Option`: an absent key leaves that list unchanged, an explicit empty
/// array clears it, and a non-empty array replaces it.
#[derive(Deserialize)]
struct TaskAllowListUpdate {
    #[serde(default)]
    allowed_node_ids: Option<Vec<String>>,
    #[serde(default)]
    allowed_agent_ids: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct TaskRequest {
    title: String,
    prompt: String,
    /// Structured completion rule; absent or blank means human acceptance.
    done_when_criteria: Option<String>,
    done_when_description: String,
    #[serde(default)]
    allowed_node_ids: Vec<String>,
    #[serde(default)]
    allowed_agent_ids: Vec<String>,
}

#[derive(Serialize)]
struct TaskPayload {
    task_id: String,
    project_id: String,
    title: String,
    prompt: String,
    done_when_criteria: Option<String>,
    done_when_description: String,
    allowed_node_ids_json: String,
    allowed_agent_ids_json: String,
    needs_human_acceptance: bool,
    state: String,
    failure_reason: Option<String>,
    created_at: i64,
    updated_at: i64,
}

#[derive(Serialize)]
struct ExecutionPayload {
    execution_id: String,
    task_id: String,
    project_id: String,
    node_id: String,
    agent_id: String,
    state: String,
    reason: Option<String>,
    output_json: Option<String>,
    created_at: i64,
    started_at: Option<i64>,
    finished_at: Option<i64>,
}

#[derive(Serialize)]
struct AssignmentPayload {
    execution_id: String,
}

#[derive(Serialize)]
struct ProjectListPayload {
    projects: Vec<ProjectPayload>,
}

#[derive(Serialize)]
struct TaskListPayload {
    tasks: Vec<TaskPayload>,
}

#[derive(Serialize)]
struct ExecutionListPayload {
    executions: Vec<ExecutionPayload>,
}

#[derive(Debug, Deserialize)]
struct BindingRequest {
    node_id: String,
    root_path: String,
}

#[derive(Debug, Serialize)]
struct BindingPayload {
    binding_id: String,
    project_id: String,
    node_id: String,
    root_path: String,
    created_at: i64,
}

#[derive(Debug, Serialize)]
struct BindingListPayload {
    bindings: Vec<BindingPayload>,
}

enum BindingWrite {
    Created(Binding),
    Unchanged(Binding),
    Conflict,
}

#[derive(Serialize)]
struct AgentListPayload {
    agents: Vec<AgentPayload>,
}

#[derive(Serialize)]
struct AgentPayload {
    scan_id: String,
    node_id: String,
    agent_id: String,
    state: String,
    capabilities_json: String,
    note: Option<String>,
    detected_bin: Option<String>,
    is_custom: bool,
    scanned_at: i64,
}

impl From<AgentScan> for AgentPayload {
    fn from(scan: AgentScan) -> Self {
        Self {
            scan_id: scan.scan_id,
            node_id: scan.node_id,
            agent_id: scan.agent_id,
            state: scan.state,
            capabilities_json: scan.capabilities_json,
            note: scan.note,
            detected_bin: scan.detected_bin,
            is_custom: scan.is_custom,
            scanned_at: scan.scanned_at,
        }
    }
}

#[derive(Deserialize)]
struct RescanRequest {
    node_id: String,
    #[serde(default)]
    bin: Option<String>,
}

#[derive(Serialize)]
struct RescanAccepted {
    accepted: bool,
}

#[derive(Serialize)]
struct ErrorPayload {
    error: &'static str,
}

/// Extract the `error` message from a serialized node session-list error
/// frame. Falls back to a generic reason when the payload is malformed so a
/// broken node never hides the fact that listing failed entirely.
fn payload_error_message(payload_json: &str) -> String {
    serde_json::from_str::<serde_json::Value>(payload_json)
        .ok()
        .and_then(|value| {
            value
                .get("error")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| String::from("session list failed on node"))
}

#[derive(Serialize)]
struct TokenListPayload {
    tokens: Vec<TokenView>,
}

#[derive(Serialize)]
struct TokenView {
    token_id: String,
    created_at: i64,
    used_at: Option<i64>,
}

#[derive(Serialize)]
struct CreatedTokenPayload {
    token_id: String,
    token: String,
}

#[derive(Serialize)]
struct RemovedTokenPayload {
    removed: bool,
}

/// Web-facing projection of a Hub-owned session. `updated_at` is derived from
/// the newest persisted event (or the creation time when no event exists), so
/// the frontend sees a stable identifier for polling.
#[derive(Debug, Serialize)]
struct SessionView {
    session_id: String,
    node_id: String,
    agent_id: String,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug, Serialize)]
struct SessionListView {
    sessions: Vec<SessionView>,
}

#[derive(Debug, Serialize)]
struct SessionEventView {
    seq: i64,
    node_id: String,
    kind: String,
    payload_json: String,
    fd_started_at: Option<i64>,
    fd_finished_at: Option<i64>,
    text: Option<String>,
    tool_call: Option<serde_json::Value>,
}

#[derive(Debug, Serialize)]
struct SessionEventListView {
    events: Vec<SessionEventView>,
}

#[derive(Debug, Deserialize)]
struct PromoteSessionRequest {
    /// Dispatch prompt written onto the promoted task. When omitted or
    /// blank, the stored conversation title is used instead so the task is
    /// always dispatchable after a successful promote.
    #[serde(default)]
    prompt: Option<String>,
    #[serde(default)]
    done_when_criteria: Vec<String>,
    done_when_description: String,
    #[serde(default)]
    needs_human_acceptance: bool,
}

#[derive(Debug, Serialize)]
struct HomePayload {
    pending: Vec<HomeTaskView>,
    running: Vec<HomeTaskView>,
    review: Vec<HomeTaskView>,
    recent: Vec<HomeTaskView>,
}

#[derive(Debug, Serialize)]
struct HomeTaskView {
    session_id: String,
    project_id: String,
    title: String,
    prompt: String,
    done_when_description: String,
    needs_human_acceptance: bool,
    state: String,
    updated_at: i64,
}

#[derive(Debug, Deserialize)]
struct NewSessionRequest {
    #[serde(default)]
    project_id: Option<String>,
    agent_id: String,
    #[serde(default)]
    node_id: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    profile_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PromptSessionRequest {
    text: String,
}

#[derive(Debug, Deserialize)]
struct SessionEventsQuery {
    after: Option<i64>,
}

/// Query for `GET /api/node-binary`. Both fields are required; axum rejects a
/// missing field before the handler is called.
#[derive(Debug, Deserialize)]
struct NodeBinaryQuery {
    os: String,
    arch: String,
}

#[derive(Debug, Deserialize)]
struct SessionImportRequest {
    node_id: String,
    agent_id: String,
    agent_session_id: String,
    cwd: Option<String>,
}

#[derive(Debug, Serialize)]
struct AgentSessionsView {
    sessions: Vec<AgentSessionView>,
}

#[derive(Debug, Serialize)]
struct AgentSessionView {
    session_id: String,
    cwd: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AgentSessionInfoProjection {
    #[serde(rename = "sessionId")]
    session_id: String,
    cwd: Option<String>,
}

#[derive(Debug, Serialize)]
struct CreatedSessionPayload {
    session_id: String,
    accepted: bool,
}

#[derive(Debug, Serialize)]
struct AcceptedPayload {
    accepted: bool,
}

/// Build the complete HTTP/ingress router with the embedded web bundle.
pub fn router(state: AppState) -> Router {
    router_with_web_source(state, WebSource::embedded())
}

fn router_with_web_source(state: AppState, web: WebSource) -> Router {
    let WebSource { html, asset } = web;
    let resource_state = state.clone();
    let git_state = state.clone();
    let mut router = Router::new()
        .route("/healthz", get(healthz))
        .route("/api/setup", post(setup))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/password", post(change_password))
        .route("/api/me", get(me))
        .route("/api/devices", get(devices))
        .route("/api/devices/{node_id}/name", post(rename_device))
        .route("/api/projects", get(projects).post(create_project))
        .route(
            "/api/projects/{project_id}/tasks",
            get(project_tasks).post(create_task),
        )
        .route("/api/projects/{project_id}/archive", post(archive_project))
        .route("/api/projects/{project_id}/restore", post(restore_project))
        .route(
            "/api/projects/{project_id}/bindings",
            get(project_bindings).post(create_binding),
        )
        .route("/api/tasks/{task_id}", patch(update_task_allow_lists))
        .route("/api/tasks/{task_id}/assign", post(assign_task))
        .route("/api/tasks/{task_id}/retry", post(retry_task))
        .route("/api/tasks/{task_id}/executions", get(task_executions))
        .route("/api/tokens", get(tokens).post(create_token))
        .route("/api/tokens/{token_id}", delete(delete_token))
        .route("/api/agents", get(agents))
        .route("/api/agents/rescan", post(rescan))
        .route(
            "/api/agents/{node_id}/{agent_id}/sessions",
            get(agent_sessions),
        )
        .route("/api/sessions", get(list_sessions).post(create_session))
        .route("/api/sessions/import", post(import_session))
        .route("/api/home", get(home))
        .route(
            "/api/sessions/{session_id}/events",
            get(list_session_events),
        )
        .route("/api/sessions/{session_id}/promote", post(promote_session))
        .route("/api/sessions/{session_id}/demote", post(demote_session))
        .route("/api/sessions/{session_id}/prompt", post(prompt_session))
        .route("/api/sessions/{session_id}/cancel", post(cancel_session))
        .route("/api/sessions/{session_id}/close", post(close_session))
        .route("/api/node-binary", get(node_binary))
        .route("/install.sh", get(install_sh))
        .route("/install.ps1", get(install_ps1));
    for path in WS_PATHS {
        router = router.route(path, get(websocket_or_page));
    }
    router
        .route("/assets/", get(asset_root_handler))
        .route("/assets/{*path}", get(asset_handler))
        // Method-independent fallback: unknown `/api/*` routes must stay API
        // responses (404 JSON) whatever the method, every other path is the
        // SPA entry / WebSocket upgrade.
        .fallback(fallback)
        .merge(profiles::routes(state.clone()))
        .with_state((state, html, asset))
        .merge(resources::routes(resource_state))
        .merge(crate::git::routes().with_state(git_state))
        .layer(DefaultBodyLimit::max(MAX_REQUEST_BODY_BYTES))
        .layer(CookieManagerLayer::new())
}

/// Bind and serve the Hub on an already validated loopback address.
pub async fn serve(addr: SocketAddr, state: AppState) -> Result<(), IngressError> {
    spawn_outbox_worker(state.clone());
    serve_router(addr, router(state)).await
}

/// Start the git outbox worker loop: every
/// [`crate::git::OUTBOX_POLL_SECS`] seconds one pass drains pending rows
/// for every project. Storage lock failures are logged and retried next
/// tick rather than terminating the Hub. The handle is intentionally
/// detached: the worker lives as long as the process does.
fn spawn_outbox_worker(state: AppState) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(crate::git::OUTBOX_POLL_SECS)).await;
            let now = match protocol::now_millis() {
                Ok(now) => now,
                Err(error) => {
                    eprintln!("hub: git outbox worker cannot read clock: {error}");
                    continue;
                }
            };
            let engine = state.git_engine();
            let outcome = {
                let guard = match state.storage_guard() {
                    Ok(guard) => guard,
                    Err(response) => {
                        eprintln!("hub: git outbox worker storage unavailable: {response:?}");
                        continue;
                    }
                };
                // `run_outbox_pass_all` needs `&mut Storage`; the guard's
                // `DerefMut` provides it, so move the guard into a local
                // mutable binding and pass `&mut` of that binding. No raw
                // pointers are involved.
                let mut storage = guard;
                crate::git::run_outbox_pass_all(&mut storage, &engine, now)
            };
            if let Err(error) = outcome {
                eprintln!("hub: git outbox worker pass failed: {error}");
            }
        }
    });
}

fn bind_error(addr: SocketAddr, error: &std::io::Error) -> IngressError {
    IngressError::Bind(format!("cannot bind {addr}: {error}"))
}

fn accept_error(error: std::io::Error) -> IngressError {
    IngressError::Accept(error.to_string())
}

/// Serve an arbitrary router. `AppState::with_external_access` binds the production clock;
/// tests clone the state and inject a failing clock to exercise the serve
/// error path without a privileged listener.
async fn serve_router(addr: SocketAddr, app: Router) -> Result<(), IngressError> {
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|error| bind_error(addr, &error))?;
    axum::serve(listener, app).await.map_err(accept_error)
}

async fn healthz() -> &'static str {
    "ok"
}

/// Serve the Unix installer from the Hub itself; the device never downloads
/// the script (or the binary it fetches) from any external release host.
async fn install_sh() -> Response {
    (
        [(http::header::CONTENT_TYPE, CONTENT_TYPE_PLAIN)],
        INSTALL_SH_SCRIPT,
    )
        .into_response()
}

/// Windows counterpart of [`install_sh`], used by the `irm ... | iex` command.
async fn install_ps1() -> Response {
    (
        [(http::header::CONTENT_TYPE, CONTENT_TYPE_PLAIN)],
        INSTALL_PS1_SCRIPT,
    )
        .into_response()
}

/// Build a readable JSON error for a node-binary request. Every failure shares
/// this body so clients can branch on `err.code` without parsing prose.
fn node_binary_error(
    status: StatusCode,
    code: &'static str,
    detail: impl std::fmt::Display,
) -> Response {
    let body = serde_json::json!({
        "error": code,
        "err": { "code": code, "detail": detail.to_string() },
    })
    .to_string();
    (
        status,
        [(http::header::CONTENT_TYPE, CONTENT_TYPE_JSON)],
        body,
    )
        .into_response()
}

/// Validate before touching the filesystem: exact lowercase whitelist only.
/// `..`, absolute paths, mixed case and unknown values all return 400 here.
/// `None` means the target is accepted; `Some(response)` is the 400 to return.
fn validate_node_binary_target(query: &NodeBinaryQuery) -> Option<Response> {
    if !NODE_BINARY_OSES.contains(&query.os.as_str()) {
        return Some(node_binary_error(
            StatusCode::BAD_REQUEST,
            "invalid_os",
            format!(
                "unsupported os '{}'; allowed: {}",
                query.os,
                NODE_BINARY_OSES.join("|")
            ),
        ));
    }
    if !NODE_BINARY_ARCHES.contains(&query.arch.as_str()) {
        return Some(node_binary_error(
            StatusCode::BAD_REQUEST,
            "invalid_arch",
            format!(
                "unsupported arch '{}'; allowed: {}",
                query.arch,
                NODE_BINARY_ARCHES.join("|")
            ),
        ));
    }
    None
}

/// Relative path inside the configured binaries directory. Reached only after
/// [`validate_node_binary_target`] accepted both components.
fn node_binary_relative_path(query: &NodeBinaryQuery) -> PathBuf {
    let filename = if query.os == "windows" {
        NODE_BINARY_FILENAME_WINDOWS
    } else {
        NODE_BINARY_FILENAME
    };
    PathBuf::from(&query.os).join(&query.arch).join(filename)
}

/// Serve `GET /api/node-binary?os=&arch=`. The Hub only reads its local,
/// configured directory; a missing file is a plain 404, never an external
/// redirect or proxy to a public release.
async fn node_binary(Query(query): Query<NodeBinaryQuery>) -> Response {
    if let Some(response) = validate_node_binary_target(&query) {
        return response;
    }

    let dir = match std::env::var(NODE_BINARIES_DIR_ENV) {
        Ok(dir) => dir,
        Err(error) => {
            return node_binary_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "node_binaries_dir_unset",
                format!("{NODE_BINARIES_DIR_ENV} is not set: {error}"),
            );
        }
    };
    let path = PathBuf::from(dir).join(node_binary_relative_path(&query));

    match tokio::fs::read(&path).await {
        Ok(bytes) => {
            let digest = hex::encode(Sha256::digest(&bytes));
            (
                StatusCode::OK,
                [
                    (http::header::CONTENT_TYPE, CONTENT_TYPE_BINARY),
                    (
                        http::HeaderName::from_static(NODE_UPDATE_SHA256_FROM_HEADER),
                        digest.as_str(),
                    ),
                ],
                bytes,
            )
                .into_response()
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => node_binary_error(
            StatusCode::NOT_FOUND,
            "arch_not_supported",
            format!("no node binary for os={} arch={}", query.os, query.arch),
        ),
        Err(error) => node_binary_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "node_binary_read_failed",
            format!("cannot read {}: {error}", path.display()),
        ),
    }
}

async fn setup(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    headers: HeaderMap,
    cookies: Cookies,
    Json(request): Json<SetupRequest>,
) -> Response {
    let now = now_or_return!(&state);
    let result = auth_result(state.auth.lock(), |auth| {
        auth.setup(&request.token, &request.password, now)
    });
    finish_auth(result, &cookies, request_wants_secure(&headers))
}

async fn login(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    headers: HeaderMap,
    cookies: Cookies,
    Json(request): Json<LoginRequest>,
) -> Response {
    let now = now_or_return!(&state);
    let result = auth_result(state.auth.lock(), |auth| auth.login(&request.password, now));
    finish_auth(result, &cookies, request_wants_secure(&headers))
}

async fn logout(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    headers: HeaderMap,
    cookies: Cookies,
) -> Response {
    // Same shape as `me`: no session cookie means the caller is not signed
    // in, which is a 401 rather than a silent success. The error is built as
    // an `HttpError` so the lock-error branch keeps its boxed type.
    let result = match cookie_value(&cookies) {
        Some(token) => auth_result(state.auth.lock(), |auth| auth.logout(&token)),
        None => Err(Box::new(unauthorized())),
    };
    match result {
        Ok(()) => {
            cookies.remove(session_cookie("", request_wants_secure(&headers)));
            StatusCode::OK.into_response()
        }
        Err(response) => *response,
    }
}

async fn change_password(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    headers: HeaderMap,
    cookies: Cookies,
    Json(request): Json<PasswordRequest>,
) -> Response {
    let now = now_or_return!(&state);
    let result = auth_result(state.auth.lock(), |auth| {
        auth.change_password(&request.current_password, &request.new_password, now)
    });
    finish_auth(result, &cookies, request_wants_secure(&headers))
}

fn finish_auth(
    result: Result<Option<String>, HttpError>,
    cookies: &Cookies,
    secure: bool,
) -> Response {
    match result {
        Ok(Some(token)) => {
            add_session_cookie(cookies, &token, secure);
            StatusCode::OK.into_response()
        }
        Ok(None) => unauthorized(),
        Err(response) => *response,
    }
}

/// Preamble shared by every authenticated read: a missing cookie, an unknown
/// or expired token and a poisoned auth lock each map to one fixed response,
/// so `me` and `devices` cannot drift apart.
pub(crate) fn require_session(
    state: &AppState,
    cookies: &Cookies,
    now: i64,
) -> Result<(), HttpError> {
    let Some(token) = cookie_value(cookies) else {
        return Err(Box::new(unauthorized()));
    };
    match auth_result(state.auth.lock(), |auth| auth.validate(&token, now))? {
        true => Ok(()),
        false => Err(Box::new(unauthorized())),
    }
}

async fn me(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    cookies: Cookies,
) -> Response {
    let now = now_or_return!(&state);
    // The lock is taken before the cookie is looked at, so a poisoned mutex
    // is a 500 even for an anonymous caller. Checking the cookie first would
    // let a lock error surface as a plain 401 without the initialization hint,
    // which is exactly what a brand-new hub answers.
    let initialized = match state.auth.lock() {
        Ok(auth) => auth.is_initialized(),
        Err(error) => return *lock_error(error),
    };
    match require_session(&state, &cookies, now) {
        Ok(()) => Json(MePayload {
            external_access: state.external_access,
        })
        .into_response(),
        Err(response) => anonymous_me(*response, initialized, state.external_access),
    }
}

/// Body shared by authenticated and anonymous `/api/me` answers so the web
/// client can warn about plaintext external access on every probe result.
#[derive(Serialize)]
struct MePayload {
    external_access: bool,
}

/// Answer an unauthenticated `/api/me`. The 401 status is unchanged; a hub
/// that already has a password additionally advertises that fact so a cold
/// browser opens the login panel instead of first-time setup. `initialized`
/// comes from the lock `me` already probed, so the hint can never be guessed
/// from a cookie and a lock error is always a 500 that never reaches here.
fn anonymous_me(response: Response, initialized: bool, external_access: bool) -> Response {
    let mut answer = Json(MePayload { external_access }).into_response();
    *answer.status_mut() = response.status();
    if initialized {
        answer.headers_mut().insert(
            http::HeaderName::from_static(INITIALIZED_HEADER),
            http::HeaderValue::from_static(INITIALIZED_HEADER_VALUE),
        );
    }
    answer
}

async fn devices(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    cookies: Cookies,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let result = with_storage(
        state.storage.lock(),
        |storage| storage.list_devices(),
        storage_error,
    );
    match result {
        Ok(devices) => Json(DeviceListPayload {
            devices: devices
                .into_iter()
                .map(|device| {
                    let (node_version, update_phase) = device_update_meta(&device.meta_json);
                    let (load_avg, memory_free_ratio, cpu_usage) =
                        device_load_meta(&device.meta_json);
                    DevicePayload {
                        status: device_status(&device, now).to_string(),
                        node_id: device.node_id,
                        fingerprint: device.fingerprint,
                        display_name: device.display_name,
                        node_version,
                        update_phase,
                        load_avg,
                        memory_free_ratio,
                        cpu_usage,
                        last_heartbeat: device.last_heartbeat,
                        created_at: device.created_at,
                    }
                })
                .collect::<Vec<_>>(),
        })
        .into_response(),
        Err(response) => *response,
    }
}

/// List every project. Archiving is non-destructive, so historical rows stay
/// visible here and the UI can render them without a second endpoint.
async fn projects(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    cookies: Cookies,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    match with_storage(
        state.storage.lock(),
        |storage| storage.list_projects(),
        storage_error,
    ) {
        Ok(rows) => Json(ProjectListPayload {
            projects: rows.into_iter().map(project_payload).collect(),
        })
        .into_response(),
        Err(response) => *response,
    }
}

/// Create one project. Only the two fields exposed by the setup form are
/// accepted; status and timestamps are owned by the Hub.
async fn create_project(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    cookies: Cookies,
    Json(request): Json<ProjectRequest>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    if request.name.trim().is_empty() {
        return json_error(StatusCode::BAD_REQUEST, TASK_NAME_REQUIRED);
    }
    let project = Project {
        project_id: stage1_id("project", now),
        name: request.name.trim().to_owned(),
        has_code: request.has_code.unwrap_or(false),
        status: protocol::vocabulary::PROJECT_STATUS_ACTIVE.to_owned(),
        created_at: now,
        archived_at: None,
    };
    let payload = project_payload(project.clone());
    match with_storage(
        state.storage.lock(),
        |storage| storage.insert_project(&project),
        storage_error,
    ) {
        Ok(()) => {
            // has_code=1 建项目即自动建裸仓（pending 行在 insert_project 时
            // 已落，storage_path 为空）；建仓失败不回滚项目，pending 行会由
            // POST /repo（git::create_repo_impl）或后续重试补齐真实路径。
            if project.has_code {
                if let Err(response) =
                    crate::git::create_repo_impl(&state, &project.project_id, None, now)
                {
                    return *response;
                }
            }
            (StatusCode::CREATED, Json(payload)).into_response()
        }
        Err(response) => *response,
    }
}

/// List tasks belonging to one project, including completed tasks. A missing
/// project is a 404 rather than an empty list so a wrong id is never mistaken
/// for "no work yet".
async fn project_tasks(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    Path(project_id): Path<String>,
    cookies: Cookies,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let result = with_storage(
        state.storage.lock(),
        |storage| {
            if storage.get_project(&project_id)?.is_none() {
                return Ok(None);
            }
            storage
                .list_sessions_by_state(&[
                    protocol::vocabulary::TASK_STATE_PENDING,
                    protocol::vocabulary::TASK_STATE_QUEUED,
                    protocol::vocabulary::TASK_STATE_RUNNING,
                    protocol::vocabulary::TASK_STATE_REVIEW,
                    protocol::vocabulary::TASK_STATE_DONE,
                    protocol::vocabulary::TASK_STATE_FAILED,
                ])
                .map(|sessions| {
                    Some(
                        sessions
                            .into_iter()
                            .filter(|session| {
                                session.project_id.as_deref() == Some(project_id.as_str())
                            })
                            .collect::<Vec<_>>(),
                    )
                })
        },
        storage_error,
    );
    match result {
        Ok(Some(tasks)) => Json(TaskListPayload {
            tasks: tasks.into_iter().map(task_payload).collect(),
        })
        .into_response(),
        Ok(None) => json_error(StatusCode::NOT_FOUND, PROJECT_NOT_FOUND),
        Err(response) => *response,
    }
}

/// Create a task inside an active project. `done_when_criteria` is the
/// machine-checkable track; when it is absent or blank the human-acceptance
/// track is enabled automatically while `done_when_description` stays
/// mandatory for both tracks.
async fn create_task(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    Path(project_id): Path<String>,
    cookies: Cookies,
    Json(request): Json<TaskRequest>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    if request.title.trim().is_empty() {
        return json_error(StatusCode::BAD_REQUEST, TASK_TITLE_REQUIRED);
    }
    if request.prompt.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, TASK_PROMPT_REQUIRED);
    }
    if request.done_when_description.trim().is_empty() {
        return json_error(StatusCode::BAD_REQUEST, TASK_DONE_WHEN_REQUIRED);
    }
    let needs_human_acceptance = request
        .done_when_criteria
        .as_deref()
        .is_none_or(|criteria| criteria.trim().is_empty());
    let task_id = stage1_id("task", now);
    let allowed_node_ids_json = string_list_json(request.allowed_node_ids);
    let allowed_agent_ids_json = string_list_json(request.allowed_agent_ids);
    let session = Session {
        session_id: task_id.clone(),
        node_id: String::new(),
        agent_id: String::new(),
        origin: "fd_created".to_owned(),
        title: Some(request.title.trim().to_owned()),
        cwd: String::new(),
        state: Some(protocol::vocabulary::TASK_STATE_PENDING.to_owned()),
        created_at: now,
        last_seq: 0,
        project_id: Some(project_id.clone()),
        prompt: Some(request.prompt.clone()),
        done_when_criteria: request.done_when_criteria.clone(),
        done_when_description: Some(request.done_when_description.clone()),
        needs_human_acceptance,
        failure_reason: None,
        allowed_node_ids_json: Some(allowed_node_ids_json.clone()),
        allowed_agent_ids_json: Some(allowed_agent_ids_json.clone()),
        profile_id: None,
        current_execution_id: None,
        updated_at: Some(now),
    };
    let payload = task_payload(session.clone());
    let result = with_storage(
        state.storage.lock(),
        |storage| match storage.get_project(&project_id)? {
            None => Ok(Err(())),
            Some(project) if project.status == protocol::vocabulary::PROJECT_STATUS_ARCHIVED => {
                Ok(Err(()))
            }
            Some(project)
                if protocol::vocabulary::ProjectStatus::from_wire(&project.status).is_none() =>
            {
                Ok(Err(()))
            }
            Some(_) => storage.create_session(&session).map(Ok),
        },
        storage_error,
    );
    match result {
        Ok(Ok(())) => (StatusCode::CREATED, Json(payload)).into_response(),
        Ok(Err(())) => {
            let project = http_try!(with_storage(
                state.storage.lock(),
                |storage| storage.get_project(&project_id),
                storage_error,
            ));
            match project {
                None => json_error(StatusCode::NOT_FOUND, PROJECT_NOT_FOUND),
                Some(project)
                    if protocol::vocabulary::ProjectStatus::from_wire(&project.status)
                        .is_none() =>
                {
                    json_error(StatusCode::CONFLICT, STAGE1_STATUS_INVALID)
                }
                Some(_) => json_error(StatusCode::CONFLICT, PROJECT_ARCHIVED),
            }
        }
        Err(response) => *response,
    }
}

/// Archive a project without deleting any row. The transition is terminal:
/// an archived project stays readable until restored via `restore_project`.
async fn archive_project(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    Path(project_id): Path<String>,
    cookies: Cookies,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let result = with_storage(
        state.storage.lock(),
        |storage| match storage.get_project(&project_id)? {
            None => Ok(None),
            Some(project) if project.status == protocol::vocabulary::PROJECT_STATUS_ARCHIVED => {
                Ok(Some(None))
            }
            Some(project)
                if protocol::vocabulary::ProjectStatus::from_wire(&project.status).is_none() =>
            {
                Ok(Some(Some(None)))
            }
            Some(project) => {
                storage.archive_project(&project_id, now)?;
                Ok(Some(Some(Some(project.has_code))))
            }
        },
        storage_error,
    );
    match result {
        Ok(Some(Some(Some(has_code)))) => Json(ProjectPayload {
            project_id,
            name: String::new(),
            has_code,
            status: protocol::vocabulary::PROJECT_STATUS_ARCHIVED.to_owned(),
            created_at: now,
            archived_at: Some(now),
        })
        .into_response(),
        Ok(Some(Some(None))) => json_error(StatusCode::CONFLICT, STAGE1_STATUS_INVALID),
        Ok(Some(None)) => json_error(StatusCode::CONFLICT, ARCHIVE_CONFLICT),
        Ok(None) => json_error(StatusCode::NOT_FOUND, PROJECT_NOT_FOUND),
        Err(response) => *response,
    }
}

/// Restore an archived project back to active. Mirrors `archive_project`:
/// a missing project is 404, a non-archived project is a 409 conflict, and a
/// malformed stored status is a 409 status error. The payload carries the
/// project's real name/created_at, read before the transition.
async fn restore_project(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    Path(project_id): Path<String>,
    cookies: Cookies,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let result = with_storage(
        state.storage.lock(),
        |storage| match storage.get_project(&project_id)? {
            None => Ok(None),
            Some(project)
                if protocol::vocabulary::ProjectStatus::from_wire(&project.status).is_none() =>
            {
                Ok(Some(Some(None)))
            }
            Some(project) if project.status != protocol::vocabulary::PROJECT_STATUS_ARCHIVED => {
                Ok(Some(None))
            }
            Some(project) => {
                storage.restore_project(&project_id, now)?;
                Ok(Some(Some(Some(project_payload(project)))))
            }
        },
        storage_error,
    );
    match result {
        Ok(Some(Some(Some(payload)))) => {
            let mut payload = payload;
            payload.status = protocol::vocabulary::PROJECT_STATUS_ACTIVE.to_owned();
            payload.archived_at = None;
            Json(payload).into_response()
        }
        Ok(Some(Some(None))) => json_error(StatusCode::CONFLICT, STAGE1_STATUS_INVALID),
        Ok(Some(None)) => json_error(StatusCode::CONFLICT, RESTORE_CONFLICT),
        Ok(None) => json_error(StatusCode::NOT_FOUND, PROJECT_NOT_FOUND),
        Err(response) => *response,
    }
}

/// List the fixed `(project, node)` roots. The project is resolved through the
/// same active-project gate as task creation, so archived or malformed projects
/// cannot expose configuration through a secondary route.
async fn project_bindings(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    Path(project_id): Path<String>,
    cookies: Cookies,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    if let Err(response) = active_project(&state, &project_id) {
        return *response;
    }
    let result = with_storage(
        state.storage.lock(),
        |storage| storage.list_bindings(&project_id),
        storage_error,
    );
    match result {
        Ok(bindings) => Json(BindingListPayload {
            bindings: bindings.into_iter().map(binding_payload).collect(),
        })
        .into_response(),
        Err(response) => *response,
    }
}

/// Bind an online device to one immutable root for this project. A repeated
/// request with the same root is idempotent; a different root is rejected
/// instead of moving an existing worktree base under running tasks.
async fn create_binding(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    Path(project_id): Path<String>,
    cookies: Cookies,
    Json(request): Json<BindingRequest>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    if let Err(response) = active_project(&state, &project_id) {
        return *response;
    }
    let node_id = request.node_id.trim();
    if node_id.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, BINDING_NODE_REQUIRED);
    }
    let root_path = request.root_path.trim();
    if root_path.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, BINDING_ROOT_REQUIRED);
    }
    http_try!(visible_device(&state, now, node_id));
    let result = with_storage(
        state.storage.lock(),
        |storage| match storage.get_binding(&project_id, node_id)? {
            Some(existing) if existing.cwd == root_path => Ok(BindingWrite::Unchanged(existing)),
            Some(_) => Ok(BindingWrite::Conflict),
            None => {
                let binding = Binding {
                    binding_id: stage1_id("binding", now),
                    project_id: project_id.clone(),
                    node_id: node_id.to_owned(),
                    cwd: root_path.to_owned(),
                    created_at: now,
                };
                storage.insert_binding(&binding)?;
                Ok(BindingWrite::Created(binding))
            }
        },
        storage_error,
    );
    match result {
        Ok(BindingWrite::Created(binding)) => Json(binding_payload(binding)).into_response(),
        Ok(BindingWrite::Unchanged(binding)) => Json(binding_payload(binding)).into_response(),
        Ok(BindingWrite::Conflict) => json_error(StatusCode::CONFLICT, BINDING_CONFLICT),
        Err(response) => *response,
    }
}

/// Find a schedulable session-backed task. A session with SQL NULL state is a
/// conversation and never becomes a schedulable task id.
fn load_task(storage: &Storage, task_id: &str) -> Result<Option<Session>, StorageError> {
    Ok(storage
        .get_session(task_id)?
        .filter(|session| session.state.is_some()))
}

fn require_task_project_id(task: &Session) -> Result<String, HttpError> {
    task.project_id
        .clone()
        .ok_or_else(|| Box::new(json_error(StatusCode::CONFLICT, PROJECT_MISSING)))
}

/// Outcome of a pending-task allow-list update, kept distinct so the handler
/// maps each storage state to its HTTP status instead of guessing.
enum TaskAllowListOutcome {
    Updated(Box<Session>),
    NotFound,
    NotPending,
}

/// Replace a pending task's device/agent allow-lists. Only a `pending` task
/// may be retargeted: once assigned (queued/running/review/done/failed) the
/// placement is fixed, so any other state is a 409. An absent field leaves
/// that list untouched; an explicit empty array clears it to `"[]"` (the
/// scheduler will then refuse the task with `NODE_ALLOWLIST_EMPTY`, exactly
/// as a task created with an empty list behaves).
async fn update_task_allow_lists(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    Path(task_id): Path<String>,
    cookies: Cookies,
    Json(request): Json<TaskAllowListUpdate>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let result = with_storage(
        state.storage.lock(),
        |storage| -> Result<TaskAllowListOutcome, StorageError> {
            let Some(mut task) = load_task(storage, &task_id)? else {
                return Ok(TaskAllowListOutcome::NotFound);
            };
            if task.state.as_deref() != Some(protocol::vocabulary::TASK_STATE_PENDING) {
                return Ok(TaskAllowListOutcome::NotPending);
            }
            if let Some(node_ids) = request.allowed_node_ids {
                task.allowed_node_ids_json = Some(string_list_json(node_ids));
            }
            if let Some(agent_ids) = request.allowed_agent_ids {
                task.allowed_agent_ids_json = Some(string_list_json(agent_ids));
            }
            task.updated_at = Some(now);
            if !storage.update_session(&task)? {
                return Ok(TaskAllowListOutcome::NotFound);
            }
            Ok(TaskAllowListOutcome::Updated(Box::new(task)))
        },
        storage_error,
    );
    match result {
        Ok(TaskAllowListOutcome::Updated(task)) => Json(task_payload(*task)).into_response(),
        Ok(TaskAllowListOutcome::NotFound) => json_error(StatusCode::NOT_FOUND, TASK_NOT_FOUND),
        Ok(TaskAllowListOutcome::NotPending) => {
            json_error(StatusCode::CONFLICT, TASK_STATE_INVALID)
        }
        Err(response) => *response,
    }
}

/// Queue one pending task on the first whitelist candidate and notify that
/// node over its live socket. The execution is written before the frame is
/// sent; if the send fails the row is removed so no phantom work remains.
async fn assign_task(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    Path(task_id): Path<String>,
    cookies: Cookies,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let task = match http_try!(with_storage(
        state.storage.lock(),
        |storage| load_task(storage, &task_id),
        storage_error,
    )) {
        Some(task) => task,
        None => return json_error(StatusCode::NOT_FOUND, TASK_NOT_FOUND),
    };
    if task.state.as_deref() != Some(protocol::vocabulary::TASK_STATE_PENDING) {
        return json_error(StatusCode::CONFLICT, TASK_STATE_INVALID);
    }
    let project_id = http_try!(require_task_project_id(&task));
    let candidate = http_try!(with_storage(
        state.storage.lock(),
        |storage| scheduling_candidates(storage, &task, now),
        |error| error,
    ));
    let node_id = candidate.node_id.clone();
    let binding = candidate.binding.clone();
    let sender = match state.live_txs.lock().map_err(lock_error) {
        Ok(guard) => match guard.get(&node_id).cloned() {
            Some(sender) => sender,
            None => return json_error(StatusCode::CONFLICT, NODE_OFFLINE),
        },
        Err(response) => return *response,
    };
    let execution = Execution {
        execution_id: stage1_id("execution", now),
        task_id: task.session_id.clone(),
        project_id: project_id.clone(),
        node_id: node_id.clone(),
        agent_id: candidate.agent_id.clone(),
        state: protocol::vocabulary::EXECUTION_STATE_QUEUED.to_owned(),
        reason: None,
        output_json: None,
        created_at: now,
        started_at: None,
        finished_at: None,
    };
    let frame = http_try!(with_storage(
        state.storage.lock(),
        |storage| -> Result<String, HttpError> {
            let frame = encode_task_assign(storage, &state.git, &task, &binding, &execution)?;
            storage
                .insert_execution(&execution)
                .map_err(storage_error)?;
            Ok(frame)
        },
        |error| error,
    ));
    if sender.send(frame).is_err() {
        http_try!(with_storage(
            state.storage.lock(),
            |storage| storage.delete_execution(&execution.execution_id),
            storage_error,
        ));
        return json_error(StatusCode::CONFLICT, NODE_OFFLINE);
    }
    http_try!(with_storage(
        state.storage.lock(),
        |storage| {
            storage
                .update_session_state(&task.session_id, protocol::vocabulary::TASK_STATE_QUEUED)
                .map(|_| ())
        },
        storage_error,
    ));
    Json(AssignmentPayload {
        execution_id: execution.execution_id,
    })
    .into_response()
}

/// Requeue a failed task only when the new placement differs from the last
/// attempt in device, agent or workspace root. The execution is written before
/// the frame is sent and removed again if the node cannot receive it.
async fn retry_task(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    Path(task_id): Path<String>,
    cookies: Cookies,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let task = match http_try!(with_storage(
        state.storage.lock(),
        |storage| load_task(storage, &task_id),
        storage_error,
    )) {
        Some(task) => task,
        None => return json_error(StatusCode::NOT_FOUND, TASK_NOT_FOUND),
    };
    if task.state.as_deref() != Some(protocol::vocabulary::TASK_STATE_FAILED) {
        return json_error(StatusCode::CONFLICT, TASK_RETRY_REQUIRES_FAILED);
    }
    let project_id = http_try!(require_task_project_id(&task));
    let (candidate, previous) = http_try!(with_storage(
        state.storage.lock(),
        |storage| -> Result<_, HttpError> {
            let executions = storage
                .list_executions(&task.session_id)
                .map_err(storage_error)?;
            let candidate = scheduling_candidates(storage, &task, now)?;
            let previous = executions.last().map(|execution| {
                (
                    execution.node_id.clone(),
                    execution.agent_id.clone(),
                    storage
                        .get_binding(&project_id, &execution.node_id)
                        .ok()
                        .flatten()
                        .map(|binding| binding.cwd)
                        .unwrap_or_default(),
                )
            });
            Ok((candidate, previous))
        },
        |error| error,
    ));
    let Some(previous) = previous else {
        return json_error(StatusCode::CONFLICT, RETRY_HISTORY_MISSING);
    };
    let next = (
        candidate.node_id.as_str(),
        candidate.agent_id.as_str(),
        candidate.worktree_start.as_str(),
    );
    if !scheduling::retry_is_distinct(
        (
            previous.0.as_str(),
            previous.1.as_str(),
            previous.2.as_str(),
        ),
        next,
    ) {
        return json_error(StatusCode::CONFLICT, RETRY_UNCHANGED);
    }
    let sender = match state.live_txs.lock().map_err(lock_error) {
        Ok(guard) => match guard.get(&candidate.node_id).cloned() {
            Some(sender) => sender,
            None => return json_error(StatusCode::CONFLICT, NODE_OFFLINE),
        },
        Err(response) => return *response,
    };
    let execution = Execution {
        execution_id: stage1_id("execution", now),
        task_id: task.session_id.clone(),
        project_id: project_id.clone(),
        node_id: candidate.node_id.clone(),
        agent_id: candidate.agent_id.clone(),
        state: protocol::vocabulary::EXECUTION_STATE_QUEUED.to_owned(),
        reason: None,
        output_json: None,
        created_at: now,
        started_at: None,
        finished_at: None,
    };
    let binding = candidate.binding.clone();
    let frame = http_try!(with_storage(
        state.storage.lock(),
        |storage| -> Result<String, HttpError> {
            let frame = encode_task_assign(storage, &state.git, &task, &binding, &execution)?;
            storage
                .insert_execution(&execution)
                .map_err(storage_error)?;
            Ok(frame)
        },
        |error| error,
    ));
    if sender.send(frame).is_err() {
        http_try!(with_storage(
            state.storage.lock(),
            |storage| storage.delete_execution(&execution.execution_id),
            storage_error,
        ));
        return json_error(StatusCode::CONFLICT, NODE_OFFLINE);
    }
    http_try!(with_storage(
        state.storage.lock(),
        |storage| { storage.requeue_failed_session(&task.session_id).map(|_| ()) },
        storage_error,
    ));
    Json(AssignmentPayload {
        execution_id: execution.execution_id,
    })
    .into_response()
}

/// Read a task's execution history. The task lookup is ownership-safe: a
/// client cannot reach another project's tasks by guessing an id.
async fn task_executions(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    Path(task_id): Path<String>,
    cookies: Cookies,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let task = match http_try!(with_storage(
        state.storage.lock(),
        |storage| load_task(storage, &task_id),
        storage_error,
    )) {
        Some(task) => task,
        None => return json_error(StatusCode::NOT_FOUND, TASK_NOT_FOUND),
    };
    match with_storage(
        state.storage.lock(),
        |storage| storage.list_executions(&task.session_id),
        storage_error,
    ) {
        Ok(rows) => Json(ExecutionListPayload {
            executions: rows.into_iter().map(execution_payload).collect(),
        })
        .into_response(),
        Err(response) => *response,
    }
}

fn stage1_id(kind: &str, now: i64) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("{STAGE1_ID_PREFIX}-{kind}-{now}-{nanos}")
}

fn project_payload(project: Project) -> ProjectPayload {
    ProjectPayload {
        project_id: project.project_id,
        name: project.name,
        has_code: project.has_code,
        status: project.status,
        created_at: project.created_at,
        archived_at: project.archived_at,
    }
}

fn binding_payload(binding: Binding) -> BindingPayload {
    BindingPayload {
        binding_id: binding.binding_id,
        project_id: binding.project_id,
        node_id: binding.node_id,
        root_path: binding.cwd,
        created_at: binding.created_at,
    }
}

/// Resolve a project through the one active-status gate shared by all stage-1
/// writes. Unknown, archived and malformed rows get distinct, stable errors.
fn active_project(state: &AppState, project_id: &str) -> Result<Project, HttpError> {
    let project = with_storage(
        state.storage.lock(),
        |storage| storage.get_project(project_id),
        storage_error,
    )?;
    match project {
        None => Err(Box::new(json_error(
            StatusCode::NOT_FOUND,
            PROJECT_NOT_FOUND,
        ))),
        Some(project) if project.status == protocol::vocabulary::PROJECT_STATUS_ARCHIVED => {
            Err(Box::new(json_error(StatusCode::CONFLICT, PROJECT_ARCHIVED)))
        }
        Some(project)
            if protocol::vocabulary::ProjectStatus::from_wire(&project.status).is_none() =>
        {
            Err(Box::new(json_error(
                StatusCode::CONFLICT,
                STAGE1_STATUS_INVALID,
            )))
        }
        Some(project) => Ok(project),
    }
}

/// Verify a binding target from storage, never from the request alone. This
/// mirrors the devices list: the node must exist and have a recent heartbeat.
fn visible_device(state: &AppState, now: i64, node_id: &str) -> Result<(), HttpError> {
    let devices = with_storage(
        state.storage.lock(),
        |storage| storage.list_devices(),
        storage_error,
    )?;
    match devices.into_iter().find(|device| device.node_id == node_id) {
        Some(device) if device_status(&device, now) == storage::DEVICE_STATUS_ONLINE => Ok(()),
        Some(_) => Err(Box::new(json_error(
            StatusCode::CONFLICT,
            BINDING_NODE_OFFLINE,
        ))),
        None => Err(Box::new(json_error(
            StatusCode::NOT_FOUND,
            BINDING_NODE_NOT_FOUND,
        ))),
    }
}

/// Shared Option-fallback projection for task-shaped payloads: the single
/// place Session Option fields become display strings, so task_payload and
/// home_task_view cannot drift apart (4a F1).
struct TaskCore {
    project_id: String,
    title: String,
    prompt: String,
    done_when_description: String,
    needs_human_acceptance: bool,
    state: String,
    updated_at: i64,
}

fn task_core(session: &Session) -> TaskCore {
    TaskCore {
        project_id: session.project_id.clone().unwrap_or_default(),
        title: session.title.clone().unwrap_or_default(),
        prompt: session.prompt.clone().unwrap_or_default(),
        done_when_description: session.done_when_description.clone().unwrap_or_default(),
        needs_human_acceptance: session.needs_human_acceptance,
        state: session.state.clone().unwrap_or_default(),
        updated_at: session.updated_at.unwrap_or(session.created_at),
    }
}

fn task_payload(session: Session) -> TaskPayload {
    let core = task_core(&session);
    TaskPayload {
        task_id: session.session_id,
        project_id: core.project_id,
        title: core.title,
        prompt: core.prompt,
        done_when_criteria: session.done_when_criteria,
        done_when_description: core.done_when_description,
        allowed_node_ids_json: session.allowed_node_ids_json.unwrap_or_default(),
        allowed_agent_ids_json: session.allowed_agent_ids_json.unwrap_or_default(),
        needs_human_acceptance: core.needs_human_acceptance,
        state: core.state,
        failure_reason: session.failure_reason,
        created_at: session.created_at,
        updated_at: core.updated_at,
    }
}

fn execution_payload(execution: Execution) -> ExecutionPayload {
    ExecutionPayload {
        execution_id: execution.execution_id,
        task_id: execution.task_id,
        project_id: execution.project_id,
        node_id: execution.node_id,
        agent_id: execution.agent_id,
        state: execution.state,
        reason: execution.reason,
        output_json: execution.output_json,
        created_at: execution.created_at,
        started_at: execution.started_at,
        finished_at: execution.finished_at,
    }
}

/// Serialize an allow-list without a fallible conversion: every request value
/// is already a `String`, so `Value::to_string` cannot fail.
fn string_list_json(values: Vec<String>) -> String {
    serde_json::Value::Array(values.into_iter().map(serde_json::Value::String).collect())
        .to_string()
}

fn schedule_error(error: scheduling::ScheduleError) -> HttpError {
    match error {
        scheduling::ScheduleError::NoCandidate { reasons } => {
            Box::new(json_error(StatusCode::CONFLICT, &reasons.join("；")))
        }
    }
}

/// Build a point-in-time view of devices and their agent scans. Grouping scans
/// by node keeps the scheduling filter pure and prevents one device's scan from
/// satisfying another device's capability check.
fn scheduling_candidates(
    storage: &Storage,
    task: &Session,
    now: i64,
) -> Result<scheduling::Candidate, HttpError> {
    let devices = storage.list_devices().map_err(storage_error)?;
    let scans = storage.list_agent_scans().map_err(storage_error)?;
    let project_id = require_task_project_id(task)?;
    let bindings = storage.list_bindings(&project_id).map_err(storage_error)?;
    let snapshots = devices
        .into_iter()
        .map(|device| {
            let agent_scans = scans
                .iter()
                .filter(|scan| scan.node_id == device.node_id)
                .cloned()
                .collect();
            scheduling::DeviceSnapshot {
                device,
                agent_scans,
            }
        })
        .collect::<Vec<_>>();
    let candidates =
        scheduling::filter_candidates(task, &snapshots, &bindings, now).map_err(schedule_error)?;
    scheduling::first_candidate(candidates).map_err(schedule_error)
}

/// Expanded environment-profile payload carried on a task dispatch. Empty
/// when the session selected no profile; a referenced-but-failing profile
/// is an error and the caller must not dispatch.
struct ProfileExpansion {
    profile_id: Option<String>,
    credentials: Vec<protocol::TaskCredential>,
    skills: Vec<protocol::TaskSkill>,
    mcps: Vec<protocol::TaskMcp>,
    pre_actions_json: Option<String>,
}

fn profile_not_found() -> HttpError {
    Box::new(json_error(StatusCode::CONFLICT, "环境档不存在"))
}

fn skill_content_error(skill_id: &str) -> HttpError {
    Box::new(json_error(
        StatusCode::CONFLICT,
        &format!("环境档技能 {skill_id} 缺少文件内容"),
    ))
}

/// Expand the profile referenced by `session` (if any) into dispatch payload:
/// credentials are read from the Hub-local secret files and travel only in
/// the in-memory frame; skill files accept both the new `{path, content}`
/// object form and the legacy plain-string array (legacy entries carry no
/// content and fail loudly instead of materializing empty files).
fn expand_session_profile(
    storage: &Storage,
    session: &Session,
) -> Result<ProfileExpansion, HttpError> {
    let Some(profile_id) = profiles::session_profile_id(session) else {
        return Ok(ProfileExpansion {
            profile_id: None,
            credentials: Vec::new(),
            skills: Vec::new(),
            mcps: Vec::new(),
            pre_actions_json: None,
        });
    };
    let profile = storage
        .get_env_profile(&profile_id)
        .map_err(storage_error)?
        .ok_or_else(profile_not_found)?;
    let mut credential_ids: Vec<String> = Vec::new();
    let mut push_credential = |id: &Option<String>| {
        if let Some(id) = id {
            if !credential_ids.contains(id) {
                credential_ids.push(id.clone());
            }
        }
    };
    let providers = storage.list_providers().map_err(storage_error)?;
    if let Some(provider_id) = profile.provider_id.as_deref() {
        let provider = providers
            .iter()
            .find(|row| row.provider_id == provider_id)
            .ok_or_else(profile_not_found)?;
        push_credential(&provider.credential_id);
    }
    let configs = storage.list_configs().map_err(storage_error)?;
    if let Some(config_id) = profile.config_id.as_deref() {
        let config = configs
            .iter()
            .find(|row| row.config_id == config_id)
            .ok_or_else(profile_not_found)?;
        push_credential(&config.credential_id);
    }
    let all_skills = storage.list_skills().map_err(storage_error)?;
    let mut skills: Vec<protocol::TaskSkill> = Vec::new();
    for link in storage
        .list_env_profile_skills(&profile_id)
        .map_err(storage_error)?
    {
        let skill = all_skills
            .iter()
            .find(|row| row.skill_id == link.skill_id)
            .ok_or_else(profile_not_found)?;
        push_credential(&skill.credential_id);
        let files: serde_json::Value = serde_json::from_str(&skill.files_json)
            .map_err(|_| skill_content_error(&skill.skill_id))?;
        let entries = files
            .as_array()
            .ok_or_else(|| skill_content_error(&skill.skill_id))?;
        for entry in entries {
            if entry.as_str().is_some() {
                return Err(skill_content_error(&skill.skill_id));
            }
            let path = entry
                .get("path")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| skill_content_error(&skill.skill_id))?;
            let content = entry
                .get("content")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| skill_content_error(&skill.skill_id))?;
            skills.push(protocol::TaskSkill {
                skill_id: skill.skill_id.clone(),
                path: path.to_owned(),
                content: content.to_owned(),
            });
        }
    }
    let all_mcps = storage.list_mcps().map_err(storage_error)?;
    let mut mcps: Vec<protocol::TaskMcp> = Vec::new();
    for link in storage
        .list_env_profile_mcps(&profile_id)
        .map_err(storage_error)?
    {
        let mcp = all_mcps
            .iter()
            .find(|row| row.mcp_id == link.mcp_id)
            .ok_or_else(profile_not_found)?;
        push_credential(&mcp.credential_id);
        mcps.push(protocol::TaskMcp {
            mcp_id: mcp.mcp_id.clone(),
            name: mcp.name.clone(),
            transport: mcp.transport.clone(),
            command: mcp.command.clone(),
            args_json: mcp.args_json.clone(),
            url: mcp.url.clone(),
            env_json: mcp.env_json.clone(),
        });
    }
    let mut credentials: Vec<protocol::TaskCredential> = Vec::new();
    for credential_id in credential_ids {
        let secret = resources::read_secret(&credential_id)?;
        credentials.push(protocol::TaskCredential {
            credential_id,
            secret,
        });
    }
    Ok(ProfileExpansion {
        profile_id: Some(profile_id),
        credentials,
        skills,
        mcps,
        pre_actions_json: profile.pre_actions_json,
    })
}

/// Resolve the dispatch baseline for one task execution. For a code
/// project the entry is recorded (branch `fd/<project>/<session>`, base =
/// current default-branch head) before the frame is sent; a non-code
/// project (or a code project without a repo yet) yields `None` and no
/// branch row, exactly like the pre-code dispatch path. The head is read
/// through the shared git engine; the recorded row is reused on retry so
/// the node bundles against the same base.
fn resolve_dispatch_baseline(
    storage: &Storage,
    engine: &crate::git::GitEngine,
    project_id: &str,
    task_id: &str,
) -> Result<Option<(String, String)>, HttpError> {
    let Some(project) = storage.get_project(project_id).map_err(storage_error)? else {
        return Ok(None);
    };
    if !project.has_code {
        return Ok(None);
    }
    let Some(repo) = storage
        .get_project_repo(project_id)
        .map_err(storage_error)?
    else {
        return Ok(None);
    };
    if repo.storage_path.is_empty() {
        return Ok(None);
    }
    if let Some(existing) = storage.get_task_branch(task_id).map_err(storage_error)? {
        return Ok(Some((existing.base_sha, existing.branch_name)));
    }
    // First dispatch for this task: record the branch at the current
    // default-branch head, read through the shared git engine.
    let head = engine
        .default_branch_head(&repo.storage_path, &repo.default_branch)
        .map_err(|error| {
            Box::new(json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("cannot read repository head: {error}"),
            ))
        })?;
    let Some(base_sha) = head else {
        return Ok(None);
    };
    let branch_name = format!("fd/{project_id}/{task_id}");
    crate::git::record_task_branch(storage, task_id, project_id, &branch_name, &base_sha)
        .map_err(storage_error)?;
    Ok(Some((base_sha, branch_name)))
}

fn encode_task_assign(
    storage: &Storage,
    engine: &crate::git::GitEngine,
    task: &Session,
    binding: &Binding,
    execution: &Execution,
) -> Result<String, HttpError> {
    let task_id = task.session_id.clone();
    let project_id = require_task_project_id(task)?;
    let prompt = task
        .prompt
        .clone()
        .ok_or_else(|| Box::new(json_error(StatusCode::CONFLICT, TASK_PROMPT_MISSING)))?;
    let done_when_description = task
        .done_when_description
        .clone()
        .ok_or_else(|| json_error(StatusCode::CONFLICT, TASK_DONE_WHEN_MISSING))?;
    let worktree_path = std::path::PathBuf::from(&binding.cwd)
        .join(WORKTREE_DIR)
        .join(&task_id)
        .to_string_lossy()
        .into_owned();
    let (baseline_base_sha, baseline_branch_name) =
        match resolve_dispatch_baseline(storage, engine, &project_id, &task_id)? {
            Some((base_sha, branch_name)) => (Some(base_sha), Some(branch_name)),
            None => (None, None),
        };
    let expansion = expand_session_profile(storage, task)?;
    encode_hub_frame(&protocol::Command::TaskAssign(
        protocol::TaskAssignRequest {
            execution_id: execution.execution_id.clone(),
            task_id: task.session_id.clone(),
            project_id: project_id.clone(),
            node_id: execution.node_id.clone(),
            agent_id: execution.agent_id.clone(),
            cwd: binding.cwd.clone(),
            worktree_path,
            prompt,
            done_when_criteria: task.done_when_criteria.clone(),
            done_when_description,
            needs_human_acceptance: task.needs_human_acceptance,
            fd_profile_id: expansion.profile_id,
            fd_credentials: expansion.credentials,
            fd_skills: expansion.skills,
            fd_mcps: expansion.mcps,
            fd_pre_actions_json: expansion.pre_actions_json,
            fd_base_sha: baseline_base_sha,
            fd_branch_name: baseline_branch_name,
        },
    ))
}

/// List token handles for the access panel. The raw token and its hash are
/// deliberately absent from this payload; only the opaque id can be revoked.
async fn tokens(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    cookies: Cookies,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let stored = http_try!(with_storage(
        state.storage.lock(),
        |storage| storage.list_join_tokens(),
        storage_error,
    ));
    Json(TokenListPayload {
        tokens: stored
            .into_iter()
            .map(|token| TokenView {
                token_id: token.token_id,
                created_at: token.created_at,
                used_at: token.used_at,
            })
            .collect::<Vec<_>>(),
    })
    .into_response()
}

/// Mint a one-time join token. The plaintext is returned exactly once here;
/// storage receives only its SHA-256 digest. `token_id` is generated from a
/// separate random draw so listing handles can never reconstruct a token.
async fn create_token(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    cookies: Cookies,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let token = http_try!(crate::auth::generate_token().map_err(auth_error));
    let token_id = http_try!(crate::auth::generate_token().map_err(auth_error));
    let token_hash = crate::auth::token_hash(&token);
    let result = with_storage(
        state.storage.lock(),
        |storage| {
            storage.insert_join_token(&storage::JoinToken {
                token_id: token_id.clone(),
                token_hash,
                created_at: now,
                used_at: None,
            })
        },
        storage_error,
    );
    match result {
        Ok(()) => Json(CreatedTokenPayload { token_id, token }).into_response(),
        Err(response) => *response,
    }
}

/// Revoke a token handle. Consumed tokens are deletable too; revocation only
/// blocks future joins and never disconnects an already admitted device.
async fn delete_token(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    Path(token_id): Path<String>,
    cookies: Cookies,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let removed = http_try!(with_storage(
        state.storage.lock(),
        |storage| storage.delete_join_token(&token_id),
        storage_error,
    ));
    if removed {
        Json(RemovedTokenPayload { removed: true }).into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

/// Set the user-editable display name of one device. Only the label changes:
/// `node_id`/fingerprint/heartbeat ownership stay under the device's key.
async fn rename_device(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    Path(node_id): Path<String>,
    cookies: Cookies,
    Json(request): Json<RenameDeviceRequest>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let result = with_storage(
        state.storage.lock(),
        |storage| storage.rename_device(&node_id, &request.display_name),
        storage_error,
    );
    match result {
        Ok(true) => Json(RescanAccepted { accepted: true }).into_response(),
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(ErrorPayload {
                error: "device not found",
            }),
        )
            .into_response(),
        Err(response) => *response,
    }
}

/// List all agent-scan results stored by the Hub. The session check is the
/// same as for `/api/devices`; scan rows are never exposed anonymously.
async fn agents(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    cookies: Cookies,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let scans = http_try!(with_storage(
        state.storage.lock(),
        |storage| storage.list_agent_scans(),
        storage_error,
    ));
    Json(AgentListPayload {
        agents: scans.into_iter().map(AgentPayload::from).collect(),
    })
    .into_response()
}

/// Ask an online, scan-capable node to rescan ACP agents. The frame is queued
/// to the node's live socket; a disconnected node has no route and is a 404.
async fn rescan(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    cookies: Cookies,
    Json(request): Json<RescanRequest>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let device = match http_try!(with_storage(
        state.storage.lock(),
        |storage| storage.get_device(&request.node_id),
        storage_error,
    )) {
        Some(device) => device,
        None => return json_not_found(),
    };
    if device_status(&device, now) != storage::DEVICE_STATUS_ONLINE {
        return json_not_found();
    }
    let meta: serde_json::Value = match serde_json::from_str(&device.meta_json) {
        Ok(meta) => meta,
        Err(_) => return cannot_scan(),
    };
    let can_scan = meta
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|caps| caps.iter().any(|cap| cap.as_str() == Some(SCAN_CAPABILITY)));
    if !can_scan {
        return cannot_scan();
    }
    let frame = http_try!(encode_rescan_frame(request.bin));
    let sender = match state.live_txs.lock().map_err(lock_error) {
        Ok(guard) => match guard.get(&request.node_id).cloned() {
            Some(sender) => sender,
            None => return *lock_not_found(),
        },
        Err(response) => return *response,
    };
    match sender.send(frame) {
        Ok(()) => Json(RescanAccepted { accepted: true }).into_response(),
        Err(_error) => json_not_found(),
    }
}

/// `agents`/`rescan` share the same storage error unwrap; this helper keeps
/// the branch directly testable without poisoning a Mutex inside a request.
fn cannot_scan() -> Response {
    (
        StatusCode::CONFLICT,
        [(http::header::CONTENT_TYPE, CONTENT_TYPE_JSON)],
        serde_json::to_string(&ErrorPayload {
            error: "node cannot scan",
        })
        .unwrap_or_else(|_| "{\"error\":\"node cannot scan\"}".to_owned()),
    )
        .into_response()
}

/// JSON error response with a `{"error": "..."}` body and the given status.
pub(crate) fn json_error(status: StatusCode, message: &str) -> Response {
    (
        status,
        [(http::header::CONTENT_TYPE, CONTENT_TYPE_JSON)],
        serde_json::to_string(&serde_json::json!({ "error": message }))
            .unwrap_or_else(|_| format!("{{\"error\":\"{message}\"}}")),
    )
        .into_response()
}

/// 4xx for an agent that is not registered on the requested node. The
/// composite `(node_id, agent_id)` lookup never falls through to a different
/// node's agent, so a wrong `node_id` gets this readable error instead of
/// routing to another node.
fn agent_not_found() -> Response {
    json_error(StatusCode::NOT_FOUND, "agent not found on node")
}

/// 4xx for an agent that does not advertise the required `session/list` or
/// `session/resume` capability. Malformed capability metadata is treated as
/// "no capability" rather than fabricating support.
fn capability_missing(capability: &'static str) -> Response {
    json_error(
        StatusCode::BAD_REQUEST,
        &format!("agent does not support {capability}"),
    )
}

/// 504 when a node does not answer a `SessionList` command within the
/// polling window. The frontend can show a readable retry hint instead of
/// an empty list that looks like a successful "no sessions" result.
fn session_list_timeout() -> Response {
    json_error(StatusCode::GATEWAY_TIMEOUT, "session list timed out")
}

fn lock_not_found() -> HttpError {
    Box::new(json_not_found())
}

/// Encode a Hub → node frame. Serialization has exactly one possible failure
/// in practice; keeping it in one helper lets a direct negative test pin the
/// error mapping without poisoning a mutex or injecting a serializer failure.
fn encode_hub_frame(command: &protocol::Command) -> Result<String, HttpError> {
    protocol::encode(command)
        .map_err(|error| ingress_error(IngressError::Protocol(error.to_string())))
}

fn encode_rescan_frame(bin: Option<String>) -> Result<String, HttpError> {
    encode_hub_frame(&protocol::Command::ScanAgents(
        protocol::ScanAgentsRequest {
            agent_id: RESCAN_AGENT_ID.to_owned(),
            bin,
        },
    ))
}

fn encode_session_frame(command: protocol::Command) -> Result<String, HttpError> {
    encode_hub_frame(&command)
}

/// Queue a frame on the node's already-registered WebSocket. A poisoned
/// registry is a 500, while a missing or closed socket is a 404: the node
/// cannot receive the command right now.
fn queue_node_frame(
    state: &AppState,
    node_id: &str,
    command: protocol::Command,
) -> Result<(), HttpError> {
    let frame = encode_session_frame(command)?;
    let guard = state.live_txs.lock().map_err(lock_error)?;
    let sender = guard.get(node_id).cloned().ok_or_else(lock_not_found)?;
    sender.send(frame).map_err(|_| lock_not_found())
}

fn session_not_found() -> Response {
    json_error(StatusCode::NOT_FOUND, "session not found")
}

fn event_payload(value: serde_json::Value) -> (Option<String>, Option<serde_json::Value>) {
    let text = value
        .get("text")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .or_else(|| value.as_str().map(str::to_owned));
    let tool_call = value.get("tool_call").cloned();
    (text, tool_call)
}

fn session_view(session: Session, storage: &Storage) -> Result<SessionView, StorageError> {
    let events = storage.events_after(&session.session_id, 0)?;
    let updated_at = events
        .last()
        .and_then(|event| event.fd_finished_at.or(event.fd_started_at))
        .unwrap_or(session.created_at);
    Ok(SessionView {
        session_id: session.session_id,
        node_id: session.node_id,
        agent_id: session.agent_id,
        created_at: session.created_at,
        updated_at,
    })
}

/// Verify that an exact `(node_id, agent_id)` agent scan exists and advertises
/// the named capability. A wrong `node_id` never matches another node's agent
/// because the scan lookup is an exact composite comparison.
fn require_agent_capability(
    state: &AppState,
    node_id: &str,
    agent_id: &str,
    capability: &'static str,
) -> Result<(), HttpError> {
    let scan = with_storage(
        state.storage.lock(),
        |storage| storage.list_agent_scans(),
        storage_error,
    )?
    .into_iter()
    .find(|scan| scan.node_id == node_id && scan.agent_id == agent_id);
    let Some(scan) = scan else {
        return Err(Box::new(agent_not_found()));
    };
    let capabilities: Vec<String> =
        serde_json::from_str(&scan.capabilities_json).unwrap_or_default();
    if !capabilities.iter().any(|name| name == capability) {
        return Err(Box::new(capability_missing(capability)));
    }
    Ok(())
}

/// Generate a collision-resistant Hub-side session id without a UUID dep.
/// The node sees this id verbatim in `SessionNew`, so it must be stable for
/// the whole session and unique across restarts.
fn new_session_id(node_id: &str, agent_id: &str, now: i64) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("fd-{node_id}-{agent_id}-{now}-{nanos}")
}

async fn list_sessions(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    cookies: Cookies,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let sessions = http_try!(with_storage(
        state.storage.lock(),
        |storage| storage.list_sessions(),
        storage_error,
    ));
    let views = http_try!(with_storage(
        state.storage.lock(),
        |storage| {
            sessions
                .into_iter()
                .map(|session| session_view(session, storage))
                .collect::<Result<Vec<_>, _>>()
        },
        storage_error,
    ));
    Json(SessionListView { sessions: views }).into_response()
}

fn home_task_view(session: Session) -> HomeTaskView {
    let core = task_core(&session);
    HomeTaskView {
        session_id: session.session_id,
        project_id: core.project_id,
        title: core.title,
        prompt: core.prompt,
        done_when_description: core.done_when_description,
        needs_human_acceptance: core.needs_human_acceptance,
        state: core.state,
        updated_at: core.updated_at,
    }
}

/// One round trip for the three task columns and the conversation tail. An
/// empty column is a normal empty state, never a 404 or a 500.
async fn home(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    cookies: Cookies,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let grouped = http_try!(with_storage(
        state.storage.lock(),
        |storage| -> Result<_, StorageError> {
            let pending =
                storage.list_sessions_by_state(&[protocol::vocabulary::TASK_STATE_PENDING])?;
            let running = storage.list_sessions_by_state(&[
                protocol::vocabulary::TASK_STATE_QUEUED,
                protocol::vocabulary::TASK_STATE_RUNNING,
            ])?;
            let review =
                storage.list_sessions_by_state(&[protocol::vocabulary::TASK_STATE_REVIEW])?;
            let mut recent = storage
                .list_sessions()?
                .into_iter()
                .filter(|session| session.state.is_none())
                .collect::<Vec<_>>();
            // list_sessions is created_at ASC (oldest first); the home
            // "recent" column must keep the newest HOME_RECENT_LIMIT
            // conversations. Reverse, truncate, then restore ASC order.
            recent.reverse();
            recent.truncate(HOME_RECENT_LIMIT);
            recent.reverse();
            Ok((pending, running, review, recent))
        },
        storage_error,
    ));
    let (pending, running, review, recent) = grouped;
    Json(HomePayload {
        pending: pending.into_iter().map(home_task_view).collect(),
        running: running.into_iter().map(home_task_view).collect(),
        review: review.into_iter().map(home_task_view).collect(),
        recent: recent.into_iter().map(home_task_view).collect(),
    })
    .into_response()
}

/// File a conversation into a project and turn it into a pending task. The
/// project id comes from the stored session, never from the request body.
async fn promote_session(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    Path(session_id): Path<String>,
    cookies: Cookies,
    Json(request): Json<PromoteSessionRequest>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    if request.done_when_description.trim().is_empty() {
        return json_error(StatusCode::BAD_REQUEST, TASK_DONE_WHEN_REQUIRED);
    }
    let requested_prompt = request
        .prompt
        .as_deref()
        .map(str::trim)
        .filter(|prompt| !prompt.is_empty());
    let criteria = match serde_json::to_string(&request.done_when_criteria) {
        Ok(criteria) => criteria,
        Err(error) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("完成标准序列化失败：{error}"),
            );
        }
    };
    let needs_human_acceptance =
        request.needs_human_acceptance || request.done_when_criteria.is_empty();
    let result = http_try!(with_storage(
        state.storage.lock(),
        |storage| -> Result<_, StorageError> {
            let Some(session) = storage.get_session(&session_id)? else {
                return Ok(None);
            };
            if session.project_id.is_none() {
                return Ok(Some(Err(StatusCode::CONFLICT)));
            }
            let prompt = match requested_prompt {
                Some(prompt) => prompt.to_owned(),
                None => session
                    .title
                    .as_deref()
                    .map(str::trim)
                    .filter(|title| !title.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_default(),
            };
            if prompt.is_empty() {
                return Ok(Some(Err(StatusCode::BAD_REQUEST)));
            }
            let changed = storage.promote_session(
                &session_id,
                &prompt,
                &criteria,
                request.done_when_description.trim(),
                needs_human_acceptance,
                now,
            )?;
            Ok(Some(if changed {
                Ok(true)
            } else if session.state.is_none() {
                Ok(false)
            } else {
                Err(StatusCode::CONFLICT)
            }))
        },
        storage_error,
    ));
    match result {
        Some(Ok(true)) => StatusCode::OK.into_response(),
        Some(Ok(false)) => session_not_found(),
        Some(Err(StatusCode::BAD_REQUEST)) => {
            json_error(StatusCode::BAD_REQUEST, TASK_PROMPT_REQUIRED)
        }
        Some(Err(StatusCode::CONFLICT)) => {
            json_error(StatusCode::CONFLICT, SESSION_PROMOTE_INVALID)
        }
        Some(Err(_)) => json_error(StatusCode::CONFLICT, SESSION_PROMOTE_NO_PROJECT),
        None => session_not_found(),
    }
}

/// Return a pending/review task to the conversation area. The state guard and
/// the attribute reset happen under one storage lock so a concurrent state
/// report cannot slip between the check and the write.
async fn demote_session(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    Path(session_id): Path<String>,
    cookies: Cookies,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let result = http_try!(with_storage(
        state.storage.lock(),
        |storage| -> Result<_, StorageError> {
            let Some(session) = storage.get_session(&session_id)? else {
                return Ok(None);
            };
            let allowed = session.state.as_deref().is_some_and(|state| {
                state == protocol::vocabulary::TASK_STATE_PENDING
                    || state == protocol::vocabulary::TASK_STATE_REVIEW
            });
            if !allowed {
                return Ok(Some(false));
            }
            storage.demote_session(&session_id, now).map(Some)
        },
        storage_error,
    ));
    match result {
        Some(true) => StatusCode::OK.into_response(),
        Some(false) => json_error(StatusCode::CONFLICT, SESSION_DEMOTE_INVALID),
        None => session_not_found(),
    }
}

async fn list_session_events(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    Path(session_id): Path<String>,
    Query(query): Query<SessionEventsQuery>,
    cookies: Cookies,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let events = http_try!(with_storage(
        state.storage.lock(),
        |storage| storage.events_after(&session_id, query.after.unwrap_or(0)),
        storage_error,
    ));
    let events = events
        .into_iter()
        .map(|event| {
            let (text, tool_call) = serde_json::from_str::<serde_json::Value>(&event.payload_json)
                .map(event_payload)
                .unwrap_or((None, None));
            SessionEventView {
                seq: event.event_seq,
                node_id: event.node_id,
                kind: event.kind,
                payload_json: event.payload_json,
                fd_started_at: event.fd_started_at,
                fd_finished_at: event.fd_finished_at,
                text,
                tool_call,
            }
        })
        .collect();
    Json(SessionEventListView { events }).into_response()
}

async fn create_session(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    cookies: Cookies,
    Json(request): Json<NewSessionRequest>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    // The profile reference lives in the dedicated `profile_id` column; a
    // blank id is rejected with the same 400 the legacy marker encode used.
    if let Err(response) = profiles::validate_profile_id_blank(request.profile_id.as_deref()) {
        return *response;
    }
    let profile_id = request.profile_id.as_deref().map(str::to_owned);
    if let Some(profile_id) = request.profile_id.as_deref() {
        if let Err(response) = profiles::validate_session_profile(&state, profile_id) {
            return *response;
        }
    }
    let (node_id, agent_bin, cwd) = match http_try!(with_storage(
        state.storage.lock(),
        |storage| -> Result<Option<(String, String, String)>, StorageError> {
            let scans = storage.list_agent_scans()?;
            let selected = match request.node_id.as_deref() {
                Some(node_id) => scans
                    .into_iter()
                    .find(|scan| scan.agent_id == request.agent_id && scan.node_id == node_id),
                None => scans
                    .into_iter()
                    .find(|scan| scan.agent_id == request.agent_id),
            };
            Ok(selected.map(|scan| {
                let agent_bin = scan.detected_bin.unwrap_or_else(|| scan.agent_id.clone());
                let cwd = request.cwd.clone().unwrap_or_default();
                (scan.node_id, agent_bin, cwd)
            }))
        },
        storage_error,
    )) {
        Some(route) => route,
        None => return session_not_found(),
    };
    if cwd.trim().is_empty() {
        return json_error(StatusCode::BAD_REQUEST, SESSION_CWD_REQUIRED);
    }
    let session_id = new_session_id(&node_id, &request.agent_id, now);
    let session = Session {
        session_id: session_id.clone(),
        node_id: node_id.clone(),
        agent_id: request.agent_id.clone(),
        origin: "fd_created".to_owned(),
        title: None,
        cwd: cwd.clone(),
        state: None,
        created_at: now,
        last_seq: 0,
        project_id: request.project_id,
        prompt: None,
        done_when_criteria: None,
        done_when_description: None,
        needs_human_acceptance: false,
        failure_reason: None,
        allowed_node_ids_json: None,
        allowed_agent_ids_json: None,
        profile_id,
        current_execution_id: None,
        updated_at: None,
    };
    if let Err(response) = with_storage(
        state.storage.lock(),
        |storage| storage.create_session(&session),
        storage_error,
    ) {
        return *response;
    }
    if let Err(response) = queue_node_frame(
        &state,
        &node_id,
        protocol::Command::SessionNew {
            session_id: session_id.clone(),
            agent_bin,
            cwd,
        },
    ) {
        // The session row was created before the node command was queued. If
        // the node cannot accept the command, remove the row so `GET
        // /api/sessions` never exposes an orphan the node knows nothing about.
        // A failed cleanup is reported instead of being silently swallowed.
        if let Err(cleanup) = with_storage(
            state.storage.lock(),
            |storage| storage.delete_session(&session_id),
            storage_error,
        ) {
            return *cleanup;
        }
        return *response;
    }
    Json(CreatedSessionPayload {
        session_id,
        accepted: true,
    })
    .into_response()
}

/// Shared skeleton for the post/session lifecycle commands (`prompt`,
/// `cancel`, `close`): authenticate, look up the session's node, then queue
/// the command built from the validated session id. Keeping the skeleton in
/// one place means the three handlers cannot drift in their preamble or
/// error mapping.
async fn scoped_session_command<F>(
    state: &AppState,
    cookies: &Cookies,
    session_id: &str,
    build: F,
) -> Response
where
    F: FnOnce(&str) -> protocol::Command,
{
    let now = now_or_return!(state);
    if let Err(response) = require_session(state, cookies, now) {
        return *response;
    }
    let node_id = match http_try!(with_storage(
        state.storage.lock(),
        |storage| storage.get_session(session_id),
        storage_error,
    )) {
        Some(session) => session.node_id,
        None => return session_not_found(),
    };
    if let Err(response) = queue_node_frame(state, &node_id, build(session_id)) {
        return *response;
    }
    Json(AcceptedPayload { accepted: true }).into_response()
}

/// List the agent's existing ACP sessions. The command is queued to the node
/// registered under the exact `(node_id, agent_id)` pair; a wrong node id
/// yields a 404 instead of leaking another node's sessions. Because the
/// node answers asynchronously with a `session_list_result` frame, the
/// handler records a clock baseline, then polls the in-memory cache until a
/// newer answer arrives or the timeout elapses.
async fn agent_sessions(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    Path((node_id, agent_id)): Path<(String, String)>,
    cookies: Cookies,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    if let Err(response) = require_agent_capability(&state, &node_id, &agent_id, "session/list") {
        return *response;
    }
    let baseline = now;
    if let Err(response) = queue_node_frame(
        &state,
        &node_id,
        protocol::Command::SessionList {
            agent_id: agent_id.clone(),
        },
    ) {
        return *response;
    }
    let key = format!("{node_id}:{agent_id}");
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let cached = match state.agent_session_lists.lock() {
            Ok(guard) => guard.get(&key).cloned(),
            Err(error) => return *server_error("session list cache", error.to_string()),
        };
        if let Some(entry) = cached {
            if entry.updated_at >= baseline {
                if let Some(error) = entry.error {
                    return json_error(StatusCode::INTERNAL_SERVER_ERROR, &error);
                }
                let infos: Vec<AgentSessionInfoProjection> =
                    serde_json::from_str(&entry.sessions_json).unwrap_or_default();
                let sessions = infos
                    .into_iter()
                    .map(|info| AgentSessionView {
                        session_id: info.session_id,
                        cwd: info.cwd,
                    })
                    .collect();
                return Json(AgentSessionsView { sessions }).into_response();
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return session_list_timeout();
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

/// Import an existing ACP session by resuming it on its original node. A new
/// Hub-side session id is generated (the agent's own id is never exposed to
/// the frontend as a Hub id), the row is persisted before the command is
/// queued, and a failed queue removes the row just like `create_session`.
async fn import_session(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    cookies: Cookies,
    Json(request): Json<SessionImportRequest>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let cwd = request.cwd.clone();
    if let Err(response) = require_agent_capability(
        &state,
        &request.node_id,
        &request.agent_id,
        "session/resume",
    ) {
        return *response;
    }
    let session_id = new_session_id(&request.node_id, &request.agent_id, now);
    let session = Session {
        session_id: session_id.clone(),
        node_id: request.node_id.clone(),
        agent_id: request.agent_id.clone(),
        origin: "fd_imported".to_owned(),
        title: None,
        cwd: cwd.clone().unwrap_or_default(),
        state: None,
        created_at: now,
        last_seq: 0,
        project_id: None,
        prompt: None,
        done_when_criteria: None,
        done_when_description: None,
        needs_human_acceptance: false,
        failure_reason: None,
        allowed_node_ids_json: None,
        allowed_agent_ids_json: None,
        profile_id: None,
        current_execution_id: None,
        updated_at: None,
    };
    if let Err(response) = with_storage(
        state.storage.lock(),
        |storage| storage.create_session(&session),
        storage_error,
    ) {
        return *response;
    }
    if let Err(response) = queue_node_frame(
        &state,
        &request.node_id,
        protocol::Command::SessionResume {
            session_id: session_id.clone(),
            agent_id: request.agent_id,
            agent_session_id: request.agent_session_id,
            cwd,
        },
    ) {
        if let Err(cleanup) = with_storage(
            state.storage.lock(),
            |storage| storage.delete_session(&session_id),
            storage_error,
        ) {
            return *cleanup;
        }
        return *response;
    }
    let view = http_try!(with_storage(
        state.storage.lock(),
        |storage| session_view(session, storage),
        storage_error,
    ));
    Json(view).into_response()
}

async fn prompt_session(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    Path(session_id): Path<String>,
    cookies: Cookies,
    Json(request): Json<PromptSessionRequest>,
) -> Response {
    let text = request.text;
    scoped_session_command(&state, &cookies, &session_id, move |sid| {
        protocol::Command::SessionPrompt {
            session_id: sid.to_owned(),
            text,
        }
    })
    .await
}

async fn cancel_session(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    Path(session_id): Path<String>,
    cookies: Cookies,
) -> Response {
    scoped_session_command(&state, &cookies, &session_id, |sid| {
        protocol::Command::SessionCancel {
            session_id: sid.to_owned(),
        }
    })
    .await
}

async fn close_session(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    Path(session_id): Path<String>,
    cookies: Cookies,
) -> Response {
    scoped_session_command(&state, &cookies, &session_id, |sid| {
        protocol::Command::SessionClose {
            session_id: sid.to_owned(),
        }
    })
    .await
}

/// Effective liveness of a stored device: the connection that registered it
/// must still be considered open. Both facts have to agree, because the
/// `status` column alone is only refreshed on connect/disconnect, and the
/// heartbeat timestamp alone keeps a device online for the full window after
/// a clean disconnect. A heartbeat stamped in the future is not proof of life
/// either (clock skew must not grant an unlimited online window).
fn device_status(device: &Device, now: i64) -> &'static str {
    if scheduling::device_is_online(device, now) {
        storage::DEVICE_STATUS_ONLINE
    } else {
        storage::DEVICE_STATUS_OFFLINE
    }
}

/// Read the two read-only update fields from `meta_json`. Metadata is written
/// by heartbeats and update-status frames, but stored rows can hold malformed
/// JSON; in that case the page shows no version or phase rather than failing
/// the whole device list.
fn device_update_meta(meta_json: &str) -> (Option<String>, Option<String>) {
    let meta = ingress::parse_meta_object(meta_json);
    let read = |key: &str| -> Option<String> { meta.get(key)?.as_str().map(str::to_owned) };
    (read("node_version"), read("update_phase"))
}

/// Read the three heartbeat load signals from `meta_json`. The heartbeat codec
/// already defines what a valid ratio is; reusing it here keeps the Hub's
/// read path and the node's write path from drifting. A missing, malformed or
/// out-of-range field becomes `None`, never a fabricated number.
fn device_load_meta(meta_json: &str) -> (Option<f64>, Option<f64>, Option<f64>) {
    let metrics = scheduling::load_metrics_from_meta(meta_json);
    (
        metrics.load_avg,
        metrics.memory_free_ratio,
        metrics.cpu_usage,
    )
}

/// Prefix that marks a request as API traffic (used to keep unknown API
/// paths from being answered with the SPA's HTML).
const API_PREFIX: &str = "/api/";

/// Fallback for every path (and method) the explicit routes did not match.
async fn fallback(
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
    State((state, html, asset)): State<(AppState, HtmlSource, AssetSource)>,
    request: http::request::Parts,
) -> Response {
    if request.uri.path().starts_with(API_PREFIX) {
        json_not_found()
    } else {
        websocket_or_page(upgrade, State((state, html, asset))).await
    }
}

/// Body for an unknown API route: readable, never HTML, so clients can parse
/// it with `response.json()` instead of choking on an SPA page.
fn json_not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        [(http::header::CONTENT_TYPE, CONTENT_TYPE_JSON)],
        format!("{{\"error\":\"{NOT_FOUND_MESSAGE}\"}}"),
    )
        .into_response()
}

/// Both the `/` and `/ws` routes and the SPA fallback take the same inputs:
/// a node's bare WebSocket upgrade is delegated to ingress, while a normal
/// page request receives the embedded `index.html`.
async fn websocket_or_page(
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
    State((state, source, _)): State<(AppState, HtmlSource, AssetSource)>,
) -> Response {
    match upgrade {
        Ok(upgrade) => upgrade.on_upgrade(move |socket| serve_socket(socket, state)),
        Err(_) => root_response(&source),
    }
}

/// Route prefix under which the embedded bundle lives.
const ASSET_PREFIX: &str = "/assets/";

async fn asset_handler(
    State((_, _, asset)): State<(AppState, HtmlSource, AssetSource)>,
    request: http::request::Parts,
) -> Response {
    // Exact-prefix semantics: only paths that begin with `/assets/` can name
    // an embedded file. Anything else (including a doubled slash) stays 404
    // instead of being silently remapped to a valid asset.
    let Some(requested) = request
        .uri
        .path()
        .strip_prefix(ASSET_PREFIX)
        .filter(|rest| !rest.is_empty())
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    serve_asset(&asset, requested)
}

/// A trailing-slash path is not routed to the catch-all by axum; it still has
/// to be answered as a missing asset rather than falling through to the SPA.
async fn asset_root_handler(
    State((_, _, asset)): State<(AppState, HtmlSource, AssetSource)>,
) -> Response {
    serve_asset(&asset, "")
}

fn serve_asset(asset: &AssetSource, requested: &str) -> Response {
    let embedded_path = format!("assets/{requested}");
    match asset(embedded_path.as_str()) {
        Some(bytes) => asset_response(requested, bytes),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

fn content_type_for(path: &str) -> &'static str {
    if path.ends_with(".js") {
        CONTENT_TYPE_JS
    } else if path.ends_with(".css") {
        CONTENT_TYPE_CSS
    } else if path.ends_with(".json") {
        CONTENT_TYPE_JSON
    } else if path.ends_with(".svg") {
        CONTENT_TYPE_SVG
    } else if path.ends_with(".html") {
        CONTENT_TYPE_HTML
    } else {
        CONTENT_TYPE_BINARY
    }
}

fn asset_response(path: &str, bytes: &'static [u8]) -> Response {
    (
        [
            (http::header::CONTENT_TYPE, content_type_for(path)),
            (http::header::CACHE_CONTROL, ASSET_CACHE_CONTROL),
            (http::header::X_CONTENT_TYPE_OPTIONS, NOSNIFF),
            (http::header::CONTENT_SECURITY_POLICY, CSP_STATIC),
        ],
        bytes.to_vec(),
    )
        .into_response()
}

fn root_response(source: &HtmlSource) -> Response {
    // The document names the current hashed asset bundle, so it must never be
    // reused from cache after a Hub upgrade.
    let cache = (http::header::CACHE_CONTROL, ROOT_CACHE_CONTROL);
    match source() {
        Some(html) => (
            [
                cache,
                (http::header::CONTENT_TYPE, CONTENT_TYPE_HTML),
                (http::header::X_CONTENT_TYPE_OPTIONS, NOSNIFF),
                (http::header::CONTENT_SECURITY_POLICY, CSP_STATIC),
            ],
            html,
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

fn auth_result<T>(
    lock: Result<MutexGuard<'_, AuthState>, impl std::fmt::Display>,
    operation: impl FnOnce(&mut AuthState) -> Result<T, AuthError>,
) -> Result<T, HttpError> {
    let mut guard = lock.map_err(lock_error)?;
    operation(&mut guard).map_err(auth_error)
}

/// Run one storage operation under the shared mutex, mapping a poisoned lock
/// and the operation's own error through the caller's HTTP mapping.
fn with_storage<T, E>(
    lock: Result<MutexGuard<'_, Storage>, impl std::fmt::Display>,
    operation: impl FnOnce(&Storage) -> Result<T, E>,
    map_error: fn(E) -> HttpError,
) -> Result<T, HttpError> {
    let guard = lock.map_err(lock_error)?;
    operation(&guard).map_err(map_error)
}

fn socket_storage(state: &AppState) -> Result<MutexGuard<'_, Storage>, std::io::Error> {
    state.storage.lock().map_err(|error| {
        std::io::Error::other(format!("hub websocket storage lock poisoned: {error}"))
    })
}

fn socket_result<T>(
    lock: Result<MutexGuard<'_, Storage>, impl std::fmt::Display>,
    operation: impl FnOnce(&Storage) -> Result<T, IngressError>,
) -> Result<T, HttpError> {
    with_storage(lock, operation, ingress_error)
}

async fn serve_socket(mut socket: WebSocket, state: AppState) {
    let mut registered: Option<String> = None;
    let (rescan_tx, rescan_rx) = mpsc::unbounded_channel::<String>();
    let outcome = socket_loop(
        &mut socket,
        &state,
        &mut registered,
        rescan_tx.clone(),
        rescan_rx,
    )
    .await;
    finish_registration(&state, registered, outcome, rescan_tx);
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SocketExit {
    Closed,
    FrameError,
    CommandFailed(http::StatusCode),
    SendFailed,
    Ignored,
    Reply(String),
}

async fn handle_text_frame(
    state: &AppState,
    registered: &mut Option<String>,
    text: &str,
) -> SocketExit {
    let result = protocol::decode::<protocol::Command>(text);
    // `session_list_result` / `session_list_error` frames are Hub-internal:
    // they carry a node's answer to a SessionList command, keyed by the agent
    // id in `session_id`. They have no Hub session row, so they must bypass
    // ingress validation and event persistence. Inspect by reference, then
    // move into ingress for every other frame.
    let list_reply = match &result {
        Ok(protocol::Command::SessionEvent {
            session_id,
            kind,
            payload_json,
            ..
        }) if kind == "session_list_result" || kind == "session_list_error" => {
            Some((session_id.clone(), kind.clone(), payload_json.clone()))
        }
        _ => None,
    };
    if let Some((agent_id, kind, payload_json)) = list_reply {
        if let Some(node_id) = registered.as_deref() {
            let key = format!("{node_id}:{agent_id}");
            match (state.clock)() {
                Ok(now) => match state.agent_session_lists.lock() {
                    Ok(mut guard) => {
                        guard.insert(
                            key,
                            AgentSessionListCache {
                                sessions_json: payload_json.clone(),
                                error: if kind == "session_list_error" {
                                    Some(payload_error_message(&payload_json))
                                } else {
                                    None
                                },
                                updated_at: now,
                            },
                        );
                    }
                    Err(error) => eprintln!("hub session list cache lock poisoned: {error}"),
                },
                Err(error) => eprintln!("hub session list clock failed: {error}"),
            }
        }
        return SocketExit::Ignored;
    }
    let outcome = socket_result(socket_storage(state), |storage| {
        ingress::handle_command(result, storage, registered)
    });
    match outcome {
        Ok((Some(reply), _)) => SocketExit::Reply(reply),
        Ok((None, true)) => SocketExit::Closed,
        Ok((None, false)) => SocketExit::Ignored,
        Err(response) => {
            eprintln!("hub websocket command failed: {}", response.status());
            SocketExit::CommandFailed(response.status())
        }
    }
}

enum RecvDecision {
    Frame(Message),
    Closed,
    FrameError,
}

impl RecvDecision {
    fn from_result(result: Option<Result<Message, String>>) -> Self {
        match result {
            None => Self::Closed,
            Some(Err(error)) => {
                eprintln!("hub websocket frame error: {error}");
                Self::FrameError
            }
            Some(Ok(message)) => Self::Frame(message),
        }
    }

    fn exit(self) -> SocketExit {
        match self {
            Self::Closed => SocketExit::Closed,
            Self::FrameError => SocketExit::FrameError,
            Self::Frame(_) => SocketExit::Ignored,
        }
    }
}

enum LoopAction {
    Continue,
    Return(SocketExit),
}

fn classify_socket_exit(exit: SocketExit, send_ok: bool) -> LoopAction {
    match exit {
        SocketExit::Reply(_) if !send_ok => LoopAction::Return(SocketExit::SendFailed),
        SocketExit::Reply(_) => LoopAction::Continue,
        SocketExit::Closed => LoopAction::Return(SocketExit::Closed),
        SocketExit::Ignored => LoopAction::Continue,
        SocketExit::CommandFailed(status) => LoopAction::Return(SocketExit::CommandFailed(status)),
        SocketExit::FrameError | SocketExit::SendFailed => LoopAction::Continue,
    }
}

enum SocketEvent {
    Incoming(Result<Option<Result<Message, axum::Error>>, tokio::time::error::Elapsed>),
    Rescan(String),
}

/// One step of the socket loop: either a frame to handle, or an exit signal.
/// Both the incoming-frame error path and the rescan send-failure path produce
/// `Exit`, so a single `return` site serves both and frame-error tests cover it
/// even though a live WebSocket rarely makes a rescan send fail on demand.
enum LoopStep {
    Event(Message),
    Exit(SocketExit),
    Continue,
}

/// A rescan channel that closes means the socket's controller went away, so
/// the same closed-socket path handles it instead of a second timeout branch.
fn rescan_channel_closed() -> SocketEvent {
    SocketEvent::Incoming(Ok(None))
}

/// Keep the rescan-send decision entirely outside the socket loop: an axum
/// `WebSocket` cannot be constructed in a unit test, so a branch living inside
/// the loop for a failed send would be untestable. Both outcomes are pinned by
/// `rescan_send_step_covers_success_and_failure`.
fn rescan_send_step(send_ok: bool) -> LoopStep {
    if send_ok {
        LoopStep::Continue
    } else {
        LoopStep::Exit(SocketExit::SendFailed)
    }
}

async fn socket_loop(
    socket: &mut WebSocket,
    state: &AppState,
    registered: &mut Option<String>,
    rescan_tx: mpsc::UnboundedSender<String>,
    mut rescan_rx: mpsc::UnboundedReceiver<String>,
) -> SocketExit {
    loop {
        // Inbound node frames and Hub-originated rescan frames share one loop,
        // so a rescan never writes concurrently with the hello/heartbeat
        // handler on the same WebSocket.
        let event = tokio::select! {
            received = tokio::time::timeout(state.ws_idle_timeout, socket.recv()) => {
                SocketEvent::Incoming(received)
            }
            frame = rescan_rx.recv() => {
                frame.map_or_else(rescan_channel_closed, SocketEvent::Rescan)
            }
        };
        let step = match event {
            SocketEvent::Incoming(result) => {
                let decision = match result {
                    Ok(result) => RecvDecision::from_result(
                        result.map(|inner| inner.map_err(|error| error.to_string())),
                    ),
                    Err(_elapsed) => {
                        eprintln!(
                            "hub websocket idle timeout after {:?}",
                            state.ws_idle_timeout
                        );
                        return SocketExit::Closed;
                    }
                };
                match decision {
                    RecvDecision::Frame(message) => LoopStep::Event(message),
                    other => LoopStep::Exit(other.exit()),
                }
            }
            SocketEvent::Rescan(frame) => {
                let send_ok = socket.send(Message::Text(frame.into())).await.is_ok();
                rescan_send_step(send_ok)
            }
        };
        let event = match step {
            LoopStep::Event(message) => message,
            LoopStep::Exit(exit) => return exit,
            LoopStep::Continue => continue,
        };
        match event {
            Message::Text(text) => {
                if text.len() > MAX_WS_FRAME_BYTES {
                    eprintln!(
                        "hub websocket frame too large: {} bytes (limit {MAX_WS_FRAME_BYTES})",
                        text.len()
                    );
                    return SocketExit::FrameError;
                }
                let exit = handle_text_frame(state, registered, text.as_str()).await;
                // Register before the ack reaches the node: a client that
                // immediately triggers a rescan must find this live socket.
                if matches!(exit, SocketExit::Reply(_)) {
                    register_live_socket(state, registered, &rescan_tx);
                }
                let send_ok = match &exit {
                    SocketExit::Reply(reply) => socket
                        .send(Message::Text(reply.clone().into()))
                        .await
                        .is_ok(),
                    _ => true,
                };
                if let LoopAction::Return(result) = classify_socket_exit(exit, send_ok) {
                    return result;
                }
            }
            Message::Binary(_) | Message::Ping(_) | Message::Pong(_) => continue,
            Message::Close(_) => return SocketExit::Closed,
        }
    }
}

fn register_live_socket(
    state: &AppState,
    registered: &Option<String>,
    rescan_tx: &mpsc::UnboundedSender<String>,
) {
    let Some(node_id) = registered.as_deref() else {
        return;
    };
    match state.live_txs.lock() {
        Ok(mut guard) => {
            guard.insert(node_id.to_owned(), rescan_tx.clone());
        }
        Err(error) => eprintln!("hub websocket live-socket registration failed: {error}"),
    }
}

fn finish_registration(
    state: &AppState,
    registered: Option<String>,
    outcome: SocketExit,
    rescan_tx: mpsc::UnboundedSender<String>,
) {
    match outcome {
        SocketExit::Reply(_) | SocketExit::Ignored => return,
        SocketExit::Closed
        | SocketExit::FrameError
        | SocketExit::SendFailed
        | SocketExit::CommandFailed(_) => {}
    }
    let Some(node_id) = registered else {
        return;
    };
    match state.live_txs.lock() {
        Ok(mut guard) => {
            if guard
                .get(node_id.as_str())
                .is_some_and(|registered_tx| registered_tx.same_channel(&rescan_tx))
            {
                guard.remove(node_id.as_str());
            }
        }
        Err(error) => eprintln!("hub websocket live-socket cleanup failed: {error}"),
    }
    let result = socket_result(socket_storage(state), |storage| {
        ingress::mark_disconnected(&node_id, storage)
    });
    if let Err(response) = result {
        eprintln!("hub websocket disconnect failed: {}", response.status());
    }
}

/// Whether a trusted reverse proxy has told this plaintext-facing Hub that
/// the client-facing hop is HTTPS. Only the first `X-Forwarded-Proto` value
/// is read (trimmed, lowercased); a direct HTTP request carries no such
/// header and stays `false`. TLS termination and HSTS remain deployment-side
/// concerns — this only mirrors the proxy's signal onto the session cookie.
fn request_wants_secure(headers: &HeaderMap) -> bool {
    headers
        .get(FORWARDED_PROTO_HEADER)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case(FORWARDED_PROTO_HTTPS))
}

/// Build the session cookie. `Secure` is on only when a trusted reverse
/// proxy signals HTTPS via `X-Forwarded-Proto: https` (see
/// [`request_wants_secure`]); plain HTTP loopback and direct deployments
/// keep it off so the cookie still works without TLS.
fn session_cookie(value: &str, secure: bool) -> Cookie<'static> {
    Cookie::build((SESSION_COOKIE, value.to_owned()))
        .max_age(Duration::seconds(crate::SESSION_TTL_MS / 1000))
        .path("/")
        .http_only(true)
        .same_site(SameSite::Strict)
        .secure(secure)
        .build()
}

fn add_session_cookie(cookies: &Cookies, token: &str, secure: bool) {
    cookies.add(session_cookie(token, secure));
}

fn cookie_value(cookies: &Cookies) -> Option<String> {
    cookies
        .get(SESSION_COOKIE)
        .map(|cookie| cookie.value().to_owned())
}

pub(crate) type HttpError = Box<Response>;

pub(crate) fn now_for(state: &AppState) -> Result<i64, HttpError> {
    (state.clock)().map_err(|error| clock_error(&error.to_string()))
}

fn clock_error(error: &str) -> HttpError {
    server_error("clock unavailable", error)
}

fn unauthorized() -> Response {
    (StatusCode::UNAUTHORIZED, UNAUTHORIZED).into_response()
}

/// Retry-After for a rate-limited login, derived from the single auth cooldown
/// source so HTTP and auth cannot drift (4a round10).
fn rate_limit_retry_after_secs() -> String {
    (crate::auth::LOGIN_LOCKOUT_MS / 1000).to_string()
}

fn auth_error(error: AuthError) -> HttpError {
    if matches!(error, AuthError::RateLocked) {
        // Too many failed passwords: throttle with 429 and advertise the
        // cooldown so clients know when to retry without guessing.
        // This is a client-facing error (no secrets), unlike the anonymous
        // 500s from the other error variants.
        return Box::new(
            (
                StatusCode::TOO_MANY_REQUESTS,
                [(http::header::RETRY_AFTER, rate_limit_retry_after_secs())],
                format!("{{\"error\":\"{error}\"}}"),
            )
                .into_response(),
        );
    }
    server_error("auth error", error)
}

fn lock_error(error: impl std::fmt::Display) -> HttpError {
    server_error("state lock poisoned", error)
}

fn ingress_error(error: IngressError) -> HttpError {
    server_error("ingress error", error)
}

pub(crate) fn storage_error(error: storage::StorageError) -> HttpError {
    server_error("storage error", format!("{error:?}"))
}

fn server_error(prefix: &str, detail: impl std::fmt::Display) -> HttpError {
    eprintln!("hub {prefix}: {detail}");
    // Keep the detailed reason on stderr only (never leak internals to
    // clients); return a short JSON body that names the failing subsystem so
    // clients (and tests) can tell an internal failure apart from a credential
    // error without exposing any secret detail.
    let body = format!("{{\"error\":\"{prefix}\"}}");
    Box::new((StatusCode::INTERNAL_SERVER_ERROR, body).into_response())
}

#[cfg(test)]
mod tests;
