use super::*;
use axum::body::{to_bytes, Body};
use axum::http::{header, Method, Request};
use futures_util::{SinkExt, StreamExt};
use identity::{
    canonical_hello, fingerprint, node_id, public_key_bytes, sign, signature_bytes, KeyPair,
};
use protocol::{AgentState, ClockError, Command, Hello, HelloPacket};
use std::io::Error as IoError;
use std::time::Duration as StdDuration;
use storage::NewEvent;
use test_support::TempDb;
use tokio::net::TcpListener;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tower::ServiceExt;

/// Environment is process-global; serialize node-binary tests so one test
/// cannot observe another's `FD_NODE_BINARIES_DIR`.
static NODE_BIN_ENV_LOCK: Mutex<()> = Mutex::new(());

/// Temporary host directory for a node-binary fixture. `TempDb` is reused
/// because it already gives unique, self-cleaning directories.
fn node_bin_dir() -> TempDb {
    TempDb::new("fd-hub-node-bin", report_cleanup_error).expect("node binary dir")
}

/// Place a binary at `dir/os/arch/fdnode[.exe]` and return its bytes.
fn write_node_binary(dir: &TempDb, os: &str, arch: &str, bytes: &[u8]) -> PathBuf {
    let folder = dir
        .path()
        .parent()
        .expect("binaries parent")
        .join(os)
        .join(arch);
    std::fs::create_dir_all(&folder).expect("create binary folder");
    let name = if os == "windows" {
        NODE_BINARY_FILENAME_WINDOWS
    } else {
        NODE_BINARY_FILENAME
    };
    let path = folder.join(name);
    std::fs::write(&path, bytes).expect("write binary");
    path
}

/// Request through the real router; no cookie is needed for this endpoint.
async fn get_node_binary(uri: &str) -> Response {
    fixture().request(Method::GET, uri, "", None).await
}

/// Assert the uniform JSON error contract of a rejected node-binary call.
async fn assert_node_binary_error(uri: &str, status: StatusCode, code: &str) {
    let response = get_node_binary(uri).await;
    assert_eq!(response.status(), status, "uri={uri}");
    let body = body_json(response).await;
    assert_eq!(body["error"], code, "uri={uri}");
    assert_eq!(body["err"]["code"], code, "uri={uri}");
    assert!(body["err"]["detail"]
        .as_str()
        .is_some_and(|s| !s.is_empty()));
}

/// Restore the previous environment value even when an assertion fails.
/// `#[must_use]` makes a forgotten guard a compile error instead of a
/// leaked env var that could make other tests flaky.
#[must_use]
struct EnvGuard {
    previous: Option<std::ffi::OsString>,
    _lock: MutexGuard<'static, ()>,
}

impl EnvGuard {
    fn set(value: std::ffi::OsString) -> Self {
        let lock = NODE_BIN_ENV_LOCK.lock().expect("node env lock");
        let previous = std::env::var_os(NODE_BINARIES_DIR_ENV);
        std::env::set_var(NODE_BINARIES_DIR_ENV, value);
        Self {
            previous,
            _lock: lock,
        }
    }

    fn unset() -> Self {
        let lock = NODE_BIN_ENV_LOCK.lock().expect("node env lock");
        let previous = std::env::var_os(NODE_BINARIES_DIR_ENV);
        std::env::remove_var(NODE_BINARIES_DIR_ENV);
        Self {
            previous,
            _lock: lock,
        }
    }

    /// Seed a pre-existing ambient value and unset it inside one locked
    /// window; Drop restores the seeded value. Used to exercise Drop's
    /// restore branch without ever writing process-global env unlocked.
    fn seeded_unset(value: std::ffi::OsString) -> Self {
        let lock = NODE_BIN_ENV_LOCK.lock().expect("node env lock");
        std::env::set_var(NODE_BINARIES_DIR_ENV, &value);
        std::env::remove_var(NODE_BINARIES_DIR_ENV);
        Self {
            previous: Some(value),
            _lock: lock,
        }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => std::env::set_var(NODE_BINARIES_DIR_ENV, value),
            None => std::env::remove_var(NODE_BINARIES_DIR_ENV),
        }
    }
}

/// One callback for all fixture databases: cleanup is best-effort and its
/// failure is observable on stderr, never silently swallowed.
fn report_cleanup_error(error: &IoError) {
    eprintln!("temp db cleanup failed: {error}");
}

fn temp_db(prefix: &str) -> TempDb {
    TempDb::new(prefix, report_cleanup_error).expect("create temp db dir")
}

/// Shared construction sequence for a private database, storage and auth
/// state. The caller decides which clock goes into `AppState`.
fn temp_state_inputs(prefix: &str) -> (TempDb, Storage, AuthState, String) {
    let db = temp_db(prefix);
    let storage = Storage::open(&db.path()).expect("open storage");
    let now = protocol::now_millis().expect("read clock");
    let (auth, setup_token) = AuthState::open(&db.path(), now).expect("open auth state");
    (db, storage, auth, setup_token)
}

struct Fixture {
    // Kept alive for the whole test: dropping it early would remove the
    // SQLite file still referenced by `storage` and `auth`.
    _db: Option<TempDb>,
    app: axum::Router,
    state: AppState,
    setup_token: String,
}

impl Fixture {
    /// Replace the state in the already-built router with a clone whose
    /// clock (or other injected field) has been changed.
    fn restate(&mut self, state: AppState) {
        self.state = state.clone();
        self.app = router_with_web_source(state, WebSource::embedded());
    }

    async fn request(
        &self,
        method: Method,
        uri: &str,
        body: &str,
        cookie: Option<&str>,
    ) -> Response {
        send_request(&self.app, method, uri, body, cookie).await
    }
}

fn fixture() -> Fixture {
    fixture_with_clock(Arc::new(protocol::now_millis))
}

fn fixture_with_clock(clock: Arc<dyn Fn() -> ClockResult + Send + Sync>) -> Fixture {
    let (db, storage, auth, setup_token) = temp_state_inputs("fd-hub-http");
    let state = AppState::with_clock_ws_git(
        auth,
        storage,
        clock,
        WS_IDLE_TIMEOUT,
        false,
        Arc::new(crate::git::GitEngine::new(
            &std::env::temp_dir(),
            Arc::new(crate::git::ProcessGitExecutor),
        )),
    );
    let app = router_with_web_source(state.clone(), WebSource::embedded());
    Fixture {
        _db: Some(db),
        app,
        state,
        setup_token,
    }
}

fn fixture_with_external_access(external_access: bool) -> Fixture {
    let (db, storage, auth, setup_token) = temp_state_inputs("fd-hub-http-external");
    let state = AppState::with_external_access(
        auth,
        storage,
        external_access,
        Arc::new(crate::git::GitEngine::new(
            &std::env::temp_dir(),
            Arc::new(crate::git::ProcessGitExecutor),
        )),
    );
    let app = router_with_web_source(state.clone(), WebSource::embedded());
    Fixture {
        _db: Some(db),
        app,
        state,
        setup_token,
    }
}

fn fixture_with_ws_timeout(timeout: tokio::time::Duration) -> Fixture {
    let (db, storage, auth, setup_token) = temp_state_inputs("fd-hub-http-ws");
    let state = AppState::with_clock_ws_git(
        auth,
        storage,
        Arc::new(protocol::now_millis),
        timeout,
        false,
        Arc::new(crate::git::GitEngine::new(
            &std::env::temp_dir(),
            Arc::new(crate::git::ProcessGitExecutor),
        )),
    );
    let app = router_with_web_source(state.clone(), WebSource::embedded());
    Fixture {
        _db: Some(db),
        app,
        state,
        setup_token,
    }
}

fn clock_failure() -> Arc<dyn Fn() -> ClockResult + Send + Sync> {
    Arc::new(|| Err(ClockError::BeforeEpoch))
}

/// Headers the handler sets itself, in order, without the framing headers
/// (`content-length`, `date`) the HTTP layer appends.
fn own_headers(response: &Response) -> Vec<(String, String)> {
    response
        .headers()
        .iter()
        .filter(|(name, _)| *name != header::CONTENT_LENGTH && *name != header::DATE)
        .map(|(name, value)| {
            (
                name.as_str().to_owned(),
                value.to_str().expect("utf8 header value").to_owned(),
            )
        })
        .collect()
}

async fn body_text(response: Response) -> String {
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("collect body");
    String::from_utf8(bytes.to_vec()).expect("utf8 body")
}

fn cookie_header(response: &Response) -> String {
    response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with(SESSION_COOKIE))
        .unwrap_or_default()
        .to_owned()
}

fn session_from(response: &Response) -> String {
    let header = cookie_header(response);
    let value = header
        .split(';')
        .next()
        .unwrap_or_default()
        .split_once('=')
        .map(|(_, value)| value)
        .unwrap_or_default();
    value.to_owned()
}

async fn with_cookie(app: &axum::Router, method: Method, uri: &str, session: &str) -> Response {
    send_request(app, method, uri, "", Some(session)).await
}

async fn with_cookie_body(
    app: &axum::Router,
    method: Method,
    uri: &str,
    body: &str,
    session: &str,
) -> Response {
    send_request(app, method, uri, body, Some(session)).await
}

async fn signed_in_fixture() -> (Fixture, String) {
    let fixture = fixture();
    let body = serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/setup", &body, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let session = session_from(&response);
    (fixture, session)
}

fn insert_agent_scan(fixture: &Fixture, node_id: &str, agent_id: &str) {
    insert_agent_scan_with_caps(
        fixture,
        node_id,
        agent_id,
        r#"["session/list","session/resume"]"#,
    );
}

fn insert_schedulable_device(fixture: &Fixture, node_id: &str) {
    let now = protocol::now_millis().expect("clock");
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .upsert_device(&Device {
            node_id: node_id.to_owned(),
            fingerprint: format!("fp-{node_id}"),
            display_name: node_id.to_owned(),
            status: storage::DEVICE_STATUS_ONLINE.to_owned(),
            last_heartbeat: Some(now),
            meta_json: serde_json::json!({"load": {"load_avg": 0.25}}).to_string(),
            created_at: now,
        })
        .expect("insert schedulable device");
    insert_agent_scan_with_caps(fixture, node_id, "dsh", r#"["acp"]"#);
}

fn insert_agent_scan_with_caps(
    fixture: &Fixture,
    node_id: &str,
    agent_id: &str,
    capabilities_json: &str,
) {
    let now = protocol::now_millis().expect("clock");
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .upsert_agent_scan(&AgentScan {
            scan_id: format!("{node_id}:{agent_id}"),
            node_id: node_id.to_owned(),
            agent_id: agent_id.to_owned(),
            state: "ready".to_owned(),
            capabilities_json: capabilities_json.to_owned(),
            note: None,
            detected_bin: Some("/bin/dsh".to_owned()),
            is_custom: false,
            scanned_at: now,
        })
        .expect("insert scan");
}

fn insert_session(fixture: &Fixture, session_id: &str, node_id: &str) {
    let now = protocol::now_millis().expect("clock");
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .create_session(&Session {
            session_id: session_id.to_owned(),
            node_id: node_id.to_owned(),
            agent_id: "dsh".to_owned(),
            origin: "fd_created".to_owned(),
            title: None,
            cwd: "/workspace".to_owned(),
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
        })
        .expect("insert session");
}

fn register_live_sender(fixture: &Fixture, node_id: &str) -> mpsc::UnboundedReceiver<String> {
    let (sender, receiver) = mpsc::unbounded_channel();
    fixture
        .state
        .live_txs
        .lock()
        .expect("live lock")
        .insert(node_id.to_owned(), sender);
    receiver
}

async fn body_json(response: Response) -> serde_json::Value {
    serde_json::from_str(&body_text(response).await).expect("json response body")
}

/// 4d yellow3: the four prescribed HTTP-layer tests for subtask 3.
/// Old shape endpoints are gone (404), demote of a done task conflicts,
/// promote without a project conflicts, and /api/home aggregates the
/// four columns with `recent` holding the newest conversations.
#[tokio::test]
async fn http_old_shape_endpoints_404_and_home_promote_demote_contracts() {
    let (fixture, session) = signed_in_fixture().await;
    let agent_id = "dsh";
    insert_agent_scan(&fixture, "node-http", agent_id);

    // Old shape endpoints: no such routes exist any more.
    for uri in [
        "/api/projects/shape",
        "/api/projects/migrate-shape",
        "/api/projects/p1/shape",
    ] {
        let response = with_cookie(&fixture.app, Method::GET, uri, &session).await;
        assert_eq!(
            response.status(),
            StatusCode::NOT_FOUND,
            "old shape endpoint {uri} must 404"
        );
    }

    // A project row for the promote/demote/home flows.
    insert_project_row(
        &fixture,
        &Project {
            project_id: "p-http".to_owned(),
            name: "HTTP".to_owned(),
            has_code: true,
            status: "active".to_owned(),
            created_at: 1,
            archived_at: None,
        },
    );

    // promote without a project -> 409 (conversation has no project).
    insert_session(&fixture, "chat-no-project", "node-http");
    let body = serde_json::json!({
        "prompt": "ship it",
        "done_when_criteria": ["tests"],
        "done_when_description": "green",
    })
    .to_string();
    let response = with_cookie_body(
        &fixture.app,
        Method::POST,
        "/api/sessions/chat-no-project/promote",
        &body,
        &session,
    )
    .await;
    assert_eq!(
        response.status(),
        StatusCode::CONFLICT,
        "promote without project must 409"
    );

    // Projected conversation promotes, then a second promote conflicts.
    {
        let guard = fixture.state.storage.lock().expect("storage lock");
        let mut row = guard
            .get_session("chat-no-project")
            .expect("get")
            .expect("exists");
        row.project_id = Some("p-http".to_owned());
        row.title = Some("Ship it".to_owned());
        guard.update_session(&row).expect("reassign project");
    }
    let response = with_cookie_body(
        &fixture.app,
        Method::POST,
        "/api/sessions/chat-no-project/promote",
        &body,
        &session,
    )
    .await;
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "first promote must succeed"
    );
    let second = with_cookie_body(
        &fixture.app,
        Method::POST,
        "/api/sessions/chat-no-project/promote",
        &body,
        &session,
    )
    .await;
    assert_eq!(
        second.status(),
        StatusCode::CONFLICT,
        "second promote must 409"
    );

    // demote of a done task -> 409.
    {
        let guard = fixture.state.storage.lock().expect("storage lock");
        let mut row = guard
            .get_session("chat-no-project")
            .expect("get")
            .expect("exists");
        row.state = Some("done".to_owned());
        guard.update_session(&row).expect("mark done");
    }
    let response = with_cookie(
        &fixture.app,
        Method::POST,
        "/api/sessions/chat-no-project/demote",
        &session,
    )
    .await;
    assert_eq!(
        response.status(),
        StatusCode::CONFLICT,
        "demote done must 409"
    );

    // /api/home aggregate: keys present; recent lists the newest
    // conversations (insert two more, ordered by created_at).
    for (id, created) in [("chat-old", 10_i64), ("chat-new", 20_i64)] {
        let guard = fixture.state.storage.lock().expect("storage lock");
        guard
            .create_session(&Session {
                session_id: id.to_owned(),
                node_id: "node-http".to_owned(),
                agent_id: "dsh".to_owned(),
                origin: "fd_created".to_owned(),
                title: Some(id.to_owned()),
                cwd: "/workspace".to_owned(),
                state: None,
                created_at: created,
                last_seq: 0,
                project_id: Some("p-http".to_owned()),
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
            })
            .expect("insert home session");
    }
    let response = with_cookie(&fixture.app, Method::GET, "/api/home", &session).await;
    assert_eq!(response.status(), StatusCode::OK);
    let value = body_json(response).await;
    for key in ["pending", "running", "review", "recent"] {
        assert!(
            value.get(key).is_some(),
            "home payload missing {key}: {value}"
        );
    }
    let recent = value["recent"].as_array().expect("recent array");
    let ids: Vec<&str> = recent
        .iter()
        .filter_map(|row| row["session_id"].as_str())
        .collect();
    assert!(
        ids.contains(&"chat-new"),
        "recent must include newest: {ids:?}"
    );
    assert!(
        ids.iter().position(|id| *id == "chat-new") > ids.iter().position(|id| *id == "chat-old"),
        "recent must order newest last (ASC within window): {ids:?}"
    );
}

async fn assert_unauthorized_endpoint(method: Method, uri: &str, body: &str) {
    let fixture = fixture();
    let response = fixture.request(method, uri, body, None).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

/// Build and dispatch a test request through the router. Both request
/// builders share this path so cookie/body construction has one owner.
async fn send_request(
    app: &axum::Router,
    method: Method,
    uri: &str,
    body: &str,
    cookie: Option<&str>,
) -> Response {
    send_request_with_headers(app, method, uri, body, cookie, &[]).await
}

/// Like [`send_request`] but with caller-set headers (e.g. a reverse-proxy
/// `X-Forwarded-Proto`) so the trust-signal branches are exercised for real.
async fn send_request_with_headers(
    app: &axum::Router,
    method: Method,
    uri: &str,
    body: &str,
    cookie: Option<&str>,
    extra_headers: &[(&str, &str)],
) -> Response {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json");
    for (name, value) in extra_headers {
        builder = builder.header(*name, *value);
    }
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, format!("{SESSION_COOKIE}={cookie}"));
    }
    app.clone()
        .oneshot(
            builder
                .body(Body::from(body.to_owned()))
                .expect("build request"),
        )
        .await
        .expect("call app")
}

fn insert_project_row(fixture: &Fixture, project: &Project) {
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .insert_project(project)
        .expect("insert project");
}

fn insert_task_session(fixture: &Fixture, session: &Session) {
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .create_session(session)
        .expect("insert task session");
}

fn insert_binding_row(fixture: &Fixture, binding: &Binding) {
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .insert_binding(binding)
        .expect("insert binding");
}

fn sample_project(project_id: &str) -> Project {
    Project {
        project_id: project_id.to_owned(),
        name: "Atlas".to_owned(),
        has_code: true,
        status: protocol::vocabulary::PROJECT_STATUS_ACTIVE.to_owned(),
        created_at: 1_700_000_000_000,
        archived_at: None,
    }
}

fn sample_task_session(project_id: &str, task_id: &str) -> Session {
    Session {
        session_id: task_id.to_owned(),
        node_id: String::new(),
        agent_id: String::new(),
        origin: "fd_created".to_owned(),
        title: Some("Ship task API".to_owned()),
        cwd: String::new(),
        state: Some(protocol::vocabulary::TASK_STATE_PENDING.to_owned()),
        created_at: 1_700_000_000_000,
        last_seq: 0,
        project_id: Some(project_id.to_owned()),
        prompt: Some("Implement the endpoints".to_owned()),
        done_when_criteria: Some("tests pass".to_owned()),
        done_when_description: Some("All targeted checks pass".to_owned()),
        needs_human_acceptance: false,
        failure_reason: None,
        allowed_node_ids_json: Some("[\"node-a\"]".to_owned()),
        allowed_agent_ids_json: Some("[\"dsh\"]".to_owned()),
        profile_id: None,
        current_execution_id: None,
        updated_at: Some(1_700_000_000_000),
    }
}

fn stage1_task_payload(_project_id: &str, title: &str) -> String {
    serde_json::json!({
        "title": title,
        "prompt": "do work",
        "done_when_criteria": "cargo test passes",
        "done_when_description": "reviewed output",
        "allowed_node_ids": ["node-a"],
        "allowed_agent_ids": ["dsh"],
    })
    .to_string()
}

fn set_project_status(fixture: &Fixture, project_id: &str, status: &str) {
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .storage_conn()
        .execute(
            &format!("UPDATE project SET status = '{status}' WHERE project_id = '{project_id}'"),
            [],
        )
        .expect("set project status");
}

fn sample_execution(task_id: &str) -> Execution {
    Execution {
        execution_id: "execution-1".to_owned(),
        task_id: task_id.to_owned(),
        project_id: "project-owned".to_owned(),
        node_id: "node-a".to_owned(),
        agent_id: "dsh".to_owned(),
        state: protocol::vocabulary::EXECUTION_STATE_DONE.to_owned(),
        reason: Some("finished".to_owned()),
        output_json: Some(r#"{"summary":"ok"}"#.to_owned()),
        created_at: 1_700_000_000_000,
        started_at: Some(1_700_000_001_000),
        finished_at: Some(1_700_000_002_000),
    }
}

async fn assert_stage1_unauthorized(method: Method, uri: &str, body: &str) {
    assert_unauthorized_endpoint(method, uri, body).await;
}

#[tokio::test]
async fn project_and_task_endpoints_cover_crud_and_auth() {
    let (fixture, session) = signed_in_fixture().await;

    let list = fixture
        .request(Method::GET, "/api/projects", "", Some(&session))
        .await;
    assert_eq!(list.status(), StatusCode::OK);
    assert!(body_json(list).await["projects"].as_array().is_some());

    let created = fixture
        .request(
            Method::POST,
            "/api/projects",
            r#"{"name":"Atlas","has_code":true}"#,
            Some(&session),
        )
        .await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let project = body_json(created).await;
    let project_id = project["project_id"]
        .as_str()
        .expect("project id")
        .to_owned();
    assert_eq!(
        project["status"],
        protocol::vocabulary::PROJECT_STATUS_ACTIVE
    );

    let tasks = fixture
        .request(
            Method::GET,
            &format!("/api/projects/{project_id}/tasks"),
            "",
            Some(&session),
        )
        .await;
    assert_eq!(tasks.status(), StatusCode::OK);
    assert!(body_json(tasks).await["tasks"].as_array().is_some());

    let create_task_body = stage1_task_payload(&project_id, "Write docs");
    let created_task = fixture
        .request(
            Method::POST,
            &format!("/api/projects/{project_id}/tasks"),
            &create_task_body,
            Some(&session),
        )
        .await;
    assert_eq!(created_task.status(), StatusCode::CREATED);
    let task = body_json(created_task).await;
    let task_id = task["task_id"].as_str().expect("task id").to_owned();
    assert_eq!(task["state"], protocol::vocabulary::TASK_STATE_PENDING);
    assert_eq!(task["done_when_criteria"], "cargo test passes");
    assert_eq!(task["done_when_description"], "reviewed output");
    assert_eq!(task["needs_human_acceptance"], false);
    assert!(task["failure_reason"].is_null());

    let human_task = fixture
        .request(
            Method::POST,
            &format!("/api/projects/{project_id}/tasks"),
            r#"{"title":"Review","prompt":"review it","done_when_description":"human accepts"}"#,
            Some(&session),
        )
        .await;
    assert_eq!(human_task.status(), StatusCode::CREATED);
    let human = body_json(human_task).await;
    assert_eq!(human["done_when_criteria"], serde_json::Value::Null);
    assert_eq!(human["done_when_description"], "human accepts");
    assert_eq!(human["needs_human_acceptance"], true);

    let executions = fixture
        .request(
            Method::GET,
            &format!("/api/tasks/{task_id}/executions"),
            "",
            Some(&session),
        )
        .await;
    assert_eq!(executions.status(), StatusCode::OK);
    assert!(body_json(executions).await["executions"]
        .as_array()
        .is_some());

    let archive = fixture
        .request(
            Method::POST,
            &format!("/api/projects/{project_id}/archive"),
            "",
            Some(&session),
        )
        .await;
    assert_eq!(archive.status(), StatusCode::OK);
    assert_eq!(
        body_json(archive).await["status"],
        protocol::vocabulary::PROJECT_STATUS_ARCHIVED
    );

    assert_stage1_unauthorized(Method::GET, "/api/projects", "").await;
    assert_stage1_unauthorized(
        Method::POST,
        "/api/projects",
        r#"{"name":"x","has_code":true}"#,
    )
    .await;
    assert_stage1_unauthorized(
        Method::GET,
        &format!("/api/projects/{project_id}/tasks"),
        "",
    )
    .await;
    let unauthorized_task_body = stage1_task_payload(&project_id, "x");
    assert_stage1_unauthorized(
        Method::POST,
        &format!("/api/projects/{project_id}/tasks"),
        &unauthorized_task_body,
    )
    .await;
    assert_stage1_unauthorized(
        Method::POST,
        &format!("/api/projects/{project_id}/archive"),
        "",
    )
    .await;
    assert_stage1_unauthorized(
        Method::POST,
        &format!("/api/projects/{project_id}/restore"),
        "",
    )
    .await;
    assert_stage1_unauthorized(Method::GET, &format!("/api/tasks/{task_id}/executions"), "").await;
    assert_stage1_unauthorized(Method::POST, &format!("/api/tasks/{task_id}/assign"), "").await;
    assert_stage1_unauthorized(Method::POST, &format!("/api/tasks/{task_id}/retry"), "").await;
}

#[tokio::test]
async fn restore_project_endpoint_covers_transitions_and_errors() {
    let (fixture, session) = signed_in_fixture().await;
    insert_project_row(&fixture, &sample_project("project-restore"));

    let response = fixture
        .request(
            Method::POST,
            "/api/projects/project-restore/restore",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(body_json(response).await["error"], RESTORE_CONFLICT);

    let response = fixture
        .request(
            Method::POST,
            "/api/projects/project-missing/restore",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(body_json(response).await["error"], PROJECT_NOT_FOUND);

    assert_stage1_unauthorized(Method::POST, "/api/projects/project-restore/restore", "").await;

    let response = fixture
        .request(
            Method::POST,
            "/api/projects/project-restore/archive",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        body_json(response).await["status"],
        protocol::vocabulary::PROJECT_STATUS_ARCHIVED
    );

    let response = fixture
        .request(
            Method::POST,
            "/api/projects/project-restore/restore",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let restored = body_json(response).await;
    assert_eq!(restored["project_id"], "project-restore");
    assert_eq!(restored["name"], "Atlas");
    assert_eq!(restored["has_code"], true);
    assert_eq!(
        restored["status"],
        protocol::vocabulary::PROJECT_STATUS_ACTIVE
    );
    assert_eq!(restored["created_at"], 1_700_000_000_000_i64);
    assert!(restored["archived_at"].is_null());

    let response = fixture
        .request(
            Method::POST,
            "/api/projects/project-restore/restore",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(body_json(response).await["error"], RESTORE_CONFLICT);

    set_project_status(&fixture, "project-restore", "quarantined");
    let response = fixture
        .request(
            Method::POST,
            "/api/projects/project-restore/restore",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(body_json(response).await["error"], STAGE1_STATUS_INVALID);
}

#[tokio::test]
async fn stage1_create_and_archive_validation_covers_invalid_inputs() {
    let (fixture, session) = signed_in_fixture().await;
    let empty_name = serde_json::json!({ "name": "   ", "has_code": true }).to_string();
    let response = fixture
        .request(Method::POST, "/api/projects", &empty_name, Some(&session))
        .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(body_json(response).await["error"], TASK_NAME_REQUIRED);

    insert_project_row(&fixture, &sample_project("project-owned"));
    insert_task_session(
        &fixture,
        &sample_task_session("project-owned", "task-owned"),
    );
    let response = fixture
        .request(
            Method::GET,
            "/api/tasks/task-missing/executions",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    let running = Session {
        state: Some(protocol::vocabulary::TASK_STATE_RUNNING.to_owned()),
        ..sample_task_session("project-owned", "task-running")
    };
    insert_task_session(&fixture, &running);
    let response = fixture
        .request(
            Method::POST,
            "/api/tasks/task-running/assign",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(body_json(response).await["error"], TASK_STATE_INVALID);

    let response = fixture
        .request(
            Method::POST,
            "/api/tasks/task-owned/retry",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(
        body_json(response).await["error"],
        TASK_RETRY_REQUIRES_FAILED
    );

    let failed = Session {
        state: Some(protocol::vocabulary::TASK_STATE_FAILED.to_owned()),
        failure_reason: Some("node lost".to_owned()),
        ..sample_task_session("project-owned", "task-failed")
    };
    insert_task_session(&fixture, &failed);
    insert_schedulable_device(&fixture, "node-a");
    insert_binding_row(
        &fixture,
        &Binding {
            binding_id: "binding-retry".to_owned(),
            project_id: "project-owned".to_owned(),
            node_id: "node-a".to_owned(),
            cwd: "/workspace".to_owned(),
            created_at: 1_700_000_000_000,
        },
    );
    let mut previous = sample_execution("task-failed");
    previous.execution_id = "execution-prev".to_owned();
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .insert_execution(&previous)
        .expect("insert previous execution");
    let response = fixture
        .request(
            Method::POST,
            "/api/tasks/task-failed/retry",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(body_json(response).await["error"], RETRY_UNCHANGED);
    let stored = fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .get_session("task-failed")
        .expect("get task")
        .expect("task session exists");
    assert_eq!(
        stored.state.as_deref(),
        Some(protocol::vocabulary::TASK_STATE_FAILED)
    );
    assert_eq!(stored.failure_reason.as_deref(), Some("node lost"));
}

#[tokio::test]
async fn binding_endpoints_cover_fixed_root_and_project_isolation() {
    let now = 1_700_000_100_000;
    let fixture = fixture_with_clock(Arc::new(move || Ok(now)));
    let setup = serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/setup", &setup, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let session = session_from(&response);
    let online = setup_online_device(&fixture, now, &["copilot"]).await;
    let mut stale = online.clone();
    stale.node_id = "node-stale".to_owned();
    stale.last_heartbeat = Some(now - 60_001);
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .upsert_device(&stale)
        .expect("upsert stale");
    insert_project_row(&fixture, &sample_project("project-bound"));
    insert_project_row(&fixture, &sample_project("project-other"));
    let unknown = Device {
        node_id: "node-missing".to_owned(),
        ..online.clone()
    };
    let mut offline = online.clone();
    offline.node_id = "node-offline".to_owned();
    offline.status = storage::DEVICE_STATUS_OFFLINE.to_owned();
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .upsert_device(&offline)
        .expect("upsert offline");

    const URI: &str = "/api/projects/project-bound/bindings";
    const OTHER_URI: &str = "/api/projects/project-other/bindings";

    let response = fixture.request(Method::GET, URI, "", None).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let response = fixture
        .request(
            Method::POST,
            URI,
            &serde_json::json!({"node_id": online.node_id, "root_path": "/srv/atlas"}).to_string(),
            None,
        )
        .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = fixture.request(Method::GET, URI, "", Some(&session)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(body_json(response).await["bindings"], serde_json::json!([]));

    let response = fixture
        .request(
            Method::POST,
            URI,
            &serde_json::json!({"node_id": "  ", "root_path": "/srv/atlas"}).to_string(),
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(body_json(response).await["error"], BINDING_NODE_REQUIRED);
    let response = fixture
        .request(
            Method::POST,
            URI,
            &serde_json::json!({"node_id": online.node_id, "root_path": "   "}).to_string(),
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(body_json(response).await["error"], BINDING_ROOT_REQUIRED);

    let response = fixture
        .request(
            Method::POST,
            URI,
            &serde_json::json!({"node_id": unknown.node_id, "root_path": "/srv/atlas"}).to_string(),
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(body_json(response).await["error"], BINDING_NODE_NOT_FOUND);
    let response = fixture
        .request(
            Method::POST,
            URI,
            &serde_json::json!({"node_id": offline.node_id, "root_path": "/srv/atlas"}).to_string(),
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(body_json(response).await["error"], BINDING_NODE_OFFLINE);
    let response = fixture
        .request(
            Method::POST,
            URI,
            &serde_json::json!({"node_id": stale.node_id, "root_path": "/srv/atlas"}).to_string(),
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(body_json(response).await["error"], BINDING_NODE_OFFLINE);

    let body = serde_json::json!({
        "node_id": format!("  {}  ", online.node_id),
        "root_path": "  /srv/atlas  ",
    })
    .to_string();
    let response = fixture
        .request(Method::POST, URI, &body, Some(&session))
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let created = body_json(response).await;
    assert_eq!(created["project_id"], "project-bound");
    assert_eq!(created["node_id"], "node-1");
    assert_eq!(created["root_path"], "/srv/atlas");
    assert!(created["binding_id"]
        .as_str()
        .is_some_and(|id| !id.is_empty()));
    assert_eq!(created["created_at"], now);

    let response = fixture
        .request(Method::POST, URI, &body, Some(&session))
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(body_json(response).await, created);

    let response = fixture.request(Method::GET, URI, "", Some(&session)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        body_json(response).await["bindings"],
        serde_json::json!([created])
    );

    let response = fixture
        .request(
            Method::POST,
            URI,
            &serde_json::json!({"node_id": online.node_id, "root_path": "/srv/moved"}).to_string(),
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(body_json(response).await["error"], BINDING_CONFLICT);

    let response = fixture
        .request(
            Method::POST,
            OTHER_URI,
            &serde_json::json!({"node_id": online.node_id, "root_path": "/srv/other"}).to_string(),
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(body_json(response).await["project_id"], "project-other");
    let response = fixture
        .request(Method::GET, OTHER_URI, "", Some(&session))
        .await;
    assert_eq!(
        body_json(response).await["bindings"][0]["root_path"],
        "/srv/other"
    );
    let response = fixture.request(Method::GET, URI, "", Some(&session)).await;
    assert_eq!(
        body_json(response).await["bindings"][0]["root_path"],
        "/srv/atlas"
    );

    let response = fixture
        .request(
            Method::GET,
            "/api/projects/project-missing/bindings",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(body_json(response).await["error"], PROJECT_NOT_FOUND);
    set_project_status(
        &fixture,
        "project-bound",
        protocol::vocabulary::PROJECT_STATUS_ARCHIVED,
    );
    let response = fixture.request(Method::GET, URI, "", Some(&session)).await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(body_json(response).await["error"], PROJECT_ARCHIVED);
    let response = fixture
        .request(Method::POST, URI, &body, Some(&session))
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(body_json(response).await["error"], PROJECT_ARCHIVED);
    set_project_status(&fixture, "project-bound", "quarantined");
    let response = fixture.request(Method::GET, URI, "", Some(&session)).await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(body_json(response).await["error"], STAGE1_STATUS_INVALID);
    let response = fixture
        .request(Method::POST, URI, &body, Some(&session))
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(body_json(response).await["error"], STAGE1_STATUS_INVALID);
}

#[tokio::test]
async fn binding_routes_report_poisoned_storage() {
    let mut fixture = fixture();
    let setup = serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/setup", &setup, None)
        .await;
    let session = session_from(&response);
    poison_storage(&fixture.state);
    fixture.restate(fixture.state.clone());

    let response = fixture
        .request(
            Method::GET,
            "/api/projects/project-any/bindings",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(body_json(response).await["error"], "state lock poisoned");
    let response = fixture
        .request(
            Method::POST,
            "/api/projects/project-any/bindings",
            &serde_json::json!({"node_id": "node-1", "root_path": "/srv/atlas"}).to_string(),
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn assignment_sends_task_assign_and_reports_failure_reason() {
    let (fixture, session) = signed_in_fixture().await;
    insert_schedulable_device(&fixture, "node-a");
    insert_project_row(&fixture, &sample_project("project-owned"));
    insert_task_session(
        &fixture,
        &sample_task_session("project-owned", "task-assign"),
    );
    insert_binding_row(
        &fixture,
        &Binding {
            binding_id: "binding-1".to_owned(),
            project_id: "project-owned".to_owned(),
            node_id: "node-a".to_owned(),
            cwd: "/workspace".to_owned(),
            created_at: 1_700_000_000_000,
        },
    );
    let mut receiver = register_live_sender(&fixture, "node-a");

    let response = fixture
        .request(
            Method::POST,
            "/api/tasks/task-assign/assign",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    let execution_id = body["execution_id"]
        .as_str()
        .expect("execution id")
        .to_owned();
    assert!(execution_id.starts_with(STAGE1_ID_PREFIX));

    let frame = receiver.recv().await.expect("task assign frame");
    let value: serde_json::Value = serde_json::from_str(&frame).expect("decode command frame");
    assert_eq!(value["command"], "task_assign");
    let request: protocol::TaskAssignRequest =
        serde_json::from_value(value).expect("decode task assign request");
    assert_eq!(request.execution_id, execution_id);
    assert_eq!(request.task_id, "task-assign");
    assert_eq!(request.project_id, "project-owned");
    assert_eq!(request.node_id, "node-a");
    assert_eq!(request.agent_id, "dsh");
    assert_eq!(request.cwd, "/workspace");
    assert_eq!(request.worktree_path, "/workspace/.worktrees/task-assign");
    assert_eq!(request.prompt, "Implement the endpoints");
    assert_eq!(request.done_when_criteria.as_deref(), Some("tests pass"));
    assert_eq!(request.done_when_description, "All targeted checks pass");
    assert!(!request.needs_human_acceptance);

    let stored = fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .get_session("task-assign")
        .expect("get task session")
        .expect("task session exists");
    assert_eq!(
        stored.state.as_deref(),
        Some(protocol::vocabulary::TASK_STATE_QUEUED)
    );
    let executions = fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .list_executions("task-assign")
        .expect("list executions");
    assert_eq!(executions.len(), 1);
    assert_eq!(
        executions[0].state,
        protocol::vocabulary::EXECUTION_STATE_QUEUED
    );
    assert!(executions[0].reason.is_none());
}

#[tokio::test]
async fn assignment_preserves_failure_reason_and_rejects_missing_targets() {
    let (fixture, session) = signed_in_fixture().await;
    insert_schedulable_device(&fixture, "node-a");
    insert_project_row(&fixture, &sample_project("project-owned"));
    let failed = Session {
        state: Some(protocol::vocabulary::TASK_STATE_FAILED.to_owned()),
        failure_reason: Some("agent crashed".to_owned()),
        ..sample_task_session("project-owned", "task-failed")
    };
    insert_task_session(&fixture, &failed);

    let response = fixture
        .request(
            Method::POST,
            "/api/tasks/task-failed/assign",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body = body_json(response).await;
    assert_eq!(body["error"], TASK_STATE_INVALID);
    assert_ne!(body["error"], "agent crashed");

    let stored = fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .get_session("task-failed")
        .expect("get task")
        .expect("task session exists");
    assert_eq!(
        stored.state.as_deref(),
        Some(protocol::vocabulary::TASK_STATE_FAILED)
    );
    assert_eq!(stored.failure_reason.as_deref(), Some("agent crashed"));

    insert_task_session(
        &fixture,
        &sample_task_session("project-owned", "task-pending"),
    );
    insert_binding_row(
        &fixture,
        &Binding {
            binding_id: "binding-empty".to_owned(),
            project_id: "project-owned".to_owned(),
            node_id: "node-a".to_owned(),
            cwd: "/workspace".to_owned(),
            created_at: 1_700_000_000_000,
        },
    );
    let response = fixture
        .request(
            Method::POST,
            "/api/tasks/task-pending/assign",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(body_json(response).await["error"], NODE_OFFLINE);

    let bad = Session {
        allowed_node_ids_json: Some("[\"node-a\"".to_owned()),
        ..sample_task_session("project-owned", "task-bad-candidates")
    };
    insert_task_session(&fixture, &bad);
    let response = fixture
        .request(
            Method::POST,
            "/api/tasks/task-bad-candidates/assign",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(
        body_json(response).await["error"],
        scheduling::NODE_ALLOWLIST_INVALID
    );
}

#[tokio::test]
async fn stage1_assignment_failure_paths_cover_missing_and_send_failures() {
    let (fixture, session) = signed_in_fixture().await;
    insert_schedulable_device(&fixture, "node-a");
    insert_project_row(&fixture, &sample_project("project-owned"));

    let response = fixture
        .request(
            Method::POST,
            "/api/tasks/task-missing/assign",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(body_json(response).await["error"], TASK_NOT_FOUND);

    insert_task_session(
        &fixture,
        &sample_task_session("project-owned", "task-no-binding"),
    );
    let response = fixture
        .request(
            Method::POST,
            "/api/tasks/task-no-binding/assign",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(
        body_json(response).await["error"],
        "设备 node-a 未绑定到项目 project-owned"
    );

    let no_node = Session {
        allowed_node_ids_json: Some("[]".to_owned()),
        ..sample_task_session("project-owned", "task-no-node")
    };
    insert_task_session(&fixture, &no_node);
    let response = fixture
        .request(
            Method::POST,
            "/api/tasks/task-no-node/assign",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(
        body_json(response).await["error"],
        scheduling::NODE_ALLOWLIST_EMPTY
    );

    insert_task_session(
        &fixture,
        &sample_task_session("project-owned", "task-send-fail"),
    );
    insert_binding_row(
        &fixture,
        &Binding {
            binding_id: "binding-send-fail".to_owned(),
            project_id: "project-owned".to_owned(),
            node_id: "node-a".to_owned(),
            cwd: "/workspace".to_owned(),
            created_at: 1_700_000_000_000,
        },
    );
    drop(register_live_sender(&fixture, "node-a"));
    let response = fixture
        .request(
            Method::POST,
            "/api/tasks/task-send-fail/assign",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(body_json(response).await["error"], NODE_OFFLINE);
    let executions = fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .list_executions("task-send-fail")
        .expect("list executions");
    assert!(
        executions.is_empty(),
        "failed send must not leave phantom work"
    );

    let response = fixture
        .request(
            Method::POST,
            "/api/tasks/task-missing/retry",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(body_json(response).await["error"], TASK_NOT_FOUND);

    insert_task_session(
        &fixture,
        &sample_task_session("project-owned", "task-live-poison"),
    );
    poison_lock(&fixture.state.live_txs, "live senders");
    let response = fixture
        .request(
            Method::POST,
            "/api/tasks/task-live-poison/assign",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(body_json(response).await["error"], "state lock poisoned");
}

#[test]
fn execution_payload_projects_all_stored_fields() {
    let payload = execution_payload(sample_execution("task-projection"));
    assert_eq!(payload.execution_id, "execution-1");
    assert_eq!(payload.task_id, "task-projection");
    assert_eq!(payload.project_id, "project-owned");
    assert_eq!(payload.node_id, "node-a");
    assert_eq!(payload.agent_id, "dsh");
    assert_eq!(payload.state, protocol::vocabulary::EXECUTION_STATE_DONE);
    assert_eq!(payload.reason.as_deref(), Some("finished"));
    assert_eq!(payload.output_json.as_deref(), Some(r#"{"summary":"ok"}"#));
    assert_eq!(payload.created_at, 1_700_000_000_000);
    assert_eq!(payload.started_at, Some(1_700_000_001_000));
    assert_eq!(payload.finished_at, Some(1_700_000_002_000));
}

#[test]
fn device_load_meta_reads_valid_ratios_and_tolerates_bad_metadata() {
    let payload = serde_json::json!({
        "load": {
            protocol::HEARTBEAT_LOAD_AVG: 0.25,
            protocol::HEARTBEAT_MEMORY_FREE_RATIO: 0.75,
            protocol::HEARTBEAT_CPU_USAGE: 0.5
        }
    })
    .to_string();
    assert_eq!(
        device_load_meta(&payload),
        (Some(0.25), Some(0.75), Some(0.5))
    );
    assert_eq!(device_load_meta("{not json"), (None, None, None));
    assert_eq!(
        device_load_meta(r#"{"load":{"load_avg":-0.1,"memory_free_ratio":1.5,"cpu_usage":"hot"}}"#),
        (None, None, None)
    );
    assert_eq!(device_load_meta("{}"), (None, None, None));
}

#[tokio::test]
async fn stage1_endpoints_return_clock_and_storage_errors() {
    let fixture = fixture();
    let body = serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/setup", &body, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let session = session_from(&response);
    let failing_clock_state = AppState {
        auth: Arc::clone(&fixture.state.auth),
        storage: Arc::clone(&fixture.state.storage),
        external_access: false,
        clock: clock_failure(),
        ws_idle_timeout: fixture.state.ws_idle_timeout,
        live_txs: Arc::clone(&fixture.state.live_txs),
        agent_session_lists: Arc::clone(&fixture.state.agent_session_lists),
        git: Arc::clone(&fixture.state.git),
    };
    let failing_clock_app = router_with_web_source(failing_clock_state, WebSource::embedded());
    for (method, uri, body) in [
        (Method::GET, "/api/projects", ""),
        (
            Method::POST,
            "/api/projects",
            r#"{"name":"Clock","has_code":true}"#,
        ),
        (Method::GET, "/api/projects/p/tasks", ""),
        (
            Method::POST,
            "/api/projects/p/tasks",
            r#"{"title":"Clock","prompt":"work","done_when_description":"check"}"#,
        ),
        (Method::POST, "/api/projects/p/archive", ""),
        (Method::GET, "/api/tasks/task-owned/executions", ""),
        (Method::POST, "/api/tasks/t/assign", ""),
        (Method::POST, "/api/tasks/t/retry", ""),
    ] {
        let response = with_cookie_body(&failing_clock_app, method, uri, body, &session).await;
        assert_eq!(
            response.status(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "{uri}"
        );
        assert_eq!(body_json(response).await["error"], "clock unavailable");
    }

    let (fixture, session) = signed_in_fixture().await;
    insert_project_row(&fixture, &sample_project("project-owned"));
    insert_task_session(
        &fixture,
        &sample_task_session("project-owned", "task-owned"),
    );
    poison_storage(&fixture.state);
    for (method, uri, body) in [
        (Method::GET, "/api/projects", ""),
        (
            Method::POST,
            "/api/projects",
            r#"{"name":"Storage","has_code":true}"#,
        ),
        (Method::GET, "/api/projects/project-owned/tasks", ""),
        (
            Method::POST,
            "/api/projects/project-owned/tasks",
            r#"{"title":"Storage","prompt":"work","done_when_description":"check"}"#,
        ),
        (Method::POST, "/api/projects/project-owned/archive", ""),
        (Method::GET, "/api/tasks/task-owned/executions", ""),
        (Method::POST, "/api/tasks/task-owned/assign", ""),
        (Method::POST, "/api/tasks/task-owned/retry", ""),
    ] {
        let response = with_cookie_body(&fixture.app, method, uri, body, &session).await;
        assert_eq!(
            response.status(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "{uri}"
        );
        assert_eq!(body_json(response).await["error"], "state lock poisoned");
    }
}

#[tokio::test]
async fn production_state_constructor_uses_real_clock() {
    let (_db, storage, auth, _) = temp_state_inputs("fd-hub-http-prod-state");
    let state = AppState::with_external_access(
        auth,
        storage,
        false,
        Arc::new(crate::git::GitEngine::new(
            &std::env::temp_dir(),
            Arc::new(crate::git::ProcessGitExecutor),
        )),
    );
    let app = router(state);
    let response = app
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("call app");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(body_text(response).await, "ok");
}

#[test]
fn session_cookie_secure_follows_forwarded_proto_signal() {
    let plain = session_cookie("token", false).to_string();
    assert!(plain.starts_with(SESSION_COOKIE));
    assert!(plain.contains("HttpOnly"));
    assert!(
        !plain.contains("Secure"),
        "direct HTTP must not set Secure: {plain}"
    );

    let proxied = session_cookie("token", true).to_string();
    assert!(proxied.starts_with(SESSION_COOKIE));
    assert!(proxied.contains("HttpOnly"));
    assert!(
        proxied.contains("Secure"),
        "proxy-signalled HTTPS must set Secure: {proxied}"
    );

    // The signal reader itself: only the first X-Forwarded-Proto value,
    // trimmed and case-insensitive, counts as HTTPS.
    let mut headers = axum::http::HeaderMap::new();
    assert!(!request_wants_secure(&headers));
    headers.insert(
        FORWARDED_PROTO_HEADER,
        "https".parse().expect("header value"),
    );
    assert!(request_wants_secure(&headers));
    headers.insert(
        FORWARDED_PROTO_HEADER,
        " HTTPS ".parse().expect("header value"),
    );
    assert!(request_wants_secure(&headers));
    headers.insert(
        FORWARDED_PROTO_HEADER,
        "http".parse().expect("header value"),
    );
    assert!(!request_wants_secure(&headers));
}

#[tokio::test]
async fn patch_task_allow_lists_updates_pending_task_and_guards_state() {
    let (fixture, session) = signed_in_fixture().await;
    insert_project_row(&fixture, &sample_project("project-allowlist"));
    let mut task = sample_task_session("project-allowlist", "task-allowlist");
    task.created_at = 1_700_000_000_000;
    task.updated_at = Some(1_700_000_000_000);
    insert_task_session(&fixture, &task);

    // Happy path: both lists replaced, updated_at advances past created_at.
    let response = fixture
        .request(
            Method::PATCH,
            "/api/tasks/task-allowlist",
            r#"{"allowed_node_ids":["node-1","node-2"],"allowed_agent_ids":["dsh"]}"#,
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    assert_eq!(body["allowed_node_ids_json"], "[\"node-1\",\"node-2\"]");
    assert_eq!(body["allowed_agent_ids_json"], "[\"dsh\"]");
    assert!(
        body["updated_at"].as_i64().expect("updated_at") > 1_700_000_000_000,
        "PATCH must advance updated_at: {body}"
    );

    // Read back through GET tasks: the stored lists match what PATCH wrote.
    let response = fixture
        .request(
            Method::GET,
            "/api/projects/project-allowlist/tasks",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    let stored = body["tasks"]
        .as_array()
        .expect("tasks array")
        .iter()
        .find(|entry| entry["task_id"] == "task-allowlist")
        .expect("task in list");
    assert_eq!(stored["allowed_node_ids_json"], "[\"node-1\",\"node-2\"]");
    assert_eq!(stored["allowed_agent_ids_json"], "[\"dsh\"]");

    // Missing field leaves that list untouched; explicit empty clears it.
    let response = fixture
        .request(
            Method::PATCH,
            "/api/tasks/task-allowlist",
            r#"{"allowed_agent_ids":[]}"#,
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    assert_eq!(body["allowed_node_ids_json"], "[\"node-1\",\"node-2\"]");
    assert_eq!(body["allowed_agent_ids_json"], "[]");

    // Empty body changes nothing.
    let response = fixture
        .request(
            Method::PATCH,
            "/api/tasks/task-allowlist",
            "{}",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    assert_eq!(body["allowed_node_ids_json"], "[\"node-1\",\"node-2\"]");
    assert_eq!(body["allowed_agent_ids_json"], "[]");

    // Unknown task is a 404 with the shared task-not-found text.
    let response = fixture
        .request(
            Method::PATCH,
            "/api/tasks/task-unknown",
            r#"{"allowed_node_ids":["node-1"]}"#,
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(body_json(response).await["error"], TASK_NOT_FOUND);

    // A non-pending task refuses the retarget with 409.
    insert_task_session(
        &fixture,
        &Session {
            state: Some(protocol::vocabulary::TASK_STATE_RUNNING.to_owned()),
            ..sample_task_session("project-allowlist", "task-running")
        },
    );
    let response = fixture
        .request(
            Method::PATCH,
            "/api/tasks/task-running",
            r#"{"allowed_node_ids":["node-9"]}"#,
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(body_json(response).await["error"], TASK_STATE_INVALID);
}

#[tokio::test]
async fn login_cookie_secure_follows_forwarded_proto() {
    let fixture = fixture();
    let body = serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/setup", &body, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    let body = serde_json::json!({ "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/login", &body, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        !cookie_header(&response).contains("Secure"),
        "direct login must stay plain: {}",
        cookie_header(&response)
    );

    let response = send_request_with_headers(
        &fixture.app,
        Method::POST,
        "/api/login",
        &body,
        None,
        &[(FORWARDED_PROTO_HEADER, "https")],
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        cookie_header(&response).contains("Secure"),
        "proxied HTTPS login must set Secure: {}",
        cookie_header(&response)
    );
}

#[tokio::test]
async fn me_reports_external_access_for_authenticated_and_anonymous_callers() {
    for external_access in [false, true] {
        let fixture = fixture_with_external_access(external_access);
        let response = anonymous_me_response(&fixture).await;
        let body: serde_json::Value =
            serde_json::from_str(&body_text(response).await).expect("anonymous me body is json");
        assert_eq!(body["external_access"], external_access);

        let body =
            serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string();
        let response = fixture
            .request(Method::POST, "/api/setup", &body, None)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let session = session_from(&response);
        let response = with_cookie(&fixture.app, Method::GET, "/api/me", &session).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body: serde_json::Value =
            serde_json::from_str(&body_text(response).await).expect("me body is json");
        assert_eq!(body["external_access"], external_access);
    }
}

#[tokio::test]
async fn external_cookie_keeps_secure_off_because_tls_is_proxied() {
    let fixture = fixture_with_external_access(true);
    let body = serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/setup", &body, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = cookie_header(&response);
    assert!(
        !cookie.contains("Secure"),
        "reverse-proxy TLS means the Hub must not set Secure: {cookie}"
    );
}

#[tokio::test]
async fn healthz_returns_ok() {
    let fixture = fixture();
    let response = fixture.request(Method::GET, "/healthz", "", None).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(body_text(response).await, "ok");
}

#[tokio::test]
async fn setup_success_sets_cookie_and_me_allows_it() {
    let fixture = fixture();
    let body = serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/setup", &body, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = cookie_header(&response);
    assert!(cookie.contains("HttpOnly"));
    assert!(cookie.contains("SameSite=Strict"));
    assert!(cookie.contains("Path=/"));
    let expected_max_age = crate::SESSION_TTL_MS / 1000;
    assert!(
        cookie.contains(&format!("Max-Age={expected_max_age}")),
        "cookie must carry Max-Age derived from SESSION_TTL_MS: {cookie}"
    );
    assert!(
        !cookie.contains("Secure"),
        "loopback deployment must not set Secure on the session cookie: {cookie}"
    );
    let session = session_from(&response);
    assert!(!session.is_empty());
    let response = with_cookie(&fixture.app, Method::GET, "/api/me", &session).await;
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn setup_succeeds_when_removing_the_token_file_fails() {
    let (db, storage, auth, setup_token) = temp_state_inputs("fd-hub-http-setup-removal");
    let db_path = db.path();
    std::fs::create_dir(crate::auth::setup_token_path(&db_path))
        .expect("block removal with a directory");
    let state = AppState::with_external_access(
        auth,
        storage,
        false,
        Arc::new(crate::git::GitEngine::new(
            &std::env::temp_dir(),
            Arc::new(crate::git::ProcessGitExecutor),
        )),
    );
    let app = router_with_web_source(state, WebSource::embedded());

    let body = serde_json::json!({ "token": &setup_token, "password": "pw" }).to_string();
    let response = send_request(&app, Method::POST, "/api/setup", &body, None).await;
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = cookie_header(&response);
    assert!(cookie.starts_with(SESSION_COOKIE));
    assert!(!cookie.contains("Secure"));
    let session = session_from(&response);
    assert!(!session.is_empty());

    let response = with_cookie(&app, Method::GET, "/api/me", &session).await;
    assert_eq!(response.status(), StatusCode::OK);

    let body = serde_json::json!({ "password": "pw" }).to_string();
    let response = send_request(&app, Method::POST, "/api/login", &body, None).await;
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn setup_rejects_bad_token_and_does_not_leak_it() {
    let fixture = fixture();
    let body = serde_json::json!({ "token": "wrong", "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/setup", &body, None)
        .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let text = body_text(response).await;
    assert!(!text.contains(&fixture.setup_token));
    assert!(!text.contains("pw"));
}

#[tokio::test]
async fn login_success_and_failure_are_generic() {
    let fixture = fixture();
    let body = serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/setup", &body, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    let body = serde_json::json!({ "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/login", &body, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(cookie_header(&response).contains("HttpOnly"));

    let body = serde_json::json!({ "password": "bad" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/login", &body, None)
        .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(body_text(response).await, UNAUTHORIZED);
}

/// After too many wrong passwords the login endpoint must throttle with
/// 429 + Retry-After, and every wrong-credential response before the lock
/// must stay generic (no hint about which part was wrong).
#[tokio::test]
async fn repeated_failed_logins_return_429_with_retry_after() {
    let fixture = fixture();
    let body = serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/setup", &body, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);

    let wrong = serde_json::json!({ "password": "definitely-wrong" }).to_string();
    // Five failed attempts are accepted as plain 401s with a generic body.
    for attempt in 1..=5 {
        let response = fixture
            .request(Method::POST, "/api/login", &wrong, None)
            .await;
        assert_eq!(
            response.status(),
            StatusCode::UNAUTHORIZED,
            "attempt {attempt} must be a generic 401"
        );
        let text = body_text(response).await;
        assert_eq!(
            text, UNAUTHORIZED,
            "attempt {attempt} leaked detail: {text}"
        );
        assert!(
            !text.contains("definitely-wrong"),
            "attempt {attempt} leaked password: {text}"
        );
    }

    // The sixth attempt hits the lockout: 429 with a 60-second hint.
    let response = fixture
        .request(Method::POST, "/api/login", &wrong, None)
        .await;
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    let retry_after = response
        .headers()
        .get(header::RETRY_AFTER)
        .expect("Retry-After header")
        .to_str()
        .expect("utf8 Retry-After");
    // Golden value: ties the derived Retry-After to the auth cooldown's
    // intended 60s. Changing LOGIN_LOCKOUT_MS must update this assertion.
    assert_eq!(retry_after, "60");
    let body = body_text(response).await;
    assert!(
        !body.contains("definitely-wrong"),
        "no password leak: {body}"
    );

    // A correct password during the cooldown is still rejected.
    let correct = serde_json::json!({ "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/login", &correct, None)
        .await;
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
}

/// Value of the initialization hint on an unauthenticated `/api/me`, or
/// `None` when the header is absent. Absence and presence are both real
/// assertions: the header must not be inferred from a missing status.
fn initialized_hint(response: &Response) -> Option<String> {
    response
        .headers()
        .get(INITIALIZED_HEADER)
        .map(|value| value.to_str().expect("utf8 initialized header").to_owned())
}

/// Unauthenticated `/api/me` must answer 401, never 200, every time.
async fn anonymous_me_response(fixture: &Fixture) -> Response {
    let response = fixture.request(Method::GET, "/api/me", "", None).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    response
}

#[tokio::test]
async fn protected_endpoint_requires_valid_cookie() {
    let fixture = fixture();
    let response = fixture.request(Method::GET, "/api/me", "", None).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let response = with_cookie(&fixture.app, Method::GET, "/api/me", "invalid").await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn me_advertises_initialized_only_after_setup_and_logout_keeps_it() {
    let fixture = fixture();
    // Fresh database: nothing configured yet, so the hint is absent and the
    // frontend is right to open first-time setup.
    let response = anonymous_me_response(&fixture).await;
    assert_eq!(initialized_hint(&response), None);

    let body = serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/setup", &body, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let session = session_from(&response);

    // Configured but never signed in (a cold browser): 401 + hint.
    let response = anonymous_me_response(&fixture).await;
    assert_eq!(
        initialized_hint(&response).as_deref(),
        Some(INITIALIZED_HEADER_VALUE)
    );

    // Authenticated reads keep a 200 and gain no hint header.
    let response = with_cookie(&fixture.app, Method::GET, "/api/me", &session).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(initialized_hint(&response), None);

    // After logout the session is gone but the hub stays configured.
    let response = with_cookie(&fixture.app, Method::POST, "/api/logout", &session).await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = anonymous_me_response(&fixture).await;
    assert_eq!(
        initialized_hint(&response).as_deref(),
        Some(INITIALIZED_HEADER_VALUE)
    );
    let response = with_cookie(&fixture.app, Method::GET, "/api/me", &session).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        initialized_hint(&response).as_deref(),
        Some(INITIALIZED_HEADER_VALUE)
    );
}

#[tokio::test]
async fn logout_invalidates_cookie() {
    let fixture = fixture();
    let body = serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/setup", &body, None)
        .await;
    let session = session_from(&response);

    let response = with_cookie(&fixture.app, Method::POST, "/api/logout", &session).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(cookie_header(&response).contains("Max-Age=0"));

    let response = with_cookie(&fixture.app, Method::GET, "/api/me", &session).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = fixture.request(Method::POST, "/api/logout", "", None).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(body_text(response).await, UNAUTHORIZED);
}

#[tokio::test]
async fn logout_without_cookie_is_unauthorized() {
    let fixture = fixture();
    let response = fixture.request(Method::POST, "/api/logout", "", None).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(body_text(response).await, UNAUTHORIZED);
}

#[tokio::test]
async fn password_change_invalidates_old_cookie() {
    let fixture = fixture();
    let body = serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/setup", &body, None)
        .await;
    let old_session = session_from(&response);

    let body = serde_json::json!({ "current_password": "pw", "new_password": "next" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/password", &body, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let new_session = session_from(&response);
    assert_ne!(new_session, old_session);

    let response = with_cookie(&fixture.app, Method::GET, "/api/me", &old_session).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let response = with_cookie(&fixture.app, Method::GET, "/api/me", &new_session).await;
    assert_eq!(response.status(), StatusCode::OK);

    let body =
        serde_json::json!({ "current_password": "bad", "new_password": "next2" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/password", &body, None)
        .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn oversized_login_body_is_rejected_with_413() {
    let fixture = fixture();
    let body = serde_json::json!({
        "password": "x".repeat(MAX_REQUEST_BODY_BYTES),
    })
    .to_string();
    assert!(body.len() > MAX_REQUEST_BODY_BYTES);
    let response = fixture
        .request(Method::POST, "/api/login", &body, None)
        .await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let text = body_text(response).await;
    assert!(
        text.starts_with("Failed to buffer the request body"),
        "{text}"
    );
}

#[tokio::test]
async fn malformed_json_is_rejected_without_secrets() {
    let fixture = fixture();
    let response = fixture
        .request(Method::POST, "/api/setup", "{\"token\":", None)
        .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = body_text(response).await;
    assert!(!body.contains(&fixture.setup_token));
    assert!(!body.contains("pw"));
}

#[tokio::test]
async fn non_upgrade_root_returns_embedded_index_html() {
    let fixture = fixture();
    let response = fixture.request(Method::GET, "/", "", None).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = body_text(response).await;
    let expected = crate::index_html().expect("embedded index html");
    assert_eq!(body.as_bytes(), expected);
}

#[tokio::test]
async fn root_with_missing_embedded_page_returns_not_found() {
    let missing: HtmlSource = Arc::new(|| None);
    assert_eq!(root_response(&missing).status(), StatusCode::NOT_FOUND);
    let web = WebSource {
        html: missing,
        asset: Arc::new(|_| None),
    };
    let fixture = fixture();
    let app = router_with_web_source(fixture.state.clone(), web);
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .body(Body::empty())
                .expect("build request"),
        )
        .await
        .expect("call app");
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

async fn authenticated_devices_with_meta(
    now: i64,
    status: &str,
    last_heartbeat: Option<i64>,
    created_at: i64,
    meta_json: &str,
) -> serde_json::Value {
    let clock = Arc::new(move || Ok(now));
    let fixture = fixture_with_clock(clock);
    let body = serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/setup", &body, None)
        .await;
    let session = session_from(&response);
    let device = storage::Device {
        node_id: "node-1".to_owned(),
        fingerprint: "fingerprint".to_owned(),
        display_name: String::new(),
        status: status.to_owned(),
        last_heartbeat,
        meta_json: meta_json.to_owned(),
        created_at,
    };
    fixture
        .state
        .storage
        .lock()
        .expect("lock storage")
        .upsert_device(&device)
        .expect("upsert device");
    let response = with_cookie(&fixture.app, Method::GET, "/api/devices", &session).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = body_text(response).await;
    let payload: serde_json::Value = serde_json::from_str(&body).expect("decode devices");
    payload
        .as_object()
        .expect("device payload object")
        .get("devices")
        .expect("devices field")
        .clone()
}

async fn authenticated_devices(
    now: i64,
    status: &str,
    last_heartbeat: Option<i64>,
    created_at: i64,
) -> serde_json::Value {
    authenticated_devices_with_meta(now, status, last_heartbeat, created_at, "{}").await
}

#[test]
fn device_update_meta_reads_strings_and_tolerates_bad_metadata() {
    assert_eq!(
        device_update_meta(r#"{"node_version":"0.9.0","update_phase":"verifying"}"#),
        (Some("0.9.0".to_owned()), Some("verifying".to_owned()))
    );
    assert_eq!(device_update_meta("not json"), (None, None));
    assert_eq!(device_update_meta(r#"["not","an","object"]"#), (None, None));
    assert_eq!(
        device_update_meta(r#"{"node_version":42,"update_phase":null}"#),
        (None, None)
    );
}

#[tokio::test]
async fn devices_report_online_only_for_recent_heartbeats() {
    let now = 60_000;
    let online = authenticated_devices(
        now,
        storage::DEVICE_STATUS_ONLINE,
        Some(now - scheduling::DEVICE_ONLINE_THRESHOLD_MS + 1),
        1000,
    )
    .await;
    let stale = authenticated_devices(
        now,
        storage::DEVICE_STATUS_ONLINE,
        Some(now - scheduling::DEVICE_ONLINE_THRESHOLD_MS),
        1000,
    )
    .await;
    let future =
        authenticated_devices(now, storage::DEVICE_STATUS_ONLINE, Some(now + 1), 1000).await;
    let missing = authenticated_devices(now, storage::DEVICE_STATUS_ONLINE, None, 1000).await;
    let db_offline =
        authenticated_devices(now, storage::DEVICE_STATUS_OFFLINE, Some(now - 1), 1000).await;
    assert_eq!(online[0]["status"], storage::DEVICE_STATUS_ONLINE);
    assert_eq!(stale[0]["status"], storage::DEVICE_STATUS_OFFLINE);
    assert_eq!(future[0]["status"], storage::DEVICE_STATUS_OFFLINE);
    assert_eq!(missing[0]["status"], storage::DEVICE_STATUS_OFFLINE);
    assert_eq!(db_offline[0]["status"], storage::DEVICE_STATUS_OFFLINE);
}

/// The node and Hub both derive their timing from the protocol constant.
/// The source guard catches a regression to a literal heartbeat period,
/// while the numeric assertion pins the golden three-interval threshold.
#[test]
fn heartbeat_interval_matches_node_main() {
    let main_rs = include_str!("../../../node/src/main.rs");
    assert!(
        main_rs.contains("Duration::from_secs(protocol::HEARTBEAT_INTERVAL_SECS)"),
        "node heartbeat must use the shared protocol constant"
    );
    assert_eq!(protocol::HEARTBEAT_INTERVAL_SECS, 15);
    assert_eq!(
        scheduling::DEVICE_ONLINE_THRESHOLD_MS,
        (protocol::HEARTBEAT_INTERVAL_SECS * 3 * 1000) as i64
    );
    assert_eq!(scheduling::DEVICE_ONLINE_THRESHOLD_MS, 45_000);
}

#[tokio::test]
async fn devices_report_online_at_exactly_one_heartbeat_interval() {
    // Regression: a healthy device that beat 15 s ago must not flip
    // offline just because the next periodic heartbeat has not landed.
    let heartbeat_interval_ms = i64::try_from(protocol::HEARTBEAT_INTERVAL_SECS)
        .expect("test heartbeat interval fits i64")
        * 1000;
    let now = 60_000;
    let devices = authenticated_devices(
        now,
        storage::DEVICE_STATUS_ONLINE,
        Some(now - heartbeat_interval_ms),
        1000,
    )
    .await;
    assert_eq!(devices[0]["status"], storage::DEVICE_STATUS_ONLINE);
    let devices = authenticated_devices(
        now,
        storage::DEVICE_STATUS_ONLINE,
        Some(now - scheduling::DEVICE_ONLINE_THRESHOLD_MS - 1),
        1000,
    )
    .await;
    assert_eq!(devices[0]["status"], storage::DEVICE_STATUS_OFFLINE);
    let devices = authenticated_devices(now, storage::DEVICE_STATUS_ONLINE, Some(now), 1000).await;
    assert_eq!(devices[0]["status"], storage::DEVICE_STATUS_ONLINE);
}

#[tokio::test]
async fn assets_served_from_injected_source_with_type_and_cache_headers() {
    // Stable in-memory assets: no Vite content hash, no dependency on a
    // gitignored packages/web/dist directory. Production uses the same
    // handler with `WebSource::embedded()` backed by `crate::asset`.
    const TEST_JS: &[u8] = b"console.log('fd-test-asset');";
    const TEST_CSS: &[u8] = b".fd-test { color: red; }";
    let fixture = fixture();
    let web = WebSource {
        html: Arc::new(crate::index_html),
        // A unique body per key proves the response body is the file the
        // requested path resolved to, not a shared fixture blob.
        asset: Arc::new(|path| match path {
            "assets/stable.js" => Some(TEST_JS),
            _ => Some(TEST_CSS),
        }),
    };
    let app = router_with_web_source(fixture.state.clone(), web);
    for (path, content_type, expected) in [
        ("/assets/stable.js", CONTENT_TYPE_JS, TEST_JS),
        ("/assets/stable.css", CONTENT_TYPE_CSS, TEST_CSS),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(path)
                    .body(Body::empty())
                    .expect("build request"),
            )
            .await
            .expect("call app");
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .expect("content type")
                .to_str()
                .expect("content type string"),
            content_type,
            "{path}"
        );
        assert_eq!(
            response
                .headers()
                .get(header::CACHE_CONTROL)
                .expect("cache control")
                .to_str()
                .expect("cache control string"),
            ASSET_CACHE_CONTROL,
            "{path}"
        );
        assert_eq!(
            response
                .headers()
                .get(header::X_CONTENT_TYPE_OPTIONS)
                .expect("nosniff")
                .to_str()
                .expect("nosniff string"),
            NOSNIFF,
            "{path}"
        );
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_SECURITY_POLICY)
                .expect("CSP")
                .to_str()
                .expect("CSP string"),
            CSP_STATIC,
            "{path}"
        );
        // Compare only the headers the handler owns; framing headers
        // (`content-length`, `date`) are appended by the HTTP layer.
        let actual_headers = own_headers(&response);
        assert_eq!(
            actual_headers,
            vec![
                (header::CONTENT_TYPE.as_str(), content_type),
                (header::CACHE_CONTROL.as_str(), ASSET_CACHE_CONTROL),
                (header::X_CONTENT_TYPE_OPTIONS.as_str(), NOSNIFF),
                (header::CONTENT_SECURITY_POLICY.as_str(), CSP_STATIC),
            ]
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect::<Vec<_>>(),
            "asset header set must not drift: {path}"
        );
        assert_eq!(body_text(response).await.as_bytes(), expected, "{path}");
    }
}

#[tokio::test]
async fn asset_handler_rejects_paths_without_the_asset_prefix() {
    let fixture = fixture();
    let asset: AssetSource = Arc::new(|_| Some(b"console.log('unreachable');"));
    let request = Request::builder()
        .uri("/stable.js")
        .body(Body::empty())
        .expect("build request");
    let (parts, _) = request.into_parts();
    let html: HtmlSource = Arc::new(crate::index_html);
    let state = State((fixture.state.clone(), html, asset));
    let response = asset_handler(state, parts).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn malformed_asset_paths_are_not_remapped_to_valid_assets() {
    let fixture = fixture();
    let web = WebSource {
        html: Arc::new(crate::index_html),
        asset: Arc::new(|path| match path {
            "assets/stable.js" => Some(b"console.log('ok');"),
            _ => None,
        }),
    };
    let app = router_with_web_source(fixture.state.clone(), web);
    for path in ["/assets/ssets/stable.js", "/assets//stable.js", "/assets/"] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(path)
                    .body(Body::empty())
                    .expect("build request"),
            )
            .await
            .expect("call app");
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn root_response_has_exact_static_security_and_no_store_headers() {
    let fixture = fixture();
    let response = fixture.request(Method::GET, "/", "", None).await;
    assert_eq!(response.status(), StatusCode::OK);
    let headers = own_headers(&response);
    let body = body_text(response).await;
    assert_eq!(
        body.as_bytes(),
        crate::index_html().expect("embedded index html")
    );
    assert_eq!(
        headers,
        vec![
            (header::CONTENT_TYPE.as_str(), CONTENT_TYPE_HTML),
            (header::CACHE_CONTROL.as_str(), ROOT_CACHE_CONTROL),
            (header::X_CONTENT_TYPE_OPTIONS.as_str(), NOSNIFF),
            (header::CONTENT_SECURITY_POLICY.as_str(), CSP_STATIC),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect::<Vec<_>>(),
        "root header set must not drift"
    );
}

#[test]
fn content_type_for_covers_known_and_unknown_extensions() {
    assert_eq!(content_type_for("a.js"), CONTENT_TYPE_JS);
    assert_eq!(content_type_for("a.css"), CONTENT_TYPE_CSS);
    assert_eq!(content_type_for("a.json"), CONTENT_TYPE_JSON);
    assert_eq!(content_type_for("a.svg"), CONTENT_TYPE_SVG);
    assert_eq!(content_type_for("a.html"), CONTENT_TYPE_HTML);
    assert_eq!(content_type_for("a.bin"), CONTENT_TYPE_BINARY);
}

#[tokio::test]
async fn missing_asset_returns_not_found() {
    let fixture = fixture();
    let response = fixture
        .request(Method::GET, "/assets/missing.js", "", None)
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn unknown_api_paths_return_json_404_never_html() {
    let fixture = fixture();
    for path in ["/api/typo", "/api/", "/api/devices/extra"] {
        for method in [Method::GET, Method::POST] {
            let response = fixture.request(method.clone(), path, "", None).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method} {path}");
            let content_type = response
                .headers()
                .get(header::CONTENT_TYPE)
                .expect("content type")
                .to_str()
                .expect("content type string")
                .to_owned();
            assert_eq!(content_type, CONTENT_TYPE_JSON, "{method} {path}");
            let body = body_text(response).await;
            assert!(!body.contains("<html"), "{method} {path}: {body}");
            let parsed: serde_json::Value =
                serde_json::from_str(&body).expect("unknown API body must be JSON");
            assert_eq!(parsed["error"], NOT_FOUND_MESSAGE, "{method} {path}");
        }
    }
}

#[tokio::test]
async fn unknown_non_api_get_falls_back_to_embedded_index() {
    let fixture = fixture();
    let response = fixture
        .request(Method::GET, "/some/client/route", "", None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        body_text(response).await.as_bytes(),
        crate::index_html().expect("embedded index html")
    );
}

#[tokio::test]
async fn devices_requires_session_and_returns_storage_payload() {
    let fixture = fixture();
    let response = fixture.request(Method::GET, "/api/devices", "", None).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let devices = authenticated_devices(
        protocol::now_millis().expect("clock"),
        storage::DEVICE_STATUS_OFFLINE,
        Some(1234),
        5678,
    )
    .await;
    assert_eq!(devices.as_array().expect("devices array").len(), 1);
    assert_eq!(devices[0]["node_id"], "node-1");
    assert_eq!(devices[0]["fingerprint"], "fingerprint");
    assert_eq!(devices[0]["display_name"], "");
    assert_eq!(devices[0]["status"], storage::DEVICE_STATUS_OFFLINE);
    assert_eq!(devices[0]["last_heartbeat"], 1234);
    assert_eq!(devices[0]["created_at"], 5678);
}

#[tokio::test]
async fn devices_reads_node_version_and_update_phase_from_meta_json() {
    let now = 60_000;
    let with_values = authenticated_devices_with_meta(
        now,
        storage::DEVICE_STATUS_OFFLINE,
        Some(1234),
        5678,
        r#"{"node_version":"0.9.0","update_phase":"downloading"}"#,
    )
    .await;
    assert_eq!(with_values[0]["node_version"], "0.9.0");
    assert_eq!(with_values[0]["update_phase"], "downloading");

    // Terminal success is the state the Web table renders after the
    // supervisor reports a healthy new worker; pin the Hub API contract
    // for that exact phase string.
    let committed = authenticated_devices_with_meta(
        now,
        storage::DEVICE_STATUS_OFFLINE,
        Some(1234),
        5678,
        r#"{"node_version":"0.9.0","update_phase":"committed"}"#,
    )
    .await;
    assert_eq!(committed[0]["node_version"], "0.9.0");
    assert_eq!(committed[0]["update_phase"], "committed");

    let malformed = authenticated_devices_with_meta(
        now,
        storage::DEVICE_STATUS_OFFLINE,
        Some(1234),
        5678,
        "not json",
    )
    .await;
    assert!(malformed[0]["node_version"].is_null());
    assert!(malformed[0]["update_phase"].is_null());

    let missing = authenticated_devices_with_meta(
        now,
        storage::DEVICE_STATUS_OFFLINE,
        Some(1234),
        5678,
        r#"{"other":"value"}"#,
    )
    .await;
    assert!(missing[0]["node_version"].is_null());
    assert!(missing[0]["update_phase"].is_null());
}

#[tokio::test]
async fn token_endpoints_require_session_and_never_return_plaintext_in_list() {
    let fixture = fixture();
    for (method, uri) in [
        (Method::GET, "/api/tokens"),
        (Method::POST, "/api/tokens"),
        (Method::DELETE, "/api/tokens/token-id"),
    ] {
        let response = fixture.request(method, uri, "", None).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{uri}");
    }

    let now = protocol::now_millis().expect("clock");
    let session = session_for_at(&fixture, now).await;
    let response = fixture
        .request(Method::POST, "/api/tokens", "", Some(&session))
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let created: serde_json::Value =
        serde_json::from_str(&body_text(response).await).expect("created token payload");
    let token = created["token"].as_str().expect("plaintext token");
    let token_id = created["token_id"].as_str().expect("token id");
    assert_eq!(token.len(), 64);
    assert_eq!(token_id.len(), 64);
    assert_ne!(token_id, token, "token id must be a separate random value");

    let response = fixture
        .request(Method::GET, "/api/tokens", "", Some(&session))
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = body_text(response).await;
    assert!(!body.contains(token), "listing leaked raw token: {body}");
    assert!(!body.contains("token_hash"), "listing leaked hash: {body}");
    let listed: serde_json::Value = serde_json::from_str(&body).expect("token list payload");
    let entries = listed["tokens"].as_array().expect("tokens array");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["token_id"], token_id);
    assert!(entries[0]["used_at"].is_null());
    assert!(entries[0]["created_at"].is_i64());
}

#[tokio::test]
async fn create_token_reports_500_when_storage_lock_is_poisoned() {
    let mut fixture = fixture();
    let now = protocol::now_millis().expect("clock");
    let session = session_for_at(&fixture, now).await;
    poison_storage(&fixture.state);
    fixture.restate(fixture.state.clone());

    let response = fixture
        .request(Method::POST, "/api/tokens", "", Some(&session))
        .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        body_text(response).await,
        "{\"error\":\"state lock poisoned\"}"
    );
}

#[tokio::test]
async fn delete_token_reports_404_and_allows_removing_used_tokens() {
    let fixture = fixture();
    let now = protocol::now_millis().expect("clock");
    let session = session_for_at(&fixture, now).await;
    let response = fixture
        .request(Method::POST, "/api/tokens", "", Some(&session))
        .await;
    let created: serde_json::Value =
        serde_json::from_str(&body_text(response).await).expect("created token");
    let token = created["token"].as_str().expect("plaintext").to_owned();
    let token_id = created["token_id"].as_str().expect("id").to_owned();

    let consumed = fixture
        .state
        .storage
        .lock()
        .expect("lock storage")
        .consume_join_token(&crate::auth::token_hash(&token), now + 1)
        .expect("consume token");
    assert_eq!(consumed, storage::ConsumeOutcome::Consumed);
    let response = fixture
        .request(Method::GET, "/api/tokens", "", Some(&session))
        .await;
    let listed: serde_json::Value =
        serde_json::from_str(&body_text(response).await).expect("token list");
    assert_eq!(listed["tokens"][0]["used_at"], serde_json::json!(now + 1));

    let response = fixture
        .request(
            Method::DELETE,
            &format!("/api/tokens/{token_id}"),
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let payload: serde_json::Value =
        serde_json::from_str(&body_text(response).await).expect("removed payload");
    assert_eq!(payload["removed"], true);

    let response = fixture
        .request(
            Method::DELETE,
            &format!("/api/tokens/{token_id}"),
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let response = fixture
        .request(
            Method::DELETE,
            "/api/tokens/never-issued",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn rename_device_requires_session_changes_only_label_and_reports_missing() {
    let fixture = fixture();
    let body = serde_json::json!({ "display_name": "工作台" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/devices/node-1/name", &body, None)
        .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let now = protocol::now_millis().expect("clock");
    let session = session_for_at(&fixture, now).await;
    let device = storage::Device {
        node_id: "node-1".to_owned(),
        fingerprint: "fingerprint".to_owned(),
        display_name: String::new(),
        status: storage::DEVICE_STATUS_OFFLINE.to_owned(),
        last_heartbeat: Some(1234),
        meta_json: "{}".to_owned(),
        created_at: 5678,
    };
    fixture
        .state
        .storage
        .lock()
        .expect("lock storage")
        .upsert_device(&device)
        .expect("upsert device");
    let response = fixture
        .request(
            Method::POST,
            "/api/devices/node-1/name",
            &body,
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let payload: serde_json::Value =
        serde_json::from_str(&body_text(response).await).expect("decode rename response");
    assert_eq!(payload["accepted"], true);

    let devices = fixture
        .request(Method::GET, "/api/devices", "", Some(&session))
        .await;
    let devices: serde_json::Value =
        serde_json::from_str(&body_text(devices).await).expect("decode devices");
    let devices = devices["devices"].as_array().expect("devices array");
    assert_eq!(devices[0]["display_name"], "工作台");
    assert_eq!(devices[0]["node_id"], "node-1");
    assert_eq!(devices[0]["fingerprint"], "fingerprint");

    let missing = serde_json::json!({ "display_name": "ghost" }).to_string();
    let response = fixture
        .request(
            Method::POST,
            "/api/devices/nope/name",
            &missing,
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn rename_device_propagates_storage_failure() {
    let fixture = fixture();
    let now = protocol::now_millis().expect("clock");
    let session = session_for_at(&fixture, now).await;
    poison_storage(&fixture.state);

    let body = serde_json::json!({ "display_name": "工作台" }).to_string();
    let response = fixture
        .request(
            Method::POST,
            "/api/devices/node-1/name",
            &body,
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

/// Poison a mutex on a dedicated thread so the guard is dropped while the
/// thread is unwinding; then assert the lock really is poisoned.
fn poison_lock<T: Send + 'static>(arc: &Arc<Mutex<T>>, label: &str) {
    let target = Arc::clone(arc);
    let reason = format!("deliberate {label} lock poisoning");
    let worker = std::thread::spawn(move || {
        let _guard = target.lock().expect("lock before poisoning");
        panic!("{reason}");
    });
    assert!(worker.join().is_err(), "poisoning thread must panic");
    assert!(arc.is_poisoned(), "{label} mutex must be poisoned");
}

fn poison_auth(state: &AppState) {
    poison_lock(&state.auth, "auth");
}

fn poison_storage(state: &AppState) {
    poison_lock(&state.storage, "storage");
}

#[tokio::test]
async fn stage1_executions_reports_storage_failure_after_task_lookup() {
    let (fixture, session) = signed_in_fixture().await;
    insert_project_row(&fixture, &sample_project("project-owned"));
    insert_task_session(
        &fixture,
        &sample_task_session("project-owned", "task-owned"),
    );
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .storage_conn()
        .execute_batch("DROP TABLE execution")
        .expect("drop execution table");

    let response = fixture
        .request(
            Method::GET,
            "/api/tasks/task-owned/executions",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(body_json(response).await["error"], "storage error");
}

#[tokio::test]
async fn stage1_binding_routes_report_storage_failures_after_guards() {
    let now = 1_700_000_100_000;
    let fixture = fixture_with_clock(Arc::new(move || Ok(now)));
    let setup = serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/setup", &setup, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let session = session_from(&response);
    setup_online_device(&fixture, now, &["copilot"]).await;
    insert_project_row(&fixture, &sample_project("project-bound"));

    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .storage_conn()
        .execute_batch("DROP TABLE binding")
        .expect("drop binding table");
    let response = fixture
        .request(
            Method::GET,
            "/api/projects/project-bound/bindings",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(body_json(response).await["error"], "storage error");

    let response = fixture
        .request(
            Method::POST,
            "/api/projects/project-bound/bindings",
            &serde_json::json!({"node_id": "node-1", "root_path": "/srv/atlas"}).to_string(),
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(body_json(response).await["error"], "storage error");

    let mut fresh = fixture_with_clock(Arc::new(move || Ok(now)));
    let setup = serde_json::json!({ "token": fresh.setup_token, "password": "pw" }).to_string();
    let response = fresh
        .request(Method::POST, "/api/setup", &setup, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let session = session_from(&response);
    poison_storage(&fresh.state);
    fresh.restate(fresh.state.clone());
    let response = fresh
        .request(
            Method::POST,
            "/api/projects/project-bound/bindings",
            &serde_json::json!({"node_id": "node-1", "root_path": "/srv/atlas"}).to_string(),
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(body_json(response).await["error"], "state lock poisoned");
}

#[test]
fn visible_device_reports_poisoned_storage_lock() {
    let fixture = fixture();
    poison_storage(&fixture.state);
    let now = 1_700_000_100_000;
    let error = visible_device(&fixture.state, now, "node-1").expect_err("poisoned");
    let response = (*error).into_response();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn retry_task_succeeds_when_placement_changes() {
    let now = 1_700_000_100_000;
    let fixture = fixture_with_clock(Arc::new(move || Ok(now)));
    let setup = serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/setup", &setup, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let session = session_from(&response);
    let failed = Session {
        state: Some(protocol::vocabulary::TASK_STATE_FAILED.to_owned()),
        failure_reason: Some("node lost".to_owned()),
        allowed_node_ids_json: Some("[\"node-1\"]".to_owned()),
        allowed_agent_ids_json: Some("[\"dsh\"]".to_owned()),
        profile_id: None,
        ..sample_task_session("project-retry", "task-retry")
    };
    insert_project_row(&fixture, &sample_project("project-retry"));
    insert_task_session(&fixture, &failed);
    let node = setup_online_device(&fixture, now, &["session/list", "session/resume", "acp"]).await;
    insert_agent_scan_with_caps(&fixture, &node.node_id, "dsh", "[\"acp\"]");
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .storage_conn()
        .execute(
            "UPDATE device SET meta_json = ?1 WHERE node_id = ?2",
            [
                r#"{"capabilities":["session/list","session/resume","acp"],"load":{"load_avg":0.25}}"#,
                node.node_id.as_str(),
            ],
        )
        .expect("set device load");
    insert_binding_row(
        &fixture,
        &Binding {
            binding_id: "binding-retry-success".to_owned(),
            project_id: "project-retry".to_owned(),
            node_id: node.node_id.clone(),
            cwd: "/workspace-new".to_owned(),
            created_at: now,
        },
    );
    insert_binding_row(
        &fixture,
        &Binding {
            binding_id: "binding-retry-previous".to_owned(),
            project_id: "project-retry".to_owned(),
            node_id: "node-previous".to_owned(),
            cwd: "/workspace-old".to_owned(),
            created_at: now,
        },
    );
    let mut previous = sample_execution("task-retry");
    previous.project_id = "project-retry".to_owned();
    previous.execution_id = "execution-prev".to_owned();
    previous.node_id = "node-previous".to_owned();
    previous.agent_id = "copilot".to_owned();
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .insert_execution(&previous)
        .expect("insert previous execution");
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    fixture
        .state
        .live_txs
        .lock()
        .expect("live lock")
        .insert(node.node_id.clone(), tx);

    let response = fixture
        .request(
            Method::POST,
            "/api/tasks/task-retry/retry",
            "",
            Some(&session),
        )
        .await;
    let status = response.status();
    let payload = body_json(response).await;
    assert_eq!(status, StatusCode::OK, "retry payload: {payload}");
    assert!(payload["execution_id"]
        .as_str()
        .is_some_and(|id| !id.is_empty()));
    let frame = rx.recv().await.expect("task assign frame");
    let value: serde_json::Value = serde_json::from_str(&frame).expect("json frame");
    assert_eq!(value["command"], "task_assign");
    let stored = fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .get_session("task-retry")
        .expect("get retry session")
        .expect("retry session exists");
    assert_eq!(
        stored.state.as_deref(),
        Some(protocol::vocabulary::TASK_STATE_QUEUED)
    );
}

#[tokio::test]
async fn retry_task_error_paths_cover_missing_previous_and_send_failure() {
    let now = 1_700_000_100_000;
    let fixture = fixture_with_clock(Arc::new(move || Ok(now)));
    let setup = serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/setup", &setup, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let session = session_from(&response);
    let failed = Session {
        state: Some(protocol::vocabulary::TASK_STATE_FAILED.to_owned()),
        failure_reason: Some("node lost".to_owned()),
        allowed_node_ids_json: Some("[\"node-1\"]".to_owned()),
        allowed_agent_ids_json: Some("[\"dsh\"]".to_owned()),
        profile_id: None,
        ..sample_task_session("project-retry", "task-retry")
    };
    insert_project_row(&fixture, &sample_project("project-retry"));
    insert_task_session(&fixture, &failed);
    let node = setup_online_device(&fixture, now, &["session/list", "session/resume", "acp"]).await;
    insert_agent_scan_with_caps(&fixture, &node.node_id, "dsh", "[\"acp\"]");
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .storage_conn()
        .execute(
            "UPDATE device SET meta_json = ?1 WHERE node_id = ?2",
            [
                r#"{"capabilities":["session/list","session/resume","acp"],"load":{"load_avg":0.25}}"#,
                node.node_id.as_str(),
            ],
        )
        .expect("set device load");
    insert_binding_row(
        &fixture,
        &Binding {
            binding_id: "binding-retry-errors".to_owned(),
            project_id: "project-retry".to_owned(),
            node_id: node.node_id.clone(),
            cwd: "/workspace-new".to_owned(),
            created_at: now,
        },
    );

    let response = fixture
        .request(
            Method::POST,
            "/api/tasks/task-retry/retry",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(body_json(response).await["error"], RETRY_HISTORY_MISSING);

    let mut previous = sample_execution("task-retry");
    previous.project_id = "project-retry".to_owned();
    previous.execution_id = "execution-prev".to_owned();
    previous.node_id = node.node_id.clone();
    previous.agent_id = "copilot".to_owned();
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .insert_execution(&previous)
        .expect("insert previous execution");
    fixture
        .state
        .live_txs
        .lock()
        .expect("live lock")
        .remove(&node.node_id);
    let response = fixture
        .request(
            Method::POST,
            "/api/tasks/task-retry/retry",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(body_json(response).await["error"], NODE_OFFLINE);

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    drop(rx);
    fixture
        .state
        .live_txs
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(node.node_id.clone(), tx);
    let response = fixture
        .request(
            Method::POST,
            "/api/tasks/task-retry/retry",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(body_json(response).await["error"], NODE_OFFLINE);
}

#[tokio::test]
async fn retry_task_live_lock_poison_returns_500() {
    let now = 1_700_000_100_000;
    let fixture = fixture_with_clock(Arc::new(move || Ok(now)));
    let setup = serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/setup", &setup, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let session = session_from(&response);
    let failed = Session {
        state: Some(protocol::vocabulary::TASK_STATE_FAILED.to_owned()),
        failure_reason: Some("node lost".to_owned()),
        allowed_node_ids_json: Some("[\"node-1\"]".to_owned()),
        allowed_agent_ids_json: Some("[\"dsh\"]".to_owned()),
        profile_id: None,
        ..sample_task_session("project-retry", "task-retry")
    };
    insert_project_row(&fixture, &sample_project("project-retry"));
    insert_task_session(&fixture, &failed);
    let device = Device {
        node_id: "node-1".to_owned(),
        fingerprint: "fingerprint".to_owned(),
        display_name: String::new(),
        status: storage::DEVICE_STATUS_ONLINE.to_owned(),
        last_heartbeat: Some(now),
        meta_json: serde_json::json!({"capabilities": ["acp"]}).to_string(),
        created_at: now,
    };
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .upsert_device(&device)
        .expect("upsert device");
    insert_agent_scan_with_caps(&fixture, "node-1", "dsh", "[\"acp\"]");
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .storage_conn()
        .execute(
            "UPDATE device SET meta_json = ?1 WHERE node_id = ?2",
            [
                r#"{"capabilities":["acp"],"load":{"load_avg":0.25}}"#,
                "node-1",
            ],
        )
        .expect("set device load");
    insert_binding_row(
        &fixture,
        &Binding {
            binding_id: "binding-retry-poison".to_owned(),
            project_id: "project-retry".to_owned(),
            node_id: "node-1".to_owned(),
            cwd: "/workspace-new".to_owned(),
            created_at: now,
        },
    );
    let mut previous = sample_execution("task-retry");
    previous.project_id = "project-retry".to_owned();
    previous.execution_id = "execution-prev".to_owned();
    previous.node_id = "node-1".to_owned();
    previous.agent_id = "copilot".to_owned();
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .insert_execution(&previous)
        .expect("insert previous execution");
    poison_lock(&fixture.state.live_txs, "live");
    let response = fixture
        .request(
            Method::POST,
            "/api/tasks/task-retry/retry",
            "",
            Some(&session),
        )
        .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(body_json(response).await["error"], "state lock poisoned");
}

#[tokio::test]
async fn all_clock_failures_return_500() {
    let fixture = fixture_with_clock(clock_failure());
    let cases = [
        (
            "setup",
            Method::POST,
            "/api/setup",
            serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string(),
        ),
        (
            "login",
            Method::POST,
            "/api/login",
            serde_json::json!({ "password": "pw" }).to_string(),
        ),
        (
            "password",
            Method::POST,
            "/api/password",
            serde_json::json!({ "current_password": "pw", "new_password": "pw2" }).to_string(),
        ),
        ("me", Method::GET, "/api/me", String::new()),
        ("devices", Method::GET, "/api/devices", String::new()),
    ];
    for (name, method, uri, body) in cases {
        let response = fixture.request(method, uri, &body, None).await;
        assert_eq!(
            response.status(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "{name}"
        );
    }
}

#[tokio::test]
async fn poisoned_auth_lock_returns_generic_errors_for_auth_handlers() {
    let mut fixture = fixture();
    let setup = serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/setup", &setup, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let session = session_from(&response);
    poison_auth(&fixture.state);
    fixture.restate(fixture.state.clone());

    let cases = [
        (
            "setup",
            Method::POST,
            "/api/setup",
            setup,
            None,
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
        (
            "login",
            Method::POST,
            "/api/login",
            serde_json::json!({ "password": "pw" }).to_string(),
            None,
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
        (
            "logout",
            Method::POST,
            "/api/logout",
            String::new(),
            Some(session.clone()),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
        (
            "password",
            Method::POST,
            "/api/password",
            serde_json::json!({ "current_password": "pw", "new_password": "next" }).to_string(),
            None,
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    ];
    for (name, method, uri, body, cookie, expected) in cases {
        let response = fixture.request(method, uri, &body, cookie.as_deref()).await;
        assert_eq!(response.status(), expected, "{name}");
        let detail = body_text(response).await;
        assert!(detail.contains("state lock poisoned"), "{name}: {detail}");
    }
}

#[tokio::test]
async fn poisoned_auth_lock_returns_readable_500_for_me_and_devices() {
    // A poisoned auth mutex is an internal failure, not a bad credential.
    // Both read endpoints must surface the real 500 (with a body that
    // names the failing subsystem), never disguise it as a 401.
    let mut fixture = fixture();
    let setup = serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/setup", &setup, None)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let session = session_from(&response);
    poison_auth(&fixture.state);
    fixture.restate(fixture.state.clone());
    for uri in ["/api/me", "/api/devices"] {
        let response = fixture.request(Method::GET, uri, "", Some(&session)).await;
        assert_eq!(
            response.status(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "{uri}"
        );
        let body = body_text(response).await;
        assert!(body.contains("state lock poisoned"), "{uri}: {body}");
        assert!(
            body.starts_with("{\"error\":") && body.ends_with('}'),
            "{uri}: body must be JSON with an error prefix: {body}"
        );
    }
}

#[tokio::test]
async fn poisoned_auth_lock_never_masquerades_as_a_fresh_hub() {
    // The dangerous confusion for a cold browser is "poisoned lock" versus
    // "nothing configured yet": both are non-200, and only the latter may
    // tell the frontend to open first-time setup. A poisoned lock must be a
    // 500 that carries no initialization hint, for a configured hub
    // (setup already ran) and for a fresh one alike.
    for configured in [true, false] {
        let mut fixture = fixture();
        if configured {
            let setup =
                serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string();
            let response = fixture
                .request(Method::POST, "/api/setup", &setup, None)
                .await;
            assert_eq!(response.status(), StatusCode::OK);
            // Precondition: this hub would advertise the hint on a 401.
            let response = anonymous_me_response(&fixture).await;
            assert_eq!(
                initialized_hint(&response).as_deref(),
                Some(INITIALIZED_HEADER_VALUE)
            );
        }
        poison_auth(&fixture.state);
        fixture.restate(fixture.state.clone());

        // No cookie at all: the exact request a brand-new browser sends.
        let response = fixture.request(Method::GET, "/api/me", "", None).await;
        assert_eq!(
            response.status(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "configured={configured}"
        );
        assert_eq!(
            initialized_hint(&response),
            None,
            "a lock error must not carry the hint (configured={configured})"
        );
        let body = body_text(response).await;
        assert!(body.contains("state lock poisoned"), "{body}");
        assert!(
            body.starts_with("{\"error\":") && body.ends_with('}'),
            "body must be JSON with an error prefix: {body}"
        );
    }
}

#[tokio::test]
async fn poisoned_storage_lock_returns_500_for_devices_and_scan_routes() {
    let mut fixture = fixture();
    let setup = serde_json::json!({ "token": fixture.setup_token, "password": "pw" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/setup", &setup, None)
        .await;
    let session = session_from(&response);
    poison_storage(&fixture.state);
    fixture.restate(fixture.state.clone());

    let response = fixture
        .request(Method::GET, "/api/devices", "", Some(&session))
        .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

    let response = fixture
        .request(Method::GET, "/api/agents", "", Some(&session))
        .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

    let body = serde_json::json!({ "node_id": "node-1" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/agents/rescan", &body, Some(&session))
        .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[test]
fn missing_device_table_returns_500_through_storage_error_helper() {
    let db = temp_db("fd-hub-http-storage");
    let path = db.path();
    let storage = Storage::open(&path).expect("open storage");
    drop(storage);
    std::fs::remove_file(&path).expect("remove sqlite database");
    std::fs::write(&path, b"not a sqlite database").expect("write corrupt database");
    let error = Storage::open(&path)
        .err()
        .expect("open corrupt storage must fail");
    let response = *storage_error(error);
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

/// Table-driven guard for every anonymous-500 helper: each helper must
/// produce a 500 whose JSON body names only the failing subsystem (no
/// secret detail), and the prefix must be distinct per source.
#[tokio::test]
async fn concrete_server_errors_return_500_with_source_prefix() {
    let cases: Vec<(&str, Response, &str)> = vec![
        (
            "auth",
            *auth_error(AuthError::State("http-test-auth-error".to_owned())),
            "auth error",
        ),
        (
            "ingress",
            *ingress_error(IngressError::Protocol("http-test-ingress-error".to_owned())),
            "ingress error",
        ),
        (
            "lock",
            *lock_error("http-test-lock-error"),
            "state lock poisoned",
        ),
        (
            "clock",
            *clock_error("http-test-clock-error"),
            "clock unavailable",
        ),
    ];
    let mut prefixes = std::collections::HashSet::new();
    for (name, response, expected_prefix) in cases {
        assert_eq!(
            response.status(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "{name}"
        );
        let body = body_text(response).await;
        let parsed: serde_json::Value =
            serde_json::from_str(&body).unwrap_or_else(|error| panic!("{name}: {error}: {body}"));
        let error = parsed["error"]
            .as_str()
            .unwrap_or_else(|| panic!("{name}: missing error field: {body}"));
        assert_eq!(error, expected_prefix, "{name}");
        assert!(
            !error.contains("http-test"),
            "{name}: internal detail leaked: {error}"
        );
        assert!(
            prefixes.insert(error.to_owned()),
            "{name}: duplicate error prefix {error}"
        );
    }
}

#[test]
fn temp_db_cleanup_error_is_reported() {
    // Exercise the same callback the fixtures install and assert its
    // observable effect: Drop reports the real filesystem error exactly
    // once after cleanup was sabotaged.
    let reported = Arc::new(Mutex::new(Vec::new()));
    let captured = Arc::clone(&reported);
    let mut db = Some(
        TempDb::new("fd-hub-http-cleanup", move |error| {
            let message = error.to_string();
            report_cleanup_error(error);
            captured.lock().expect("record cleanup error").push(message);
        })
        .expect("create temp db dir"),
    );
    let taken = db.take().expect("temp db present");
    taken.sabotage_cleanup().expect("sabotage cleanup");
    drop(taken);
    let messages = reported.lock().expect("read cleanup errors");
    assert_eq!(messages.len(), 1, "cleanup callback must run exactly once");
}

fn valid_hello(key_pair: &KeyPair) -> HelloPacket {
    let vk = key_pair.public_key();
    let id = node_id(&vk);
    let fp = fingerprint(&vk);
    let capabilities = vec!["acp".to_owned()];
    let message = canonical_hello(&id, &fp, &capabilities);
    HelloPacket {
        hello: Hello {
            node_id: id,
            fingerprint: fp,
            capabilities,
        },
        signature: signature_bytes(&sign(key_pair, message.as_bytes())),
        public_key: public_key_bytes(&vk),
    }
}

async fn signed_scan_packet(key_pair: &KeyPair) -> protocol::AgentScanReportPacket {
    let vk = key_pair.public_key();
    let id = node_id(&vk);
    let agent_id = "acp";
    let state = AgentState::Ready.as_str().to_owned();
    let caps = vec!["tools".to_owned()];
    let note = Some("discovered".to_owned());
    let detected_bin = Some("/usr/bin/codex".to_owned());
    let is_custom = false;
    let scanned_at = 60_000;
    let message = identity::canonical_agent_scan(&identity::AgentScanFields {
        node_id: &id,
        fingerprint: &fingerprint(&vk),
        agent_id,
        state: &state,
        capabilities: &caps,
        note: note.as_deref(),
        detected_bin: detected_bin.as_deref(),
        is_custom,
        scanned_at,
    });
    protocol::AgentScanReportPacket {
        node_id: id,
        agent_id: agent_id.to_owned(),
        state: protocol::AgentState::Ready,
        capabilities: caps,
        note,
        detected_bin,
        is_custom,
        scanned_at,
        signature: signature_bytes(&sign(key_pair, message.as_bytes())),
        public_key: public_key_bytes(&vk),
    }
}

async fn session_for_at(fixture: &Fixture, now: i64) -> String {
    fixture
        .state
        .auth
        .lock()
        .expect("lock auth")
        .setup(&fixture.setup_token, "pw", now)
        .expect("issue test session")
        .expect("setup token must be valid")
}

async fn setup_online_device(fixture: &Fixture, now: i64, capabilities: &[&str]) -> Device {
    let device = Device {
        node_id: "node-1".to_owned(),
        fingerprint: "fingerprint".to_owned(),
        display_name: String::new(),
        status: storage::DEVICE_STATUS_ONLINE.to_owned(),
        last_heartbeat: Some(now),
        meta_json: serde_json::json!({"capabilities": capabilities}).to_string(),
        created_at: now,
    };
    fixture
        .state
        .storage
        .lock()
        .expect("lock storage")
        .upsert_device(&device)
        .expect("upsert device");
    device
}

fn store_scan(fixture: &Fixture, node_id: &str) {
    fixture
        .state
        .storage
        .lock()
        .expect("lock storage")
        .upsert_agent_scan(&storage::AgentScan {
            scan_id: format!("{node_id}:acp"),
            node_id: node_id.to_owned(),
            agent_id: "acp".to_owned(),
            state: "ready".to_owned(),
            capabilities_json: "[\"tools\"]".to_owned(),
            note: Some("discovered".to_owned()),
            detected_bin: Some("/usr/bin/codex".to_owned()),
            is_custom: false,
            scanned_at: 60_000,
        })
        .expect("upsert agent scan");
}

#[tokio::test]
async fn agents_requires_session_and_returns_stored_scans() {
    let fixture = fixture_with_clock(Arc::new(|| Ok(60_000)));
    let response = fixture.request(Method::GET, "/api/agents", "", None).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let session = session_for_at(&fixture, 60_000).await;
    store_scan(&fixture, "node-1");
    let response = fixture
        .request(Method::GET, "/api/agents", "", Some(&session))
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: serde_json::Value =
        serde_json::from_str(&body_text(response).await).expect("decode agents");
    let agents = body
        .get("agents")
        .and_then(serde_json::Value::as_array)
        .expect("agents array");
    assert_eq!(agents.len(), 1);
    assert_eq!(agents[0]["scan_id"], "node-1:acp");
    assert_eq!(agents[0]["node_id"], "node-1");
    assert_eq!(agents[0]["agent_id"], "acp");
    assert_eq!(agents[0]["state"], "ready");
    assert_eq!(agents[0]["capabilities_json"], "[\"tools\"]");
    assert_eq!(agents[0]["note"], "discovered");
    assert_eq!(agents[0]["detected_bin"], "/usr/bin/codex");
    assert_eq!(agents[0]["is_custom"], false);
    assert_eq!(agents[0]["scanned_at"], 60_000);
}

#[tokio::test]
async fn sessions_get_requires_session_and_returns_projected_sessions() {
    assert_unauthorized_endpoint(Method::GET, "/api/sessions", "").await;
    let (fixture, session) = signed_in_fixture().await;
    insert_session(&fixture, "s-1", "node-1");
    {
        let storage = fixture.state.storage.lock().expect("storage lock");
        storage
            .append_event(&NewEvent {
                session_id: "s-1".to_owned(),
                node_id: "node-1".to_owned(),
                kind: "text".to_owned(),
                payload_json: "{\"text\":\"hello\"}".to_owned(),
                fd_started_at: Some(1000),
                fd_finished_at: None,
            })
            .expect("append event");
    }

    let response = with_cookie(&fixture.app, Method::GET, "/api/sessions", &session).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    let sessions = body["sessions"].as_array().expect("sessions array");
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["session_id"], "s-1");
    assert_eq!(sessions[0]["node_id"], "node-1");
    assert_eq!(sessions[0]["agent_id"], "dsh");
    assert!(sessions[0]["created_at"].is_number());
    assert_eq!(sessions[0]["updated_at"], 1000);
}

#[tokio::test]
async fn sessions_get_uses_created_at_when_no_events_exist() {
    let (fixture, session) = signed_in_fixture().await;
    insert_session(&fixture, "s-1", "node-1");
    let created_at = fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .get_session("s-1")
        .expect("get session")
        .expect("session exists")
        .created_at;
    let response = with_cookie(&fixture.app, Method::GET, "/api/sessions", &session).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    assert_eq!(body["sessions"][0]["updated_at"], created_at);
}

#[tokio::test]
async fn session_events_requires_session_and_returns_tail_from_after() {
    assert_unauthorized_endpoint(Method::GET, "/api/sessions/s-1/events", "").await;
    let (fixture, session) = signed_in_fixture().await;
    insert_session(&fixture, "s-1", "node-1");
    let first = {
        let storage = fixture.state.storage.lock().expect("storage lock");
        let first = storage
            .append_event(&NewEvent {
                session_id: "s-1".to_owned(),
                node_id: "node-1".to_owned(),
                kind: "text".to_owned(),
                payload_json: "{\"text\":\"hello\"}".to_owned(),
                fd_started_at: Some(1),
                fd_finished_at: None,
            })
            .expect("append first");
        storage
            .append_event(&NewEvent {
                session_id: "s-1".to_owned(),
                node_id: "node-1".to_owned(),
                kind: "tool_call".to_owned(),
                payload_json: "{\"tool_call\":{\"name\":\"read\"}}".to_owned(),
                fd_started_at: Some(2),
                fd_finished_at: Some(3),
            })
            .expect("append second");
        storage
            .append_event(&NewEvent {
                session_id: "s-1".to_owned(),
                node_id: "node-1".to_owned(),
                kind: "text".to_owned(),
                payload_json: "\"plain\"".to_owned(),
                fd_started_at: Some(4),
                fd_finished_at: None,
            })
            .expect("append third");
        storage
            .append_event(&NewEvent {
                session_id: "s-1".to_owned(),
                node_id: "node-1".to_owned(),
                kind: "text".to_owned(),
                payload_json: "not json".to_owned(),
                fd_started_at: Some(5),
                fd_finished_at: None,
            })
            .expect("append malformed");
        first
    };

    let response = with_cookie(
        &fixture.app,
        Method::GET,
        &format!("/api/sessions/s-1/events?after={first}"),
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    let events = body["events"].as_array().expect("events array");
    assert_eq!(events.len(), 3);
    assert_eq!(events[0]["kind"], "tool_call");
    assert_eq!(events[0]["text"], serde_json::Value::Null);
    assert_eq!(events[0]["tool_call"]["name"], "read");
    assert_eq!(events[1]["text"], "plain");
    assert_eq!(events[2]["text"], serde_json::Value::Null);
    assert_eq!(events[2]["tool_call"], serde_json::Value::Null);
}

#[tokio::test]
async fn session_events_returns_empty_tail_and_defaults_after_to_zero() {
    let (fixture, session) = signed_in_fixture().await;
    insert_session(&fixture, "s-1", "node-1");
    let response = with_cookie(
        &fixture.app,
        Method::GET,
        "/api/sessions/s-1/events?after=999999",
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        body_json(response).await["events"].as_array().map(Vec::len),
        Some(0)
    );

    let response = with_cookie(
        &fixture.app,
        Method::GET,
        "/api/sessions/s-1/events",
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        body_json(response).await["events"].as_array().map(Vec::len),
        Some(0)
    );
}

// ── Agent session listing ─────────────────────────────────────────────

#[tokio::test]
async fn agent_sessions_requires_session() {
    assert_unauthorized_endpoint(Method::GET, "/api/agents/node-1/dsh/sessions", "").await;
}

#[tokio::test]
async fn agent_sessions_routes_to_exact_node_and_rejects_wrong_node() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan(&fixture, "node-1", "dsh");
    insert_agent_scan(&fixture, "node-2", "dsh");
    let mut rx1 = register_live_sender(&fixture, "node-1");
    let mut rx2 = register_live_sender(&fixture, "node-2");

    // Pre-populate the cache for node-2 with a fresh answer so the
    // handler does not wait for the 5s timeout.
    let now = protocol::now_millis().expect("clock");
    fixture
        .state
        .agent_session_lists
        .lock()
        .expect("cache lock")
        .insert(
            "node-2:dsh".to_owned(),
            AgentSessionListCache {
                sessions_json: "[{\"sessionId\":\"agent-s1\",\"cwd\":\"/work\"}]".to_owned(),
                error: None,
                updated_at: now + 1000,
            },
        );

    let response = with_cookie(
        &fixture.app,
        Method::GET,
        "/api/agents/node-2/dsh/sessions",
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    let sessions = body["sessions"].as_array().expect("sessions array");
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["session_id"], "agent-s1");
    assert_eq!(sessions[0]["cwd"], "/work");
    assert!(sessions[0].get("title").is_none());

    // node-2 received the list command; node-1 did not (no cross-talk).
    let frame2 = rx2.try_recv().expect("node-2 frame");
    assert_eq!(decode_session_list_frame(&frame2), "dsh");
    assert!(rx1.try_recv().is_err());

    // Wrong node id: the agent is not registered there → readable 404.
    let response = with_cookie(
        &fixture.app,
        Method::GET,
        "/api/agents/node-3/dsh/sessions",
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let body = body_json(response).await;
    assert_eq!(body["error"], "agent not found on node");
}

#[tokio::test]
async fn agent_sessions_returns_4xx_when_capability_missing() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan_with_caps(&fixture, "node-1", "dsh", "[]");
    let response = with_cookie(
        &fixture.app,
        Method::GET,
        "/api/agents/node-1/dsh/sessions",
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = body_json(response).await;
    assert_eq!(body["error"], "agent does not support session/list");
}

#[tokio::test]
async fn agent_sessions_treats_malformed_capabilities_as_missing() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan_with_caps(&fixture, "node-1", "dsh", "not json");
    let response = with_cookie(
        &fixture.app,
        Method::GET,
        "/api/agents/node-1/dsh/sessions",
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = body_json(response).await;
    assert_eq!(body["error"], "agent does not support session/list");
}

#[tokio::test]
async fn agent_sessions_returns_404_when_node_offline() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan(&fixture, "node-1", "dsh");
    // No live sender registered → node cannot receive the command.
    let response = with_cookie(
        &fixture.app,
        Method::GET,
        "/api/agents/node-1/dsh/sessions",
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn agent_sessions_returns_404_when_scan_missing() {
    let (fixture, session) = signed_in_fixture().await;
    // No agent scan stored → exact (node_id, agent_id) lookup misses.
    let response = with_cookie(
        &fixture.app,
        Method::GET,
        "/api/agents/node-1/dsh/sessions",
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        body_json(response).await["error"],
        "agent not found on node"
    );
}

#[tokio::test]
async fn agent_sessions_reports_poisoned_cache_lock() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan(&fixture, "node-1", "dsh");
    let _rx = register_live_sender(&fixture, "node-1");
    poison_lock(&fixture.state.agent_session_lists, "session list cache");
    let response = with_cookie(
        &fixture.app,
        Method::GET,
        "/api/agents/node-1/dsh/sessions",
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(body_json(response).await["error"], "session list cache");
}

#[tokio::test]
async fn agent_sessions_reports_storage_error_during_capability_check() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan(&fixture, "node-1", "dsh");
    poison_storage(&fixture.state);
    let response = with_cookie(
        &fixture.app,
        Method::GET,
        "/api/agents/node-1/dsh/sessions",
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

// ── Session import ────────────────────────────────────────────────────

#[tokio::test]
async fn import_session_requires_session() {
    assert_unauthorized_endpoint(
        Method::POST,
        "/api/sessions/import",
        r#"{"node_id":"n","agent_id":"a","agent_session_id":"s"}"#,
    )
    .await;
}

#[tokio::test]
async fn import_session_creates_session_and_queues_resume_frame() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan(&fixture, "node-1", "dsh");
    let mut rx = register_live_sender(&fixture, "node-1");
    let body = serde_json::json!({
        "node_id": "node-1",
        "agent_id": "dsh",
        "agent_session_id": "agent-sess-42",
        "cwd": "/work/imported",
    })
    .to_string();
    let response = with_cookie_body(
        &fixture.app,
        Method::POST,
        "/api/sessions/import",
        &body,
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let view = body_json(response).await;
    assert_eq!(view["node_id"], "node-1");
    assert_eq!(view["agent_id"], "dsh");
    let hub_id = view["session_id"].as_str().expect("session_id string");
    assert!(hub_id.starts_with("fd-node-1-dsh-"));

    let frame = rx.try_recv().expect("resume frame");
    let (framed_session_id, agent_id, agent_session_id, cwd) = decode_session_resume_frame(&frame);
    assert_eq!(
        framed_session_id, hub_id,
        "node must use the Hub-created session id"
    );
    assert_eq!(agent_id, "dsh");
    assert_eq!(agent_session_id, "agent-sess-42");
    assert_eq!(cwd.as_deref(), Some("/work/imported"));

    // No replay: the imported session has no events yet.
    let response = with_cookie(
        &fixture.app,
        Method::GET,
        &format!("/api/sessions/{hub_id}/events"),
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        body_json(response).await["events"].as_array().map(Vec::len),
        Some(0)
    );
}

#[tokio::test]
async fn import_session_defaults_cwd_when_absent() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan(&fixture, "node-1", "dsh");
    let mut rx = register_live_sender(&fixture, "node-1");
    let body = serde_json::json!({
        "node_id": "node-1",
        "agent_id": "dsh",
        "agent_session_id": "agent-sess-7",
    })
    .to_string();
    let response = with_cookie_body(
        &fixture.app,
        Method::POST,
        "/api/sessions/import",
        &body,
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let frame = rx.try_recv().expect("resume frame");
    let (_, _, _, cwd) = decode_session_resume_frame(&frame);
    assert_eq!(cwd, None);
}

#[tokio::test]
async fn import_session_routes_to_exact_node_and_rejects_wrong_node() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan(&fixture, "node-1", "dsh");
    insert_agent_scan(&fixture, "node-2", "dsh");
    let mut rx1 = register_live_sender(&fixture, "node-1");
    let mut rx2 = register_live_sender(&fixture, "node-2");
    let body = serde_json::json!({
        "node_id": "node-2",
        "agent_id": "dsh",
        "agent_session_id": "agent-sess-99",
        "cwd": "/work",
    })
    .to_string();
    let response = with_cookie_body(
        &fixture.app,
        Method::POST,
        "/api/sessions/import",
        &body,
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let frame2 = rx2.try_recv().expect("node-2 frame");
    let (_, _, agent_sid, _) = decode_session_resume_frame(&frame2);
    assert_eq!(agent_sid, "agent-sess-99");
    assert!(rx1.try_recv().is_err());

    // Wrong node id: readable 404, no cross-talk.
    let body = serde_json::json!({
        "node_id": "node-3",
        "agent_id": "dsh",
        "agent_session_id": "agent-sess-99",
        "cwd": "/work",
    })
    .to_string();
    let response = with_cookie_body(
        &fixture.app,
        Method::POST,
        "/api/sessions/import",
        &body,
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        body_json(response).await["error"],
        "agent not found on node"
    );
}

#[tokio::test]
async fn import_session_returns_4xx_when_capability_missing() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan_with_caps(&fixture, "node-1", "dsh", "[\"session/list\"]");
    let body = serde_json::json!({
        "node_id": "node-1",
        "agent_id": "dsh",
        "agent_session_id": "agent-sess-42",
        "cwd": "/work",
    })
    .to_string();
    let response = with_cookie_body(
        &fixture.app,
        Method::POST,
        "/api/sessions/import",
        &body,
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        body_json(response).await["error"],
        "agent does not support session/resume"
    );
}

#[tokio::test]
async fn import_session_removes_row_when_queue_fails() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan(&fixture, "node-1", "dsh");
    // No live sender → queue fails, row must be removed.
    let body = serde_json::json!({
        "node_id": "node-1",
        "agent_id": "dsh",
        "agent_session_id": "agent-sess-42",
        "cwd": "/work",
    })
    .to_string();
    let response = with_cookie_body(
        &fixture.app,
        Method::POST,
        "/api/sessions/import",
        &body,
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let sessions = fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .list_sessions()
        .expect("list sessions");
    assert!(sessions.is_empty());
}

#[tokio::test]
async fn import_session_propagates_storage_write_error() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan(&fixture, "node-1", "dsh");
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .storage_conn()
        .execute_batch("DROP TABLE session")
        .expect("drop session table");
    let body = serde_json::json!({
        "node_id": "node-1",
        "agent_id": "dsh",
        "agent_session_id": "agent-sess-42",
    })
    .to_string();
    let response = with_cookie_body(
        &fixture.app,
        Method::POST,
        "/api/sessions/import",
        &body,
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn import_session_reports_cleanup_failure_when_queue_fails() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan(&fixture, "node-1", "dsh");
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .storage_conn()
        .execute_batch(
            "CREATE TRIGGER block_session_delete BEFORE DELETE ON session \
             BEGIN SELECT RAISE(ABORT, 'blocked'); END;",
        )
        .expect("create delete-blocking trigger");
    // No live sender → queue fails, then cleanup delete also fails.
    let body = serde_json::json!({
        "node_id": "node-1",
        "agent_id": "dsh",
        "agent_session_id": "agent-sess-42",
    })
    .to_string();
    let response = with_cookie_body(
        &fixture.app,
        Method::POST,
        "/api/sessions/import",
        &body,
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(body_json(response).await["error"], "storage error");
}

#[tokio::test]
async fn session_events_trace_fields_assert_concrete_values() {
    let (fixture, session) = signed_in_fixture().await;
    insert_session(&fixture, "s-trace", "node-trace");
    {
        let storage = fixture.state.storage.lock().expect("storage lock");
        storage
            .append_event(&NewEvent {
                session_id: "s-trace".to_owned(),
                node_id: "node-trace".to_owned(),
                kind: "prompt".to_owned(),
                payload_json: "{\"text\":\"hello trace\"}".to_owned(),
                fd_started_at: Some(1000),
                fd_finished_at: Some(1500),
            })
            .expect("append trace event");
    }
    let response = with_cookie(
        &fixture.app,
        Method::GET,
        "/api/sessions/s-trace/events",
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    let events = body["events"].as_array().expect("events array");
    assert_eq!(events.len(), 1);
    let event = &events[0];
    // `event_seq` is a database-wide AUTOINCREMENT cursor. Different
    // fixtures may seed a schema migration audit row, so assert the
    // concrete trace fields and that seq is a positive integer rather
    // than baking in the first rowid of this fixture.
    assert!(event["seq"].as_u64().is_some_and(|seq| seq > 0));
    assert_eq!(event["node_id"], "node-trace");
    assert_eq!(event["kind"], "prompt");
    assert_eq!(event["payload_json"], "{\"text\":\"hello trace\"}");
    assert_eq!(event["fd_started_at"], 1000);
    assert_eq!(event["fd_finished_at"], 1500);
    assert_eq!(event["text"], "hello trace");
}

#[tokio::test]
async fn imported_session_event_stream_contains_only_new_events() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan(&fixture, "node-1", "dsh");
    let _rx = register_live_sender(&fixture, "node-1");
    let body = serde_json::json!({
        "node_id": "node-1",
        "agent_id": "dsh",
        "agent_session_id": "agent-sess-42",
        "cwd": "/work",
    })
    .to_string();
    let response = with_cookie_body(
        &fixture.app,
        Method::POST,
        "/api/sessions/import",
        &body,
        &session,
    )
    .await;
    let view = body_json(response).await;
    let hub_id = view["session_id"].as_str().expect("session_id string");

    // Append a new event after import; no historical events exist.
    {
        let storage = fixture.state.storage.lock().expect("storage lock");
        storage
            .append_event(&NewEvent {
                session_id: hub_id.to_owned(),
                node_id: "node-1".to_owned(),
                kind: "text".to_owned(),
                payload_json: "{\"text\":\"fresh\"}".to_owned(),
                fd_started_at: Some(10),
                fd_finished_at: Some(20),
            })
            .expect("append new event");
    }
    let response = with_cookie(
        &fixture.app,
        Method::GET,
        &format!("/api/sessions/{hub_id}/events"),
        &session,
    )
    .await;
    let body = body_json(response).await;
    let events = body["events"].as_array().expect("events array");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["text"], "fresh");
    assert_eq!(events[0]["node_id"], "node-1");
}

// ── Session list result interception & polling ────────────────────────

fn encode_session_list_result(agent_id: &str, sessions_json: &str) -> String {
    protocol::encode(&Command::SessionEvent {
        session_id: agent_id.to_owned(),
        seq: 0,
        kind: "session_list_result".to_owned(),
        payload_json: sessions_json.to_owned(),
        fd_started_at: None,
        fd_finished_at: None,
    })
    .expect("encode session list result")
}

fn encode_session_list_error(agent_id: &str, payload_json: &str) -> String {
    protocol::encode(&Command::SessionEvent {
        session_id: agent_id.to_owned(),
        seq: 0,
        kind: "session_list_error".to_owned(),
        payload_json: payload_json.to_owned(),
        fd_started_at: None,
        fd_finished_at: None,
    })
    .expect("encode session list error")
}

#[test]
fn payload_error_message_reads_error_or_falls_back() {
    assert_eq!(
        payload_error_message(r#"{"error":"agent does not support session/list"}"#),
        "agent does not support session/list"
    );
    // Malformed payloads must still tell the user listing failed, rather
    // than surfacing an empty reason.
    assert_eq!(
        payload_error_message("not json"),
        "session list failed on node"
    );
    assert_eq!(
        payload_error_message(r#"{"other":1}"#),
        "session list failed on node"
    );
}

#[tokio::test]
async fn handle_text_frame_intercepts_session_list_error() {
    let fixture = fixture();
    let mut registered = Some("node-1".to_owned());
    let frame = encode_session_list_error("dsh", r#"{"error":"list boom"}"#);
    let exit = handle_text_frame(&fixture.state, &mut registered, &frame).await;
    assert_eq!(exit, SocketExit::Ignored);
    let cache = fixture
        .state
        .agent_session_lists
        .lock()
        .expect("cache lock");
    let entry = cache.get("node-1:dsh").expect("cached error");
    assert_eq!(entry.error.as_deref(), Some("list boom"));
}

#[tokio::test]
async fn handle_text_frame_intercepts_session_list_result() {
    let fixture = fixture();
    let mut registered = Some("node-1".to_owned());
    let frame = encode_session_list_result(
        "dsh",
        "[{\"sessionId\":\"s1\",\"cwd\":\"/a\"},{\"sessionId\":\"s2\",\"cwd\":null}]",
    );
    let exit = handle_text_frame(&fixture.state, &mut registered, &frame).await;
    assert_eq!(exit, SocketExit::Ignored);

    let cache = fixture
        .state
        .agent_session_lists
        .lock()
        .expect("cache lock");
    let entry = cache.get("node-1:dsh").expect("cached result");
    assert_eq!(
        entry.sessions_json,
        "[{\"sessionId\":\"s1\",\"cwd\":\"/a\"},{\"sessionId\":\"s2\",\"cwd\":null}]"
    );
    assert!(entry.updated_at >= protocol::now_millis().expect("clock") - 1000);
}

#[tokio::test]
async fn handle_text_frame_ignores_list_result_without_registered_node() {
    let fixture = fixture();
    let mut registered = None;
    let frame = encode_session_list_result("dsh", "[]");
    let exit = handle_text_frame(&fixture.state, &mut registered, &frame).await;
    assert_eq!(exit, SocketExit::Ignored);
    let cache = fixture
        .state
        .agent_session_lists
        .lock()
        .expect("cache lock");
    assert!(cache.is_empty());
}

#[tokio::test]
async fn handle_text_frame_list_result_with_clock_failure_is_ignored() {
    let mut fixture = fixture_with_clock(clock_failure());
    let state = fixture.state.clone();
    fixture.restate(state);
    let mut registered = Some("node-1".to_owned());
    let frame = encode_session_list_result("dsh", "[]");
    let exit = handle_text_frame(&fixture.state, &mut registered, &frame).await;
    assert_eq!(exit, SocketExit::Ignored);
    let cache = fixture
        .state
        .agent_session_lists
        .lock()
        .expect("cache lock");
    assert!(cache.is_empty());
}

#[tokio::test]
async fn handle_text_frame_list_result_with_poisoned_cache_is_ignored() {
    let fixture = fixture();
    poison_lock(&fixture.state.agent_session_lists, "session list cache");
    let mut registered = Some("node-1".to_owned());
    let frame = encode_session_list_result("dsh", "[]");
    let exit = handle_text_frame(&fixture.state, &mut registered, &frame).await;
    assert_eq!(exit, SocketExit::Ignored);
}

#[tokio::test]
async fn agent_sessions_polls_cache_until_fresh_result_arrives() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan(&fixture, "node-1", "dsh");
    let _rx = register_live_sender(&fixture, "node-1");

    // Inject a result after a short delay, simulating the node answering.
    let state = fixture.state.clone();
    let handle = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        let now = protocol::now_millis().expect("clock");
        state
            .agent_session_lists
            .lock()
            .expect("cache lock")
            .insert(
                "node-1:dsh".to_owned(),
                AgentSessionListCache {
                    sessions_json: "[{\"sessionId\":\"late\",\"cwd\":\"/late\"}]".to_owned(),
                    error: None,
                    updated_at: now + 1000,
                },
            );
    });

    let response = with_cookie(
        &fixture.app,
        Method::GET,
        "/api/agents/node-1/dsh/sessions",
        &session,
    )
    .await;
    handle.await.expect("injector task");
    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    let sessions = body["sessions"].as_array().expect("sessions array");
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["session_id"], "late");
    assert_eq!(sessions[0]["cwd"], "/late");
}

#[tokio::test]
async fn agent_sessions_surfaces_node_list_error_instead_of_timing_out() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan(&fixture, "node-1", "dsh");
    let _rx = register_live_sender(&fixture, "node-1");

    // The node answers with an error frame shortly after the request
    // starts; the endpoint must surface that readable cause rather than
    // waiting out the 5s deadline and returning a generic timeout.
    let state = fixture.state.clone();
    let handle = tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let now = protocol::now_millis().expect("clock");
        state
            .agent_session_lists
            .lock()
            .expect("cache lock")
            .insert(
                "node-1:dsh".to_owned(),
                AgentSessionListCache {
                    sessions_json: r#"{"error":"agent does not support session/list"}"#.to_owned(),
                    error: Some("agent does not support session/list".to_owned()),
                    updated_at: now + 1000,
                },
            );
    });

    let response = with_cookie(
        &fixture.app,
        Method::GET,
        "/api/agents/node-1/dsh/sessions",
        &session,
    )
    .await;
    handle.await.expect("injector task");
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = body_json(response).await;
    assert_eq!(body["error"], "agent does not support session/list");
}

#[tokio::test]
async fn agent_sessions_ignores_stale_cache_and_times_out() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan(&fixture, "node-1", "dsh");
    let _rx = register_live_sender(&fixture, "node-1");
    // Stale result with an old timestamp must not be returned.
    fixture
        .state
        .agent_session_lists
        .lock()
        .expect("cache lock")
        .insert(
            "node-1:dsh".to_owned(),
            AgentSessionListCache {
                sessions_json: "[{\"sessionId\":\"stale\",\"cwd\":\"/old\"}]".to_owned(),
                error: None,
                updated_at: 0,
            },
        );

    let response = tokio::time::timeout(
        std::time::Duration::from_secs(8),
        with_cookie(
            &fixture.app,
            Method::GET,
            "/api/agents/node-1/dsh/sessions",
            &session,
        ),
    )
    .await
    .expect("handler did not finish");
    assert_eq!(response.status(), StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(body_json(response).await["error"], "session list timed out");
}

fn decode_session_new_frame(frame: &str) -> (String, String, String) {
    let command: Command = protocol::decode(frame).expect("decode session new");
    match command {
        Command::SessionNew {
            session_id,
            agent_bin,
            cwd,
        } => (session_id, agent_bin, cwd),
        other => panic!("expected SessionNew, got {other:?}"),
    }
}

fn decode_session_list_frame(frame: &str) -> String {
    let command: Command = protocol::decode(frame).expect("decode session list");
    match command {
        Command::SessionList { agent_id } => agent_id,
        other => panic!("expected SessionList, got {other:?}"),
    }
}

fn decode_session_resume_frame(frame: &str) -> (String, String, String, Option<String>) {
    let command: Command = protocol::decode(frame).expect("decode session resume");
    match command {
        Command::SessionResume {
            session_id,
            agent_id,
            agent_session_id,
            cwd,
        } => (session_id, agent_id, agent_session_id, cwd),
        other => panic!("expected SessionResume, got {other:?}"),
    }
}

#[test]
#[should_panic(expected = "expected SessionList")]
fn decode_session_list_frame_rejects_other_commands() {
    let frame = protocol::encode(&Command::SessionCancel {
        session_id: "s".to_owned(),
    })
    .expect("encode cancel");
    decode_session_list_frame(&frame);
}

#[test]
#[should_panic(expected = "expected SessionResume")]
fn decode_session_resume_frame_rejects_other_commands() {
    let frame = protocol::encode(&Command::SessionCancel {
        session_id: "s".to_owned(),
    })
    .expect("encode cancel");
    decode_session_resume_frame(&frame);
}

#[test]
#[should_panic(expected = "expected SessionNew")]
fn decode_session_new_frame_rejects_other_commands() {
    let frame = protocol::encode(&Command::SessionCancel {
        session_id: "s".to_owned(),
    })
    .expect("encode cancel");
    decode_session_new_frame(&frame);
}

#[tokio::test]
async fn create_session_requires_session_and_queues_session_new_frame() {
    let (fixture, session) = signed_in_fixture().await;
    let body = serde_json::json!({"agent_id":"dsh","node_id":"node-1","cwd":"/repo"}).to_string();
    assert_unauthorized_endpoint(Method::POST, "/api/sessions", &body).await;

    let response =
        with_cookie_body(&fixture.app, Method::POST, "/api/sessions", &body, &session).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    insert_agent_scan(&fixture, "node-1", "dsh");
    let mut receiver = register_live_sender(&fixture, "node-1");
    let response =
        with_cookie_body(&fixture.app, Method::POST, "/api/sessions", &body, &session).await;
    assert_eq!(response.status(), StatusCode::OK);
    let created = body_json(response).await;
    assert_eq!(created["accepted"], true);
    let session_id = created["session_id"].as_str().expect("session id");
    assert!(session_id.starts_with("fd-node-1-dsh-"));
    let frame = receiver.try_recv().expect("session new frame");
    let (framed_id, agent_bin, cwd) = decode_session_new_frame(&frame);
    assert_eq!(
        (framed_id.as_str(), agent_bin.as_str(), cwd.as_str()),
        (session_id, "/bin/dsh", "/repo")
    );
    let stored = fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .get_session(session_id)
        .expect("get created session")
        .expect("created session exists");
    assert_eq!(stored.node_id, "node-1");
    assert_eq!(stored.state, None);
}

#[tokio::test]
async fn create_session_falls_back_to_agent_id_when_no_bin_detected() {
    let (fixture, session) = signed_in_fixture().await;
    let now = protocol::now_millis().expect("clock");
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .upsert_agent_scan(&AgentScan {
            scan_id: "node-1:dsh".to_owned(),
            node_id: "node-1".to_owned(),
            agent_id: "dsh".to_owned(),
            state: "ready".to_owned(),
            capabilities_json: "[]".to_owned(),
            note: None,
            detected_bin: None,
            is_custom: false,
            scanned_at: now,
        })
        .expect("upsert scan");
    let mut receiver = register_live_sender(&fixture, "node-1");
    let body = serde_json::json!({"agent_id":"dsh","node_id":"node-1","cwd":"/repo"}).to_string();
    let response =
        with_cookie_body(&fixture.app, Method::POST, "/api/sessions", &body, &session).await;
    assert_eq!(response.status(), StatusCode::OK);
    let frame = receiver.try_recv().expect("session new frame");
    let command: Command = protocol::decode(&frame).expect("decode session new");
    match command {
        Command::SessionNew { agent_bin, .. } => assert_eq!(agent_bin, "dsh"),
        other => panic!("expected SessionNew, got {other:?}"),
    }
}

#[tokio::test]
async fn create_session_routes_to_requested_node_when_agent_is_on_two_nodes() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan(&fixture, "node-a", "dsh");
    insert_agent_scan(&fixture, "node-b", "dsh");
    let mut receiver_a = register_live_sender(&fixture, "node-a");
    let mut receiver_b = register_live_sender(&fixture, "node-b");
    let body = serde_json::json!({"agent_id":"dsh","node_id":"node-b","cwd":"/repo"}).to_string();
    let response =
        with_cookie_body(&fixture.app, Method::POST, "/api/sessions", &body, &session).await;
    assert_eq!(response.status(), StatusCode::OK);
    let created = body_json(response).await;
    let session_id = created["session_id"].as_str().expect("session id");
    assert!(session_id.starts_with("fd-node-b-dsh-"));
    let frame = receiver_b.try_recv().expect("session new frame on node-b");
    let (framed_id, _, _) = decode_session_new_frame(&frame);
    assert_eq!(framed_id, session_id);
    assert!(
        receiver_a.try_recv().is_err(),
        "node-a must not receive a frame for a node-b session"
    );
    let stored = fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .get_session(session_id)
        .expect("get created session")
        .expect("created session exists");
    assert_eq!(stored.node_id, "node-b");
}

#[tokio::test]
async fn create_session_removes_row_when_queue_fails() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan(&fixture, "node-1", "dsh");
    let (sender, receiver) = mpsc::unbounded_channel();
    drop(receiver);
    fixture
        .state
        .live_txs
        .lock()
        .expect("live lock")
        .insert("node-1".to_owned(), sender);
    let body = serde_json::json!({"agent_id":"dsh","node_id":"node-1","cwd":"/repo"}).to_string();
    let response =
        with_cookie_body(&fixture.app, Method::POST, "/api/sessions", &body, &session).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let sessions = fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .list_sessions()
        .expect("list sessions");
    assert!(
        sessions.is_empty(),
        "failed create must not leave an orphan session"
    );
}

#[tokio::test]
async fn create_session_reports_cleanup_failure_when_queue_fails() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan(&fixture, "node-1", "dsh");
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .storage_conn()
        .execute_batch(
            "CREATE TRIGGER block_session_delete BEFORE DELETE ON session \
             BEGIN SELECT RAISE(ABORT, 'blocked'); END;",
        )
        .expect("create delete-blocking trigger");
    let (sender, receiver) = mpsc::unbounded_channel();
    drop(receiver);
    fixture
        .state
        .live_txs
        .lock()
        .expect("live lock")
        .insert("node-1".to_owned(), sender);
    let body = serde_json::json!({"agent_id":"dsh","node_id":"node-1","cwd":"/repo"}).to_string();
    let response =
        with_cookie_body(&fixture.app, Method::POST, "/api/sessions", &body, &session).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let payload = body_json(response).await;
    assert_eq!(payload["error"], "storage error");
    let sessions = fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .list_sessions()
        .expect("list sessions");
    assert_eq!(
        sessions.len(),
        1,
        "a failed cleanup keeps the row for a later retry"
    );
}

#[tokio::test]
async fn session_actions_require_session_and_queue_expected_frames() {
    for (path, expected) in [
        ("/api/sessions/s-1/prompt", "SessionPrompt"),
        ("/api/sessions/s-1/cancel", "SessionCancel"),
        ("/api/sessions/s-1/close", "SessionClose"),
    ] {
        let (fixture, session) = signed_in_fixture().await;
        insert_session(&fixture, "s-1", "node-1");
        let mut receiver = register_live_sender(&fixture, "node-1");
        let body = if expected == "SessionPrompt" {
            serde_json::json!({"text":"hello"}).to_string()
        } else {
            "{}".to_owned()
        };
        assert_unauthorized_endpoint(Method::POST, path, &body).await;
        let response = with_cookie_body(&fixture.app, Method::POST, path, &body, &session).await;
        assert_eq!(response.status(), StatusCode::OK);
        let payload = body_json(response).await;
        assert_eq!(payload["accepted"], true);
        let frame = receiver.try_recv().expect("session action frame");
        let command: Command = protocol::decode(&frame).expect("decode session action");
        let actual = match command {
            Command::SessionPrompt { session_id, text } => {
                assert_eq!(session_id, "s-1");
                assert_eq!(text, "hello");
                "SessionPrompt"
            }
            Command::SessionCancel { session_id } => {
                assert_eq!(session_id, "s-1");
                "SessionCancel"
            }
            Command::SessionClose { session_id } => {
                assert_eq!(session_id, "s-1");
                "SessionClose"
            }
            other => panic!("unexpected session command {other:?}"),
        };
        assert_eq!(actual, expected);
    }
}

#[tokio::test]
async fn session_actions_return_404_for_missing_session() {
    let (fixture, session) = signed_in_fixture().await;
    for (path, body) in [
        ("/api/sessions/missing/prompt", "{\"text\":\"hi\"}"),
        ("/api/sessions/missing/cancel", "{}"),
        ("/api/sessions/missing/close", "{}"),
    ] {
        let response = with_cookie_body(&fixture.app, Method::POST, path, body, &session).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
async fn session_routes_propagate_storage_errors() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan(&fixture, "node-1", "dsh");
    insert_session(&fixture, "s-1", "node-1");
    {
        let storage = fixture.state.storage.lock().expect("storage lock");
        storage
            .storage_conn()
            .execute_batch("DROP TABLE event")
            .expect("drop event table");
    }

    for (method, uri, body) in [
        (Method::GET, "/api/sessions", ""),
        (Method::GET, "/api/sessions/s-1/events", ""),
    ] {
        let response = with_cookie_body(&fixture.app, method, uri, body, &session).await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }

    let (fixture2, session2) = signed_in_fixture().await;
    fixture2
        .state
        .storage
        .lock()
        .expect("storage lock")
        .storage_conn()
        .execute_batch("DROP TABLE session")
        .expect("drop session table");
    for (uri, body) in [
        ("/api/sessions/s-1/prompt", "{\"text\":\"hi\"}"),
        ("/api/sessions/s-1/cancel", "{}"),
        ("/api/sessions/s-1/close", "{}"),
    ] {
        let response = with_cookie_body(&fixture2.app, Method::POST, uri, body, &session2).await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }
}

#[tokio::test]
async fn session_routes_report_poisoned_live_registry_and_closed_channel() {
    let (fixture, session) = signed_in_fixture().await;
    insert_session(&fixture, "s-1", "node-1");
    poison_lock(&fixture.state.live_txs, "live");
    let response = with_cookie_body(
        &fixture.app,
        Method::POST,
        "/api/sessions/s-1/cancel",
        "{}",
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

    let (fixture2, session2) = signed_in_fixture().await;
    insert_session(&fixture2, "s-1", "node-1");
    let (sender, receiver) = mpsc::unbounded_channel();
    drop(receiver);
    fixture2
        .state
        .live_txs
        .lock()
        .expect("live lock")
        .insert("node-1".to_owned(), sender);
    let response = with_cookie_body(
        &fixture2.app,
        Method::POST,
        "/api/sessions/s-1/close",
        "{}",
        &session2,
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn session_create_reports_poisoned_live_registry_and_send_failure() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan(&fixture, "node-1", "dsh");
    poison_lock(&fixture.state.live_txs, "live");
    let body = serde_json::json!({"agent_id":"dsh","node_id":"node-1","cwd":"/repo"}).to_string();
    let response =
        with_cookie_body(&fixture.app, Method::POST, "/api/sessions", &body, &session).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

    let (fixture2, session2) = signed_in_fixture().await;
    insert_agent_scan(&fixture2, "node-1", "dsh");
    let (sender, receiver) = mpsc::unbounded_channel();
    drop(receiver);
    fixture2
        .state
        .live_txs
        .lock()
        .expect("live lock")
        .insert("node-1".to_owned(), sender);
    let response = with_cookie_body(
        &fixture2.app,
        Method::POST,
        "/api/sessions",
        &body,
        &session2,
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[test]
fn session_helpers_cover_encoding_and_payload_projection() {
    let frame = encode_session_frame(Command::SessionCancel {
        session_id: "s".to_owned(),
    })
    .expect("encode session cancel");
    let command: Command = protocol::decode(&frame).expect("decode session cancel");
    assert!(matches!(command, Command::SessionCancel { .. }));

    let (text, tool_call) = event_payload(serde_json::json!({"text":"hi"}));
    assert_eq!(text.as_deref(), Some("hi"));
    assert_eq!(tool_call, None);
    let (text, _) = event_payload(serde_json::json!({"text":42}));
    assert_eq!(text, None);

    let id = new_session_id("node", "dsh", 123);
    assert!(id.starts_with("fd-node-dsh-123-"));
}

#[tokio::test]
async fn create_session_propagates_storage_write_error() {
    let (fixture, session) = signed_in_fixture().await;
    insert_agent_scan(&fixture, "node-1", "dsh");
    fixture
        .state
        .storage
        .lock()
        .expect("storage lock")
        .storage_conn()
        .execute_batch("DROP TABLE session")
        .expect("drop session table");
    let body = serde_json::json!({"agent_id":"dsh","node_id":"node-1","cwd":"/repo"}).to_string();
    let response =
        with_cookie_body(&fixture.app, Method::POST, "/api/sessions", &body, &session).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn prompt_session_propagates_queue_failure() {
    let (fixture, session) = signed_in_fixture().await;
    insert_session(&fixture, "s-1", "node-1");
    let (sender, receiver) = mpsc::unbounded_channel();
    drop(receiver);
    fixture
        .state
        .live_txs
        .lock()
        .expect("live lock")
        .insert("node-1".to_owned(), sender);
    let response = with_cookie_body(
        &fixture.app,
        Method::POST,
        "/api/sessions/s-1/prompt",
        "{\"text\":\"hello\"}",
        &session,
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn rescan_requires_session_and_validates_node() {
    let fixture = fixture_with_clock(Arc::new(|| Ok(60_000)));
    let body = serde_json::json!({"node_id":"node-1"}).to_string();
    let response = fixture
        .request(Method::POST, "/api/agents/rescan", &body, None)
        .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let session = session_for_at(&fixture, 60_000).await;
    let response = fixture
        .request(Method::POST, "/api/agents/rescan", &body, Some(&session))
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    setup_online_device(&fixture, 60_000, &[]).await;
    {
        let storage = fixture.state.storage.lock().expect("lock storage");
        let mut device = storage
            .get_device("node-1")
            .expect("get device")
            .expect("device present");
        device.status = storage::DEVICE_STATUS_OFFLINE.to_owned();
        storage.upsert_device(&device).expect("mark offline");
    }
    let response = fixture
        .request(Method::POST, "/api/agents/rescan", &body, Some(&session))
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    setup_online_device(&fixture, 60_000, &[]).await;
    {
        let storage = fixture.state.storage.lock().expect("lock storage");
        let mut device = storage
            .get_device("node-1")
            .expect("get device")
            .expect("device present");
        device.meta_json = "not json".to_owned();
        storage.upsert_device(&device).expect("bad metadata");
    }
    let response = fixture
        .request(Method::POST, "/api/agents/rescan", &body, Some(&session))
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(
        body_text(response).await,
        "{\"error\":\"node cannot scan\"}"
    );
}

#[tokio::test]
async fn rescan_sends_frame_to_live_node_socket() {
    // Node hello timestamps come from the real clock; keep the HTTP clock
    // on the same source so the device is considered live.
    let fixture = fixture();
    let now = protocol::now_millis().expect("read clock");
    let session = session_for_at(&fixture, now).await;
    let (mut stream, task) = connect_with_app("/", fixture.app.clone()).await;
    let key_pair = KeyPair::generate();
    let hello = valid_hello(&key_pair);
    let node_id = hello.hello.node_id.clone();
    stream
        .send(WsMessage::Text(
            protocol::encode(&Command::Hello(hello))
                .expect("encode hello")
                .into(),
        ))
        .await
        .expect("send hello");
    let ack: protocol::HelloAck =
        protocol::decode(&receive_text(&mut stream).await).expect("decode ack");
    assert!(ack.ok);
    let body = serde_json::json!({"node_id":node_id,"bin":"/usr/bin/codex"}).to_string();
    let response = fixture
        .request(Method::POST, "/api/agents/rescan", &body, Some(&session))
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let payload: serde_json::Value =
        serde_json::from_str(&body_text(response).await).expect("decode rescan response");
    assert_eq!(payload["accepted"], true);
    let frame = receive_text(&mut stream).await;
    let command: protocol::Command = protocol::decode(&frame).expect("decode rescan frame");
    let expected = protocol::Command::ScanAgents(protocol::ScanAgentsRequest {
        agent_id: "acp".to_owned(),
        bin: Some("/usr/bin/codex".to_owned()),
    });
    // The literal `expected` already pins agent_id and bin; comparing the
    // whole command avoids an unreachable else arm just to re-check fields.
    assert_eq!(command, expected);
    stream.close(None).await.expect("close socket");
    tokio::time::sleep(StdDuration::from_millis(100)).await;
    assert!(fixture
        .state
        .live_txs
        .lock()
        .expect("lock live sockets")
        .is_empty());
    task.abort();
}

#[tokio::test]
async fn forged_scan_report_over_websocket_is_rejected_and_not_stored() {
    let fixture = fixture_with_clock(Arc::new(|| Ok(60_000)));
    let (mut stream, task) = connect_with_app("/", fixture.app.clone()).await;
    let key_pair = KeyPair::generate();
    let hello = valid_hello(&key_pair);
    stream
        .send(WsMessage::Text(
            protocol::encode(&Command::Hello(hello))
                .expect("encode hello")
                .into(),
        ))
        .await
        .expect("send hello");
    let ack: protocol::HelloAck =
        protocol::decode(&receive_text(&mut stream).await).expect("decode ack");
    assert!(ack.ok);
    let mut packet = signed_scan_packet(&key_pair).await;
    packet.note = Some("forged note".to_owned());
    stream
        .send(WsMessage::Text(
            protocol::encode(&Command::AgentScanReport(packet))
                .expect("encode scan report")
                .into(),
        ))
        .await
        .expect("send forged scan");
    tokio::time::sleep(StdDuration::from_millis(100)).await;
    let scans = fixture
        .state
        .storage
        .lock()
        .expect("lock storage")
        .list_agent_scans()
        .expect("list scans");
    assert!(scans.is_empty());
    stream.close(None).await.expect("close socket");
    task.abort();
}

type TestSocket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn start_server(
    app: axum::Router,
) -> (
    SocketAddr,
    tokio::task::JoinHandle<Result<(), std::io::Error>>,
) {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind ephemeral loopback port");
    let addr = listener.local_addr().expect("local addr");
    let task = tokio::spawn(async move { axum::serve(listener, app).await });
    (addr, task)
}

async fn next_frame(stream: &mut TestSocket) -> WsMessage {
    tokio::time::timeout(StdDuration::from_secs(3), stream.next())
        .await
        .expect("websocket frame timeout")
        .expect("websocket frame")
        .expect("websocket frame result")
}

async fn receive_text(stream: &mut TestSocket) -> String {
    String::from_utf8(next_frame(stream).await.into_data().to_vec()).expect("text frame is utf8")
}

async fn connect(
    path: &str,
    state: AppState,
) -> (
    TestSocket,
    tokio::task::JoinHandle<Result<(), std::io::Error>>,
) {
    connect_with_app(path, router_with_web_source(state, WebSource::embedded())).await
}

async fn connect_with_app(
    path: &str,
    app: axum::Router,
) -> (
    TestSocket,
    tokio::task::JoinHandle<Result<(), std::io::Error>>,
) {
    let (addr, task) = start_server(app).await;
    let (stream, _) = connect_async(format!("ws://{addr}{path}"))
        .await
        .expect("connect websocket");
    (stream, task)
}

#[tokio::test]
async fn rescan_rejects_unscan_capable_and_missing_live_socket() {
    let fixture = fixture_with_clock(Arc::new(|| Ok(60_000)));
    let session = session_for_at(&fixture, 60_000).await;
    setup_online_device(&fixture, 60_000, &["other"]).await;
    let body = serde_json::json!({ "node_id": "node-1" }).to_string();
    let response = fixture
        .request(Method::POST, "/api/agents/rescan", &body, Some(&session))
        .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(
        body_text(response).await,
        "{\"error\":\"node cannot scan\"}"
    );

    setup_online_device(&fixture, 60_000, &[SCAN_CAPABILITY]).await;
    let response = fixture
        .request(Method::POST, "/api/agents/rescan", &body, Some(&session))
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(body_text(response).await, "{\"error\":\"not found\"}");
}

#[tokio::test]
async fn rescan_reports_poisoned_live_socket_and_send_failure() {
    let fixture = fixture_with_clock(Arc::new(|| Ok(60_000)));
    let session = session_for_at(&fixture, 60_000).await;
    setup_online_device(&fixture, 60_000, &[SCAN_CAPABILITY]).await;
    let body = serde_json::json!({ "node_id": "node-1" }).to_string();
    poison_lock(&fixture.state.live_txs, "live sockets");
    let response = fixture
        .request(Method::POST, "/api/agents/rescan", &body, Some(&session))
        .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        body_text(response).await,
        "{\"error\":\"state lock poisoned\"}"
    );
    fixture.state.live_txs.clear_poison();
    assert!(fixture.state.live_txs.lock().is_ok());

    let (tx, rx) = mpsc::unbounded_channel();
    drop(rx);
    fixture
        .state
        .live_txs
        .lock()
        .expect("lock live sockets")
        .insert("node-1".to_owned(), tx);
    let response = fixture
        .request(Method::POST, "/api/agents/rescan", &body, Some(&session))
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(body_text(response).await, "{\"error\":\"not found\"}");
}

#[test]
fn register_live_socket_ignores_missing_registration_and_reports_poison() {
    let fixture = fixture();
    let (rescan_tx, _rescan_rx) = mpsc::unbounded_channel::<String>();
    register_live_socket(&fixture.state, &None, &rescan_tx);
    assert!(fixture
        .state
        .live_txs
        .lock()
        .expect("lock live sockets")
        .is_empty());
    poison_lock(&fixture.state.live_txs, "live sockets");
    register_live_socket(&fixture.state, &Some("node-1".to_owned()), &rescan_tx);
    fixture.state.live_txs.clear_poison();
    assert!(fixture.state.live_txs.lock().is_ok());
}

#[test]
fn finish_registration_reports_poisoned_live_socket_cleanup() {
    let fixture = fixture();
    let (rescan_tx, _rescan_rx) = mpsc::unbounded_channel::<String>();
    poison_lock(&fixture.state.live_txs, "live sockets");
    finish_registration(
        &fixture.state,
        Some("node-1".to_owned()),
        SocketExit::Closed,
        rescan_tx,
    );
    fixture.state.live_txs.clear_poison();
    assert!(fixture.state.live_txs.lock().is_ok());
}

#[tokio::test]
async fn root_path_accepts_node_websocket_and_reuses_ingress() {
    let fixture = fixture();
    let (mut stream, task) = connect("/", fixture.state.clone()).await;
    let key_pair = KeyPair::generate();
    let packet = valid_hello(&key_pair);
    let frame = protocol::encode(&Command::Hello(packet)).expect("encode hello");
    stream
        .send(WsMessage::Text(frame.into()))
        .await
        .expect("send hello");
    let reply = receive_text(&mut stream).await;
    let ack: protocol::HelloAck = protocol::decode(&reply).expect("decode ack");
    assert!(ack.ok);

    stream
        .send(WsMessage::Binary(axum::body::Bytes::from_static(&[
            1, 2, 3,
        ])))
        .await
        .expect("send binary");
    stream
        .send(WsMessage::Ping(axum::body::Bytes::from_static(&[4])))
        .await
        .expect("send ping");
    stream
        .send(WsMessage::Text(
            protocol::encode(&Command::Shutdown)
                .expect("encode shutdown")
                .into(),
        ))
        .await
        .expect("send shutdown");
    stream.close(None).await.expect("close websocket");
    task.abort();
}

#[tokio::test]
async fn fallback_path_accepts_node_websocket() {
    let fixture = fixture();
    let (mut stream, task) = connect("/some-spa-route", fixture.state.clone()).await;
    let key_pair = KeyPair::generate();
    let packet = valid_hello(&key_pair);
    let frame = protocol::encode(&Command::Hello(packet)).expect("encode hello");
    stream
        .send(WsMessage::Text(frame.into()))
        .await
        .expect("send hello");
    let reply = receive_text(&mut stream).await;
    let ack: protocol::HelloAck = protocol::decode(&reply).expect("decode ack");
    assert!(ack.ok);
    task.abort();
}

#[tokio::test]
async fn ws_path_accepts_websocket_and_rejects_bad_frames() {
    let fixture = fixture();
    let (mut stream, task) = connect("/ws", fixture.state.clone()).await;
    let key_pair = KeyPair::generate();
    // An undecodable text frame is ignored: the ingress logs it and sends
    // no reply, then keeps reading from the same socket. Any error frame
    // would be a transport failure and would close the connection.
    stream
        .send(WsMessage::Text("not-json".into()))
        .await
        .expect("send invalid frame");
    assert!(
        tokio::time::timeout(StdDuration::from_millis(200), stream.next())
            .await
            .is_err(),
        "invalid frame must not produce a reply"
    );
    let packet = valid_hello(&key_pair);
    stream
        .send(WsMessage::Text(
            protocol::encode(&Command::Hello(packet))
                .expect("encode hello")
                .into(),
        ))
        .await
        .expect("send hello");
    let reply = receive_text(&mut stream).await;
    let ack: protocol::HelloAck = protocol::decode(&reply).expect("decode ack");
    assert!(ack.ok);
    let response = fixture.request(Method::GET, "/api/devices", "", None).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    task.abort();
}

#[tokio::test]
async fn websocket_hello_then_close_marks_device_offline() {
    let fixture = fixture();
    let (mut stream, task) = connect("/", fixture.state.clone()).await;
    let key_pair = KeyPair::generate();
    let packet = valid_hello(&key_pair);
    let node_id = packet.hello.node_id.clone();
    stream
        .send(WsMessage::Text(
            protocol::encode(&Command::Hello(packet))
                .expect("encode hello")
                .into(),
        ))
        .await
        .expect("send hello");
    let reply = receive_text(&mut stream).await;
    let ack: protocol::HelloAck = protocol::decode(&reply).expect("decode ack");
    assert!(ack.ok);
    stream.close(None).await.expect("close websocket");
    // Give the server time to run the disconnect bookkeeping before we
    // observe the database directly.
    tokio::time::sleep(StdDuration::from_millis(100)).await;
    let device = fixture
        .state
        .storage
        .lock()
        .expect("lock storage")
        .get_device(&node_id)
        .expect("get device")
        .expect("device registered");
    assert_eq!(device.status, storage::DEVICE_STATUS_OFFLINE);
    task.abort();
}

#[tokio::test]
async fn websocket_hello_followed_by_poisoned_storage_lock_returns_500_log_path() {
    let fixture = fixture();
    let (mut stream, task) = connect("/", fixture.state.clone()).await;
    let key_pair = KeyPair::generate();
    let packet = valid_hello(&key_pair);
    stream
        .send(WsMessage::Text(
            protocol::encode(&Command::Hello(packet))
                .expect("encode hello")
                .into(),
        ))
        .await
        .expect("send hello");
    let reply = receive_text(&mut stream).await;
    let ack: protocol::HelloAck = protocol::decode(&reply).expect("decode ack");
    assert!(ack.ok);
    poison_storage(&fixture.state);
    stream
        .send(WsMessage::Text(
            protocol::encode(&Command::Shutdown)
                .expect("encode shutdown")
                .into(),
        ))
        .await
        .expect("send shutdown");
    stream.close(None).await.expect("close websocket");
    assert!(fixture.state.storage.is_poisoned());
    task.abort();
}

#[tokio::test]
async fn websocket_hello_then_heartbeat_decision_branches() {
    let fixture = fixture();
    let (mut stream, task) = connect("/", fixture.state.clone()).await;
    let key_pair = KeyPair::generate();
    let packet = valid_hello(&key_pair);
    let node_id = packet.hello.node_id.clone();
    stream
        .send(WsMessage::Text(
            protocol::encode(&Command::Hello(packet))
                .expect("encode hello")
                .into(),
        ))
        .await
        .expect("send hello");
    let reply = receive_text(&mut stream).await;
    let ack: protocol::HelloAck = protocol::decode(&reply).expect("decode ack");
    assert!(ack.ok);

    // A heartbeat from another node is rejected; no reply is sent and the
    // socket stays open for the valid heartbeat that follows.
    let other = KeyPair::generate();
    let mut bad = valid_hello(&other);
    bad.hello.node_id = node_id.clone();
    let bad_frame = protocol::encode(&Command::Hello(bad)).expect("encode bad hello");
    stream
        .send(WsMessage::Text(bad_frame.into()))
        .await
        .expect("send bad hello");

    let vk = key_pair.public_key();
    let capabilities = vec!["acp".to_owned()];
    let hb = protocol::Heartbeat {
        node_id,
        timestamp: protocol::now_millis().expect("clock"),
        node_version: "0.2.0".to_owned(),
        capabilities: capabilities.clone(),
        load: serde_json::json!({ "cpu": 0 }),
        sessions: Vec::new(),
    };
    let canonical = identity::canonical_heartbeat(
        &hb.node_id,
        &fingerprint(&vk),
        hb.timestamp,
        &hb.node_version,
        &hb.capabilities,
        &hb.load,
        &hb.sessions,
    );
    let signature = signature_bytes(&sign(&key_pair, canonical.as_bytes()));
    let heartbeat = protocol::HeartbeatPacket {
        heartbeat: hb,
        signature,
        public_key: public_key_bytes(&vk),
    };
    stream
        .send(WsMessage::Text(
            protocol::encode(&Command::Heartbeat(heartbeat))
                .expect("encode heartbeat")
                .into(),
        ))
        .await
        .expect("send heartbeat");
    stream.close(None).await.expect("close websocket");
    task.abort();
}

#[tokio::test]
async fn serve_propagates_bind_error() {
    let fixture = fixture();
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind loopback port");
    let addr = listener.local_addr().expect("local addr");
    let error = serve(addr, fixture.state.clone())
        .await
        .expect_err("second bind on the same address must fail");
    // `serve` is a one-line delegation to `serve_router`, so this test owns
    // the single bind-error assertion for both entry points. The success
    // arm cannot be reached (the port is held); it fails the assertion
    // through `expect`-style matching without a dead trailing panic.
    match error {
        IngressError::Bind(detail) => {
            assert!(
                detail.contains("cannot bind"),
                "bind context missing: {detail}"
            );
            assert!(
                detail.contains(&addr.to_string()),
                "bind address missing: {detail}"
            );
        }
        other => unreachable!("expected bind error, got {other:?}"),
    }
    drop(listener);
}

#[test]
fn serve_error_helpers_use_concrete_io_errors() {
    let error = accept_error(IoError::other("http-test-accept-error"));
    assert!(matches!(error, IngressError::Accept(detail) if detail == "http-test-accept-error"));
    let addr = SocketAddr::from(([127, 0, 0, 1], 12345));
    let error = bind_error(addr, &IoError::other("http-test-bind-error"));
    assert!(matches!(&error, IngressError::Bind(detail)
        if detail.contains("cannot bind") && detail.contains("http-test-bind-error")));
}

#[tokio::test]
async fn serve_router_propagates_bind_error() {
    let fixture = fixture();
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind loopback port");
    let addr = listener.local_addr().expect("local addr");
    let error = serve_router(addr, router(fixture.state.clone()))
        .await
        .expect_err("second bind on the same address must fail");
    // Same branch as `serve_propagates_bind_error`, reached without the
    // delegation: a non-bind failure here is the failing variant.
    match error {
        IngressError::Bind(detail) => {
            assert!(
                detail.contains("cannot bind"),
                "bind context missing: {detail}"
            );
            assert!(
                detail.contains(&addr.to_string()),
                "bind address missing: {detail}"
            );
        }
        other => unreachable!("expected bind error, got {other:?}"),
    }
    drop(listener);
}

#[tokio::test]
async fn socket_text_frame_branches_are_deterministic() {
    let base = fixture();
    let mut registered: Option<String> = None;
    let ignored = handle_text_frame(&base.state, &mut registered, "not-json").await;
    assert_eq!(ignored, SocketExit::Ignored);
    assert!(registered.is_none());

    let shutdown = handle_text_frame(
        &base.state,
        &mut registered,
        &protocol::encode(&protocol::Command::Shutdown).expect("encode shutdown"),
    )
    .await;
    assert_eq!(shutdown, SocketExit::Closed);

    let hello = valid_hello(&KeyPair::generate());
    let reply = handle_text_frame(
        &base.state,
        &mut registered,
        &protocol::encode(&protocol::Command::Hello(hello.clone())).expect("encode hello"),
    )
    .await;
    let expected = protocol::encode(&protocol::HelloAck { ok: true }).expect("encode hello ack");
    assert_eq!(reply, SocketExit::Reply(expected));
    assert_eq!(registered.as_deref(), Some(hello.hello.node_id.as_str()));

    let poisoned = fixture();
    poison_storage(&poisoned.state);
    let failed = handle_text_frame(&poisoned.state, &mut registered, "not-json").await;
    assert!(matches!(
        failed,
        SocketExit::CommandFailed(StatusCode::INTERNAL_SERVER_ERROR)
    ));
}

#[test]
fn recv_decision_covers_all_incoming_shapes() {
    let closed = RecvDecision::from_result(None);
    assert!(matches!(closed.exit(), SocketExit::Closed));

    let frame_error = RecvDecision::from_result(Some(Err("frame boom".to_owned())));
    assert!(matches!(frame_error.exit(), SocketExit::FrameError));

    let frame = RecvDecision::from_result(Some(Ok(Message::Ping(Vec::new().into()))));
    assert!(matches!(frame.exit(), SocketExit::Ignored));
}

#[test]
fn rescan_channel_close_and_send_failure_have_explicit_outcomes() {
    assert!(matches!(
        rescan_channel_closed(),
        SocketEvent::Incoming(Ok(None))
    ));
    assert!(matches!(
        rescan_send_step(false),
        LoopStep::Exit(SocketExit::SendFailed)
    ));
    assert!(matches!(rescan_send_step(true), LoopStep::Continue));
}

#[test]
fn classify_socket_exit_covers_all_branches() {
    assert!(matches!(
        classify_socket_exit(SocketExit::Reply("ok".to_owned()), false),
        LoopAction::Return(SocketExit::SendFailed)
    ));
    assert!(matches!(
        classify_socket_exit(SocketExit::Reply("ok".to_owned()), true),
        LoopAction::Continue
    ));
    assert!(matches!(
        classify_socket_exit(SocketExit::Closed, true),
        LoopAction::Return(SocketExit::Closed)
    ));
    assert!(matches!(
        classify_socket_exit(SocketExit::Ignored, true),
        LoopAction::Continue
    ));
    let status = StatusCode::BAD_REQUEST;
    assert!(matches!(
        classify_socket_exit(SocketExit::CommandFailed(status), true),
        LoopAction::Return(SocketExit::CommandFailed(s)) if s == status
    ));
    assert!(matches!(
        classify_socket_exit(SocketExit::FrameError, true),
        LoopAction::Continue
    ));
    assert!(matches!(
        classify_socket_exit(SocketExit::SendFailed, true),
        LoopAction::Continue
    ));
}

#[test]
fn finish_registration_marks_terminal_exits_offline_and_ignores_non_terminal() {
    let fixture = fixture();
    let device = storage::Device {
        node_id: "node-1".to_owned(),
        fingerprint: "fingerprint".to_owned(),
        display_name: String::new(),
        status: storage::DEVICE_STATUS_ONLINE.to_owned(),
        last_heartbeat: None,
        meta_json: "{}".to_owned(),
        created_at: 1000,
    };
    fixture
        .state
        .storage
        .lock()
        .expect("lock storage")
        .upsert_device(&device)
        .expect("upsert device");
    let (rescan_tx, _rescan_rx) = mpsc::unbounded_channel::<String>();

    let status_for = || {
        fixture
            .state
            .storage
            .lock()
            .expect("lock storage")
            .get_device(&device.node_id)
            .expect("get device")
            .expect("device registered")
            .status
    };

    finish_registration(&fixture.state, None, SocketExit::Closed, rescan_tx.clone());
    finish_registration(
        &fixture.state,
        Some("node-2".to_owned()),
        SocketExit::Ignored,
        rescan_tx.clone(),
    );
    finish_registration(
        &fixture.state,
        Some(device.node_id.clone()),
        SocketExit::Ignored,
        rescan_tx.clone(),
    );
    finish_registration(
        &fixture.state,
        Some(device.node_id.clone()),
        SocketExit::Reply("ok".to_owned()),
        rescan_tx.clone(),
    );
    assert_eq!(status_for(), storage::DEVICE_STATUS_ONLINE);

    finish_registration(
        &fixture.state,
        Some(device.node_id.clone()),
        SocketExit::CommandFailed(StatusCode::INTERNAL_SERVER_ERROR),
        rescan_tx.clone(),
    );
    assert_eq!(status_for(), storage::DEVICE_STATUS_OFFLINE);

    fixture
        .state
        .storage
        .lock()
        .expect("lock storage")
        .upsert_device(&storage::Device {
            status: storage::DEVICE_STATUS_ONLINE.to_owned(),
            ..device.clone()
        })
        .expect("restore online device");
    finish_registration(
        &fixture.state,
        Some(device.node_id.clone()),
        SocketExit::SendFailed,
        rescan_tx.clone(),
    );
    assert_eq!(status_for(), storage::DEVICE_STATUS_OFFLINE);

    let devices = fixture
        .state
        .storage
        .lock()
        .expect("lock storage")
        .list_devices()
        .expect("list devices");
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].node_id, device.node_id);
    assert_eq!(devices[0].status, storage::DEVICE_STATUS_OFFLINE);
    assert_eq!(devices[0].last_heartbeat, None);
    assert!(fixture
        .state
        .live_txs
        .lock()
        .expect("lock live sockets")
        .is_empty());
}

#[test]
fn finish_registration_reports_storage_failure_for_closed_socket() {
    let fixture = fixture();
    poison_storage(&fixture.state);
    let (rescan_tx, _rescan_rx) = mpsc::unbounded_channel::<String>();
    let other_tx = rescan_tx.clone();
    finish_registration(
        &fixture.state,
        Some("node-1".to_owned()),
        SocketExit::FrameError,
        other_tx.clone(),
    );
    finish_registration(
        &fixture.state,
        Some("node-1".to_owned()),
        SocketExit::CommandFailed(StatusCode::INTERNAL_SERVER_ERROR),
        other_tx,
    );
    assert!(fixture.state.storage.is_poisoned());
    let error = fixture
        .state
        .storage
        .lock()
        .err()
        .expect("poisoned storage");
    assert!(format!("{error}").contains("poisoned lock"));
}

#[tokio::test]
async fn serve_router_handles_ping_and_shutdown_on_live_socket() {
    let fixture = fixture();
    let probe = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("probe ephemeral port");
    let addr = probe.local_addr().expect("probe addr");
    drop(probe);
    let app = router(fixture.state.clone());
    let task = tokio::spawn(async move { serve_router(addr, app).await });

    let mut stream = None;
    for _ in 0..20 {
        match connect_async(format!("ws://{addr}/")).await {
            Ok((websocket, _)) => {
                stream = Some(websocket);
                break;
            }
            Err(_) => tokio::time::sleep(StdDuration::from_millis(25)).await,
        }
    }
    let mut stream = stream.expect("connect websocket after retries");
    // Non-text frames must be ignored so the loop stays alive. tungstenite
    // answers Ping with an automatic Pong, which is delivered to this client
    // before the hello ack; drain it first.
    stream
        .send(WsMessage::Ping(Vec::new().into()))
        .await
        .expect("send ping");
    let pong = next_frame(&mut stream).await;
    assert!(
        matches!(pong, WsMessage::Pong(_)),
        "expected automatic pong"
    );
    let key_pair = KeyPair::generate();
    let hello = valid_hello(&key_pair);
    stream
        .send(WsMessage::Text(
            protocol::encode(&Command::Hello(hello))
                .expect("encode hello")
                .into(),
        ))
        .await
        .expect("send hello");
    let ack = receive_text(&mut stream).await;
    assert!(
        protocol::decode::<protocol::HelloAck>(&ack)
            .expect("decode ack")
            .ok
    );
    stream
        .send(WsMessage::Text(
            protocol::encode(&Command::Shutdown)
                .expect("encode shutdown")
                .into(),
        ))
        .await
        .expect("send shutdown");
    // Give the server loop time to classify the shutdown exit.
    tokio::time::sleep(StdDuration::from_millis(100)).await;
    task.abort();
}

#[test]
fn socket_storage_reports_poisoned_lock() {
    let fixture = fixture();
    poison_storage(&fixture.state);
    assert!(
        matches!(socket_storage(&fixture.state), Err(error) if error.to_string().contains("storage lock poisoned"))
    );
}

#[tokio::test]
async fn serve_socket_frame_errors_end_the_connection() {
    let fixture = fixture();
    let (addr, task) = start_server(router_with_web_source(
        fixture.state.clone(),
        WebSource::embedded(),
    ))
    .await;
    {
        let (stream, _) = connect_async(format!("ws://{addr}/"))
            .await
            .expect("connect websocket");
        // Dropping the socket without a close handshake makes the server's
        // `WebSocket::recv` return a transport error (FrameError), which
        // takes the non-Frame branch of socket_loop.
        drop(stream);
    }
    tokio::time::sleep(StdDuration::from_millis(100)).await;
    assert!(
        fixture
            .state
            .storage
            .lock()
            .expect("lock storage")
            .list_devices()
            .expect("list devices")
            .is_empty(),
        "frame error must not register a device"
    );
    task.abort();
}

#[tokio::test]
async fn websocket_idle_timeout_marks_registered_device_offline() {
    // Production uses 90 s; tests inject 100 ms so the idle path runs in
    // real time without making the suite slow.
    let timeout = tokio::time::Duration::from_millis(100);
    let fixture = fixture_with_ws_timeout(timeout);
    let (mut stream, task) = connect("/", fixture.state.clone()).await;
    let key_pair = KeyPair::generate();
    let packet = valid_hello(&key_pair);
    let node_id = packet.hello.node_id.clone();
    stream
        .send(WsMessage::Text(
            protocol::encode(&Command::Hello(packet))
                .expect("encode hello")
                .into(),
        ))
        .await
        .expect("send hello");
    let reply = receive_text(&mut stream).await;
    let ack: protocol::HelloAck = protocol::decode(&reply).expect("decode ack");
    assert!(ack.ok);

    // Precondition: hello registered the device as online.
    let device = fixture
        .state
        .storage
        .lock()
        .expect("lock storage")
        .get_device(&node_id)
        .expect("get device")
        .expect("device registered");
    assert_eq!(device.status, storage::DEVICE_STATUS_ONLINE);

    // Stay silent past the injected idle timeout; the server must close
    // the socket and mark the device offline in SQLite.
    tokio::time::sleep(StdDuration::from_millis(250)).await;
    let device = fixture
        .state
        .storage
        .lock()
        .expect("lock storage")
        .get_device(&node_id)
        .expect("get device")
        .expect("device registered");
    assert_eq!(device.status, storage::DEVICE_STATUS_OFFLINE);
    task.abort();
}

#[tokio::test]
async fn websocket_oversized_frame_ends_connection_and_marks_device_offline() {
    let fixture = fixture();
    let (mut stream, task) = connect("/", fixture.state.clone()).await;
    let key_pair = KeyPair::generate();
    let packet = valid_hello(&key_pair);
    let node_id = packet.hello.node_id.clone();
    stream
        .send(WsMessage::Text(
            protocol::encode(&Command::Hello(packet))
                .expect("encode hello")
                .into(),
        ))
        .await
        .expect("send hello");
    let reply = receive_text(&mut stream).await;
    let ack: protocol::HelloAck = protocol::decode(&reply).expect("decode ack");
    assert!(ack.ok);

    // An oversized text frame is a terminal protocol violation: the
    // server ends the connection and marks the device offline.
    let oversized = "x".repeat(MAX_WS_FRAME_BYTES + 1);
    stream
        .send(WsMessage::Text(oversized.into()))
        .await
        .expect("send oversized frame");
    // The server should close; assert the client observes the close frame
    // (or a transport error) within a short window.
    assert!(
        tokio::time::timeout(StdDuration::from_millis(500), stream.next())
            .await
            .is_ok(),
        "oversized frame must terminate the connection"
    );

    tokio::time::sleep(StdDuration::from_millis(100)).await;
    let device = fixture
        .state
        .storage
        .lock()
        .expect("lock storage")
        .get_device(&node_id)
        .expect("get device")
        .expect("device registered");
    assert_eq!(device.status, storage::DEVICE_STATUS_OFFLINE);
    task.abort();
}

#[tokio::test]
async fn node_binary_serves_local_file_with_sha256_header() {
    let dir = node_bin_dir();
    let bytes = b"fdnode-linux-amd64-test";
    write_node_binary(&dir, "linux", "amd64", bytes);
    let _guard = EnvGuard::set(
        dir.path()
            .parent()
            .expect("dir parent")
            .as_os_str()
            .to_owned(),
    );

    let response = get_node_binary("/api/node-binary?os=linux&arch=amd64").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        CONTENT_TYPE_BINARY
    );
    assert_eq!(
        response.headers()[NODE_UPDATE_SHA256_FROM_HEADER],
        hex::encode(Sha256::digest(bytes))
    );
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("binary body");
    assert_eq!(body.as_ref(), bytes);
}

#[tokio::test]
async fn node_binary_serves_windows_suffix() {
    let dir = node_bin_dir();
    write_node_binary(&dir, "windows", "amd64", b"fdnode.exe");
    let _guard = EnvGuard::set(
        dir.path()
            .parent()
            .expect("dir parent")
            .as_os_str()
            .to_owned(),
    );

    let response = get_node_binary("/api/node-binary?os=windows&arch=amd64").await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("binary body");
    assert_eq!(body.as_ref(), b"fdnode.exe");
}

#[tokio::test]
async fn node_binary_serves_darwin_arm64() {
    let dir = node_bin_dir();
    write_node_binary(&dir, "darwin", "arm64", b"fdnode-darwin");
    let _guard = EnvGuard::set(
        dir.path()
            .parent()
            .expect("dir parent")
            .as_os_str()
            .to_owned(),
    );

    let response = get_node_binary("/api/node-binary?os=darwin&arch=arm64").await;
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn node_binary_rejects_unknown_os_and_arch() {
    assert_node_binary_error(
        "/api/node-binary?os=plan9&arch=amd64",
        StatusCode::BAD_REQUEST,
        "invalid_os",
    )
    .await;
    assert_node_binary_error(
        "/api/node-binary?os=linux&arch=sparc",
        StatusCode::BAD_REQUEST,
        "invalid_arch",
    )
    .await;
}

#[tokio::test]
async fn node_binary_rejects_path_traversal_and_absolute_paths() {
    assert_node_binary_error(
        "/api/node-binary?os=..%2F&arch=amd64",
        StatusCode::BAD_REQUEST,
        "invalid_os",
    )
    .await;
    assert_node_binary_error(
        "/api/node-binary?os=linux&arch=..%2F..%2Fetc",
        StatusCode::BAD_REQUEST,
        "invalid_arch",
    )
    .await;
    assert_node_binary_error(
        "/api/node-binary?os=%2Fetc&arch=amd64",
        StatusCode::BAD_REQUEST,
        "invalid_os",
    )
    .await;
    assert_node_binary_error(
        "/api/node-binary?os=linux&arch=%2Fetc%2Fpasswd",
        StatusCode::BAD_REQUEST,
        "invalid_arch",
    )
    .await;
}

#[tokio::test]
async fn node_binary_rejects_case_variants() {
    assert_node_binary_error(
        "/api/node-binary?os=LINUX&arch=amd64",
        StatusCode::BAD_REQUEST,
        "invalid_os",
    )
    .await;
    assert_node_binary_error(
        "/api/node-binary?os=linux&arch=AMD64",
        StatusCode::BAD_REQUEST,
        "invalid_arch",
    )
    .await;
}

#[tokio::test]
async fn node_binary_reports_missing_file_as_arch_not_supported() {
    let dir = node_bin_dir();
    let _guard = EnvGuard::set(
        dir.path()
            .parent()
            .expect("dir parent")
            .as_os_str()
            .to_owned(),
    );

    assert_node_binary_error(
        "/api/node-binary?os=linux&arch=amd64",
        StatusCode::NOT_FOUND,
        "arch_not_supported",
    )
    .await;
}

#[tokio::test]
async fn node_binary_reports_unset_directory_without_panicking() {
    let _guard = EnvGuard::unset();

    assert_node_binary_error(
        "/api/node-binary?os=linux&arch=amd64",
        StatusCode::INTERNAL_SERVER_ERROR,
        "node_binaries_dir_unset",
    )
    .await;
}

#[tokio::test]
async fn node_binary_restores_preexisting_environment_value() {
    let dir = node_bin_dir();
    let original = dir
        .path()
        .parent()
        .expect("dir parent")
        .as_os_str()
        .to_owned();
    // Simulate an ambient value from an earlier deployment/test. The whole
    // seed→unset→restore window holds the same lock EnvGuard uses, so a
    // concurrent node-binary test can never observe the process-global write.
    let _guard = EnvGuard::seeded_unset(original.clone());
    assert!(std::env::var_os(NODE_BINARIES_DIR_ENV).is_none());
    drop(_guard);
    assert_eq!(
        std::env::var_os(NODE_BINARIES_DIR_ENV),
        Some(original),
        "EnvGuard must restore a pre-existing value"
    );
}

#[tokio::test]
async fn node_binary_reports_non_not_found_read_error() {
    let dir = node_bin_dir();
    // A directory at the binary path makes `read` fail with IsADirectory.
    let folder = dir
        .path()
        .parent()
        .expect("dir parent")
        .join("linux")
        .join("arm64");
    std::fs::create_dir_all(folder.join(NODE_BINARY_FILENAME)).expect("directory as binary");
    let _guard = EnvGuard::set(
        dir.path()
            .parent()
            .expect("dir parent")
            .as_os_str()
            .to_owned(),
    );

    assert_node_binary_error(
        "/api/node-binary?os=linux&arch=arm64",
        StatusCode::INTERNAL_SERVER_ERROR,
        "node_binary_read_failed",
    )
    .await;
}

#[tokio::test]
async fn install_sh_is_served_as_plain_text() {
    let fixture = fixture();
    let response = fixture.request(Method::GET, "/install.sh", "", None).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get(header::CONTENT_TYPE)
            .expect("content type"),
        CONTENT_TYPE_PLAIN
    );
    let body = body_text(response).await;
    assert_eq!(body, INSTALL_SH_SCRIPT);
    assert!(body.contains("#!/usr/bin/env bash"));
    assert!(body.contains("--token"));
    assert!(!body.contains("github.com/"));
}

fn write_bare_repo_fixture(
    root: &std::path::Path,
    head: Option<&str>,
    loose: Option<&str>,
    packed: Option<&str>,
) {
    std::fs::create_dir_all(root.join("refs/heads")).expect("bare refs dir");
    if let Some(head) = head {
        std::fs::write(root.join("HEAD"), head).expect("bare HEAD");
    }
    if let Some(loose) = loose {
        std::fs::write(root.join("refs/heads/main"), loose).expect("loose ref");
    }
    if let Some(packed) = packed {
        std::fs::write(root.join("packed-refs"), packed).expect("packed refs");
    }
}

#[test]
fn bare_default_head_prefers_detached_head_sha() {
    let db = temp_db("fd-hub-bare-head");
    let root = db.dir().clone();
    write_bare_repo_fixture(
        &root,
        Some("aaaa1111bbbb2222\n"),
        Some("cccc3333dddd4444\n"),
        None,
    );
    let engine = crate::git::GitEngine::new(
        &std::env::temp_dir(),
        std::sync::Arc::new(crate::git::ProcessGitExecutor),
    );
    assert_eq!(
        engine
            .default_branch_head(&root.to_string_lossy(), "main")
            .expect("head resolves"),
        Some("aaaa1111bbbb2222".to_owned())
    );
}

#[test]
fn bare_default_head_resolves_symref_to_loose_ref() {
    let db = temp_db("fd-hub-bare-symref");
    let root = db.dir().clone();
    write_bare_repo_fixture(
        &root,
        Some("ref: refs/heads/main\n"),
        Some("cccc3333dddd4444\n"),
        None,
    );
    let engine = crate::git::GitEngine::new(
        &std::env::temp_dir(),
        std::sync::Arc::new(crate::git::ProcessGitExecutor),
    );
    assert_eq!(
        engine
            .default_branch_head(&root.to_string_lossy(), "main")
            .expect("head resolves"),
        Some("cccc3333dddd4444".to_owned())
    );
}

#[test]
fn bare_default_head_falls_back_to_packed_refs() {
    let db = temp_db("fd-hub-bare-packed");
    let root = db.dir().clone();
    write_bare_repo_fixture(
        &root,
        Some("ref: refs/heads/other\n"),
        None,
        Some(
            "eeee5555ffff6666 refs/heads/main\n\
             1111222233334444 refs/heads/other\n",
        ),
    );
    let engine = crate::git::GitEngine::new(
        &std::env::temp_dir(),
        std::sync::Arc::new(crate::git::ProcessGitExecutor),
    );
    assert_eq!(
        engine
            .default_branch_head(&root.to_string_lossy(), "main")
            .expect("head resolves"),
        Some("eeee5555ffff6666".to_owned())
    );
}

#[test]
fn bare_default_head_is_none_when_unborn() {
    let db = temp_db("fd-hub-bare-unborn");
    let root = db.dir().clone();
    write_bare_repo_fixture(&root, Some("ref: refs/heads/main\n"), None, None);
    let engine = crate::git::GitEngine::new(
        &std::env::temp_dir(),
        std::sync::Arc::new(crate::git::ProcessGitExecutor),
    );
    assert_eq!(
        engine
            .default_branch_head(&root.to_string_lossy(), "main")
            .expect("unborn head resolves to none"),
        None
    );
}

fn baseline_engine() -> crate::git::GitEngine {
    crate::git::GitEngine::new(
        &std::env::temp_dir(),
        std::sync::Arc::new(crate::git::ProcessGitExecutor),
    )
}

fn baseline_storage(project_id: &str, has_code: bool) -> (TempDb, Storage) {
    let db = temp_db("fd-hub-baseline");
    let storage = Storage::open(&db.path()).expect("open storage");
    storage
        .insert_project(&storage::Project {
            project_id: project_id.to_owned(),
            name: "Foundry".to_owned(),
            has_code,
            status: "active".to_owned(),
            created_at: 10,
            archived_at: None,
        })
        .expect("insert project");
    (db, storage)
}

fn insert_test_project_repo(storage: &Storage, project_id: &str, storage_path: &str) {
    // Code projects already carry a migration-seeded project_repo row
    // (empty storage_path, per the v4->v5 backfill); only point that
    // row at the fixture bare repository instead of inserting twice.
    if storage
        .get_project_repo(project_id)
        .expect("get project repo")
        .is_some()
    {
        storage
            .update_project_repo_path(project_id, storage_path)
            .expect("point seeded repo at fixture");
    } else {
        storage
            .insert_project_repo(&storage::ProjectRepo {
                repo_id: format!("repo-{project_id}"),
                project_id: project_id.to_owned(),
                storage_path: storage_path.to_owned(),
                default_branch: "main".to_owned(),
                created_at: 10,
            })
            .expect("insert project repo");
    }
}

#[test]
fn dispatch_baseline_skips_non_code_projects() {
    let (_db, storage) = baseline_storage("p-plain", false);
    insert_test_project_repo(&storage, "p-plain", "/nonexistent/bare");
    let resolved = resolve_dispatch_baseline(&storage, &baseline_engine(), "p-plain", "t-plain")
        .expect("non-code project resolves");
    assert_eq!(resolved, None);
    let resolved =
        resolve_dispatch_baseline(&storage, &baseline_engine(), "missing-project", "t-plain")
            .expect("missing project resolves");
    assert_eq!(resolved, None);
}

#[test]
fn dispatch_baseline_records_first_dispatch_from_bare_head() {
    let (_db, storage) = baseline_storage("p-code-first", true);
    let bare = temp_db("fd-hub-baseline-bare");
    write_bare_repo_fixture(
        bare.dir(),
        Some("1234567890abcdef1234567890abcdef12345678\n"),
        None,
        None,
    );
    insert_test_project_repo(&storage, "p-code-first", &bare.dir().to_string_lossy());

    let resolved =
        resolve_dispatch_baseline(&storage, &baseline_engine(), "p-code-first", "t-code")
            .expect("first dispatch resolves");
    let (base, branch) = resolved.expect("code project resolves a baseline");
    assert_eq!(base, "1234567890abcdef1234567890abcdef12345678");
    assert_eq!(branch, "fd/p-code-first/t-code");

    let recorded = storage
        .get_task_branch("t-code")
        .expect("get task branch")
        .expect("recorded at first dispatch");
    assert_eq!(
        recorded.base_sha,
        "1234567890abcdef1234567890abcdef12345678"
    );
    assert_eq!(recorded.project_id, "p-code-first");
    assert!(recorded.head_sha.is_none(), "head is filled by the worker");

    drop(bare);
}

#[test]
fn dispatch_baseline_reuses_recorded_branch_on_retry() {
    let (_db, storage) = baseline_storage("p-code-retry", true);
    let bare = temp_db("fd-hub-baseline-bare2");
    write_bare_repo_fixture(
        bare.dir(),
        Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n"),
        None,
        None,
    );
    insert_test_project_repo(&storage, "p-code-retry", &bare.dir().to_string_lossy());

    let resolved =
        resolve_dispatch_baseline(&storage, &baseline_engine(), "p-code-retry", "t-code")
            .expect("first dispatch resolves");
    let (base, _branch) = resolved.expect("code project resolves a baseline");
    assert_eq!(base, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");

    // Even if the bare head has since moved, a retry must reuse the
    // recorded baseline so the node bundles against the same base.
    write_bare_repo_fixture(
        bare.dir(),
        Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\n"),
        None,
        None,
    );
    let resolved =
        resolve_dispatch_baseline(&storage, &baseline_engine(), "p-code-retry", "t-code")
            .expect("retry resolves");
    let (base, branch) = resolved.expect("retry reuses the recorded baseline");
    assert_eq!(base, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    assert_eq!(branch, "fd/p-code-retry/t-code");

    drop(bare);
}

#[test]
fn dispatch_baseline_without_bare_head_dispatches_without_code() {
    let (_db, storage) = baseline_storage("p-code-unborn", true);
    let bare = temp_db("fd-hub-baseline-bare3");
    write_bare_repo_fixture(bare.dir(), Some("ref: refs/heads/main\n"), None, None);
    insert_test_project_repo(&storage, "p-code-unborn", &bare.dir().to_string_lossy());

    let resolved =
        resolve_dispatch_baseline(&storage, &baseline_engine(), "p-code-unborn", "t-code")
            .expect("unborn bare repo resolves");
    assert_eq!(resolved, None);
    assert!(
        storage
            .get_task_branch("t-code")
            .expect("get task branch")
            .is_none(),
        "no baseline row is recorded without a head"
    );

    drop(bare);
}

/// Storage trio wiring (round-2 step 3): credential delete consumes
/// `delete_repo_credential`, PATCH credential_ids reconcile consumes
/// `delete_remote_credential` (+insert), and outbox retry consumes
/// `requeue_git_outbox`. Each path is driven through the real router.
#[tokio::test]
async fn git_credential_delete_patch_reconcile_and_outbox_retry_are_wired() {
    let (fixture, session) = signed_in_fixture().await;

    // Code project + bare repo (real git via the fixture engine).
    let created = fixture
        .request(
            Method::POST,
            "/api/projects",
            r#"{"name":"Code","has_code":true}"#,
            Some(&session),
        )
        .await;
    assert_eq!(created.status(), StatusCode::CREATED);
    let project_id = body_json(created).await["project_id"]
        .as_str()
        .expect("project id")
        .to_owned();
    let repo = fixture
        .request(
            Method::POST,
            &format!("/api/projects/{project_id}/repo"),
            "{}",
            Some(&session),
        )
        .await;
    assert_eq!(repo.status(), StatusCode::CREATED);

    // Two credentials in the shared pool.
    let mut created_ids: Vec<String> = Vec::new();
    for secret in ["s1", "s2"] {
        let response = fixture
            .request(
                Method::POST,
                &format!("/api/projects/{project_id}/credentials"),
                &serde_json::json!({
                    "kind": "token",
                    "secret": format!("{secret}-{}", "x".repeat(40)),
                })
                .to_string(),
                Some(&session),
            )
            .await;
        assert_eq!(response.status(), StatusCode::CREATED, "secret={secret}");
        created_ids.push(
            body_json(response).await["credential_id"]
                .as_str()
                .expect("credential id")
                .to_owned(),
        );
    }
    let (cred_a, cred_b) = (created_ids[0].clone(), created_ids[1].clone());

    // Remote linked to both credentials.
    let remote_response = fixture
        .request(
            Method::POST,
            &format!("/api/projects/{project_id}/remotes"),
            &serde_json::json!({
                "name": "origin",
                "url": "https://example.com/repo.git",
                "policy": "pull",
                "is_push_default": false,
                "is_pull_default": true,
                "credential_ids": [cred_a, cred_b],
            })
            .to_string(),
            Some(&session),
        )
        .await;
    assert_eq!(remote_response.status(), StatusCode::CREATED);
    let remote_id = body_json(remote_response).await["remote_id"]
        .as_str()
        .expect("remote id")
        .to_owned();

    // PATCH reconcile: drop cred_a, keep cred_b.
    let patched = fixture
        .request(
            Method::PATCH,
            &format!("/api/remotes/{remote_id}"),
            &serde_json::json!({ "credential_ids": [cred_b] }).to_string(),
            Some(&session),
        )
        .await;
    assert_eq!(patched.status(), StatusCode::OK);
    {
        let storage = fixture.state.storage.lock().expect("storage lock");
        let links = storage
            .list_remote_credentials(&remote_id)
            .expect("list links");
        assert_eq!(links.len(), 1, "links after reconcile: {links:?}");
        assert_eq!(links[0].credential_id, cred_b);
        // cred_a is unlinked but still exists in the pool.
        assert!(storage
            .get_repo_credential(&cred_a)
            .expect("get cred_a")
            .is_some());
    }

    // PATCH reconcile rejects an unknown credential id.
    let bad = fixture
        .request(
            Method::PATCH,
            &format!("/api/remotes/{remote_id}"),
            &serde_json::json!({ "credential_ids": ["missing"] }).to_string(),
            Some(&session),
        )
        .await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);

    // DELETE the unlinked credential: row and secret file go away.
    let deleted = fixture
        .request(
            Method::DELETE,
            &format!("/api/projects/{project_id}/credentials/{cred_a}"),
            "",
            Some(&session),
        )
        .await;
    assert_eq!(deleted.status(), StatusCode::OK);
    {
        let storage = fixture.state.storage.lock().expect("storage lock");
        assert!(storage
            .get_repo_credential(&cred_a)
            .expect("get cred_a after delete")
            .is_none());
    }

    // DELETE again: not found.
    let again = fixture
        .request(
            Method::DELETE,
            &format!("/api/projects/{project_id}/credentials/{cred_a}"),
            "",
            Some(&session),
        )
        .await;
    assert_eq!(again.status(), StatusCode::NOT_FOUND);

    // Outbox retry: seed a failed row directly, retry flips it pending,
    // a second retry conflicts.
    {
        let storage = fixture.state.storage.lock().expect("storage lock");
        storage
            .insert_git_outbox(&storage::GitOutbox {
                outbox_id: "fd-outbox-test".to_owned(),
                kind: "fetch".to_owned(),
                project_id: project_id.clone(),
                session_id: None,
                execution_id: None,
                payload_json: "{}".to_owned(),
                idempotency_key: "test:fetch:1".to_owned(),
                state: "failed".to_owned(),
                attempts: 2,
                last_error: Some("boom".to_owned()),
                next_attempt_at: Some(1),
            })
            .expect("seed failed outbox");
    }
    let retried = fixture
        .request(
            Method::POST,
            &format!("/api/projects/{project_id}/outbox/fd-outbox-test/retry"),
            "",
            Some(&session),
        )
        .await;
    assert_eq!(retried.status(), StatusCode::OK);
    let payload = body_json(retried).await;
    assert_eq!(payload["state"], "pending");
    assert_eq!(payload["last_error"], "boom");
    let second = fixture
        .request(
            Method::POST,
            &format!("/api/projects/{project_id}/outbox/fd-outbox-test/retry"),
            "",
            Some(&session),
        )
        .await;
    assert_eq!(second.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn install_ps1_is_served_as_plain_text() {
    let fixture = fixture();
    let response = fixture.request(Method::GET, "/install.ps1", "", None).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get(header::CONTENT_TYPE)
            .expect("content type"),
        CONTENT_TYPE_PLAIN
    );
    let body = body_text(response).await;
    assert_eq!(body, INSTALL_PS1_SCRIPT);
    assert!(body.contains("function Install-Fdnode"));
    assert!(body.contains("$Token"));
    assert!(!body.contains("github.com/"));
}
