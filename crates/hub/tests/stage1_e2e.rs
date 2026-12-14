//! Process-internal stage 1 end-to-end coverage: real Hub router, storage and
//! WebSocket ingress are exercised in one process. No real fdnode or agent is
//! spawned, so this does not claim cross-device-process verification.

use std::net::SocketAddr;
use std::time::Duration;

use axum::Router;
use futures_util::{SinkExt, StreamExt};
use hub::auth::AuthState;
use hub::http::AppState;
use hub::scheduling::RETRY_UNCHANGED;
use serde_json::{json, Value};
use storage::Storage;
use tokio::net::TcpListener;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tower::ServiceExt;

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Fixture {
    _db: test_support::TempDb,
    router: Router,
    addr: SocketAddr,
    cookie: String,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
}

impl Fixture {
    async fn new() -> Self {
        let db = test_support::TempDb::new("foundry-stage1-e2e", |error| {
            eprintln!("stage1 e2e temp cleanup failed: {error}")
        })
        .expect("create temp db");
        let now = protocol::now_millis().expect("current time");
        let (auth, setup_token) = AuthState::open(&db.path(), now).expect("open auth");
        let storage = Storage::open(&db.path()).expect("open storage");
        let state = AppState::with_external_access(
            auth,
            storage,
            false,
            std::sync::Arc::new(hub::git::GitEngine::new(
                &std::env::temp_dir(),
                std::sync::Arc::new(hub::git::ProcessGitExecutor),
            )),
        );
        let router = hub::http::router(state);
        let request = axum::http::Request::builder()
            .method("POST")
            .uri("/api/setup")
            .header("content-type", "application/json")
            .body(axum::body::Body::from(
                json!({ "token": setup_token, "password": "stage1-e2e-password" }).to_string(),
            ))
            .expect("setup request");
        let response = router
            .clone()
            .oneshot(request)
            .await
            .expect("setup response");
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let cookie = response
            .headers()
            .get(axum::http::header::SET_COOKIE)
            .expect("session cookie")
            .to_str()
            .expect("cookie text")
            .split(';')
            .next()
            .expect("cookie pair")
            .to_owned();

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind test server");
        let addr = listener.local_addr().expect("server address");
        let (shutdown, receiver) = tokio::sync::oneshot::channel::<()>();
        let server_router = router.clone();
        tokio::spawn(async move {
            let _ = axum::serve(listener, server_router)
                .with_graceful_shutdown(async {
                    let _ = receiver.await;
                })
                .await;
        });
        Self {
            _db: db,
            router,
            addr,
            cookie,
            shutdown: Some(shutdown),
        }
    }

    async fn response(
        &self,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> (axum::http::StatusCode, Value) {
        let builder = axum::http::Request::builder()
            .method(method)
            .uri(uri)
            .header("cookie", &self.cookie)
            .header("content-type", "application/json");
        let payload = body.map(|value| value.to_string()).unwrap_or_default();
        let request = builder
            .body(axum::body::Body::from(payload))
            .expect("request");
        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .expect("response");
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("response body");
        let text = String::from_utf8(bytes.to_vec()).expect("utf8 body");
        let value = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).expect("json body")
        };
        (status, value)
    }

    async fn request(&self, method: &str, uri: &str, body: Option<Value>) -> Value {
        let (status, value) = self.response(method, uri, body).await;
        assert!(
            status.is_success(),
            "{method} {uri} failed: {status} {value}"
        );
        value
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
    }
}

fn now() -> i64 {
    protocol::now_millis().expect("current time")
}

async fn wait_for_load_report(fixture: &Fixture, node_id: &str) {
    let storage = Storage::open(&fixture._db.path()).expect("open observer storage");
    for _ in 0..50 {
        if let Ok(Some(device)) = storage.get_device(node_id) {
            let meta: Value = serde_json::from_str(&device.meta_json).expect("device meta json");
            if meta["load"][protocol::HEARTBEAT_LOAD_AVG].is_number() {
                return;
            }
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("node {node_id} never reported comparable load");
}

async fn connect_node(fixture: &Fixture, key: &identity::KeyPair, agent_id: &str) -> Ws {
    let url = format!("ws://{}/ws", fixture.addr);
    let (mut socket, _) = tokio_tungstenite::connect_async(url)
        .await
        .expect("connect ws");
    let node_id = identity::node_id(&key.public_key());
    let fingerprint = identity::fingerprint(&key.public_key());
    let capabilities = vec!["acp".to_owned()];
    let message = identity::canonical_hello(&node_id, &fingerprint, &capabilities);
    let hello = protocol::Command::Hello(protocol::HelloPacket {
        hello: protocol::Hello {
            node_id: node_id.clone(),
            fingerprint: fingerprint.clone(),
            capabilities: capabilities.clone(),
        },
        signature: identity::signature_bytes(&identity::sign(key, message.as_bytes())),
        public_key: identity::public_key_bytes(&key.public_key()),
    });
    socket
        .send(Message::Text(
            protocol::encode(&hello).expect("encode hello").into(),
        ))
        .await
        .expect("send hello");
    let ack = timeout(Duration::from_secs(2), socket.next())
        .await
        .expect("hello ack timeout")
        .expect("hello ack frame")
        .expect("hello ack result");
    let Message::Text(text) = ack else {
        panic!("non-text hello ack")
    };
    let ack: protocol::HelloAck = protocol::decode(&text).expect("decode hello ack");
    assert!(ack.ok);

    let scanned_at = now();
    let capabilities = vec!["acp".to_owned()];
    let fields = identity::AgentScanFields {
        node_id: &node_id,
        fingerprint: &fingerprint,
        agent_id,
        state: protocol::AgentState::Ready.as_str(),
        capabilities: &capabilities,
        note: None,
        detected_bin: Some(agent_id),
        is_custom: false,
        scanned_at,
    };
    let signature = identity::signature_bytes(&identity::sign(
        key,
        identity::canonical_agent_scan(&fields).as_bytes(),
    ));
    let scan = protocol::AgentScanReportPacket {
        node_id: node_id.clone(),
        agent_id: agent_id.to_owned(),
        state: protocol::AgentState::Ready,
        capabilities,
        note: None,
        detected_bin: Some(agent_id.to_owned()),
        is_custom: false,
        scanned_at,
        signature,
        public_key: identity::public_key_bytes(&key.public_key()),
    };
    let frame = protocol::encode(&protocol::Command::AgentScanReport(scan)).expect("encode scan");
    socket
        .send(Message::Text(frame.into()))
        .await
        .expect("send scan");

    let timestamp = now();
    let heartbeat = protocol::Heartbeat {
        node_id: node_id.clone(),
        timestamp,
        node_version: "0.10.0".to_owned(),
        capabilities: vec![protocol::CAPABILITY_ACP.to_owned()],
        load: json!({ "load_avg": 0.1, "memory_free_ratio": 0.8, "cpu_usage": 0.1 }),
        sessions: Vec::new(),
    };
    let canonical = identity::canonical_heartbeat(
        &heartbeat.node_id,
        &fingerprint,
        heartbeat.timestamp,
        &heartbeat.node_version,
        &heartbeat.capabilities,
        &heartbeat.load,
        &heartbeat.sessions,
    );
    let hb_packet = protocol::HeartbeatPacket {
        heartbeat,
        signature: identity::signature_bytes(&identity::sign(key, canonical.as_bytes())),
        public_key: identity::public_key_bytes(&key.public_key()),
    };
    socket
        .send(Message::Text(
            protocol::encode(&protocol::Command::Heartbeat(hb_packet))
                .expect("encode heartbeat")
                .into(),
        ))
        .await
        .expect("send heartbeat");
    tokio::task::yield_now().await;
    socket
}

#[tokio::test]
async fn two_tasks_route_to_two_devices_with_isolated_worktrees() {
    let fixture = Fixture::new().await;
    let node_a = identity::KeyPair::generate();
    let node_b = identity::KeyPair::generate();
    let id_a = identity::node_id(&node_a.public_key());
    let id_b = identity::node_id(&node_b.public_key());
    let mut socket_a = connect_node(&fixture, &node_a, "agent-a").await;
    let mut socket_b = connect_node(&fixture, &node_b, "agent-b").await;
    wait_for_load_report(&fixture, &id_a).await;
    wait_for_load_report(&fixture, &id_b).await;

    let project = fixture
        .request(
            "POST",
            "/api/projects",
            Some(json!({ "name": "e2e", "has_code": true })),
        )
        .await;
    let project_id = project["project_id"].as_str().expect("project id");
    for (node_id, root) in [
        (id_a.as_str(), "/tmp/foundry-e2e-a"),
        (id_b.as_str(), "/tmp/foundry-e2e-b"),
    ] {
        fixture
            .request(
                "POST",
                &format!("/api/projects/{project_id}/bindings"),
                Some(json!({ "node_id": node_id, "root_path": root })),
            )
            .await;
    }
    let task_a = fixture
        .request(
            "POST",
            &format!("/api/projects/{project_id}/tasks"),
            Some(json!({
                "title": "A", "prompt": "do a", "done_when_description": "a done",
                "allowed_node_ids": [id_a], "allowed_agent_ids": ["agent-a"]
            })),
        )
        .await;
    let task_b = fixture
        .request(
            "POST",
            &format!("/api/projects/{project_id}/tasks"),
            Some(json!({
                "title": "B", "prompt": "do b", "done_when_description": "b done",
                "allowed_node_ids": [id_b], "allowed_agent_ids": ["agent-b"]
            })),
        )
        .await;
    let id_a_task = task_a["task_id"].as_str().expect("task a id");
    let id_b_task = task_b["task_id"].as_str().expect("task b id");

    let assign_a = fixture
        .request("POST", &format!("/api/tasks/{id_a_task}/assign"), None)
        .await;
    let assign_b = fixture
        .request("POST", &format!("/api/tasks/{id_b_task}/assign"), None)
        .await;
    assert_ne!(assign_a["execution_id"], assign_b["execution_id"]);

    let frame_a = timeout(Duration::from_secs(2), socket_a.next())
        .await
        .expect("frame a timeout")
        .expect("frame a")
        .expect("frame a result");
    let frame_b = timeout(Duration::from_secs(2), socket_b.next())
        .await
        .expect("frame b timeout")
        .expect("frame b")
        .expect("frame b result");
    let Message::Text(text_a) = frame_a else {
        panic!("non-text frame a")
    };
    let Message::Text(text_b) = frame_b else {
        panic!("non-text frame b")
    };
    let command_a: protocol::Command = protocol::decode(&text_a).expect("decode a");
    let command_b: protocol::Command = protocol::decode(&text_b).expect("decode b");
    let mut assign_a_frame = None;
    let mut assign_b_frame = None;
    for command in [command_a, command_b] {
        if let protocol::Command::TaskAssign(assign) = command {
            if assign.node_id == id_a {
                assign_a_frame = Some(assign);
            } else if assign.node_id == id_b {
                assign_b_frame = Some(assign);
            }
        }
    }
    let assign_a_frame = assign_a_frame.expect("task assign a");
    let assign_b_frame = assign_b_frame.expect("task assign b");
    assert_eq!(assign_a_frame.node_id, id_a);
    assert_eq!(assign_b_frame.node_id, id_b);
    assert_eq!(assign_a_frame.cwd, "/tmp/foundry-e2e-a");
    assert_eq!(assign_b_frame.cwd, "/tmp/foundry-e2e-b");
    assert!(
        assign_a_frame
            .worktree_path
            .starts_with("/tmp/foundry-e2e-a/.worktrees/"),
        "worktree a must stay under its project binding"
    );
    assert!(
        assign_b_frame
            .worktree_path
            .starts_with("/tmp/foundry-e2e-b/.worktrees/"),
        "worktree b must stay under its project binding"
    );
    assert_ne!(assign_a_frame.worktree_path, assign_b_frame.worktree_path);

    let executions_a = fixture
        .request("GET", &format!("/api/tasks/{id_a_task}/executions"), None)
        .await;
    let executions_b = fixture
        .request("GET", &format!("/api/tasks/{id_b_task}/executions"), None)
        .await;
    let list_a = executions_a["executions"]
        .as_array()
        .expect("executions a array");
    let list_b = executions_b["executions"]
        .as_array()
        .expect("executions b array");
    assert_eq!(list_a.len(), 1);
    assert_eq!(list_b.len(), 1);
    assert_eq!(list_a[0]["project_id"], project_id);
    assert_eq!(list_b[0]["project_id"], project_id);
    assert_eq!(list_a[0]["node_id"], id_a);
    assert_eq!(list_b[0]["node_id"], id_b);
    assert_ne!(list_a[0]["execution_id"], list_b[0]["execution_id"]);
}

#[tokio::test]
async fn retry_with_same_conditions_is_refused() {
    let fixture = Fixture::new().await;
    let key = identity::KeyPair::generate();
    let node_id = identity::node_id(&key.public_key());
    let mut socket = connect_node(&fixture, &key, "agent-only").await;
    wait_for_load_report(&fixture, &node_id).await;
    let project = fixture
        .request(
            "POST",
            "/api/projects",
            Some(json!({ "name": "retry-e2e", "has_code": true })),
        )
        .await;
    let project_id = project["project_id"].as_str().expect("project id");
    fixture
        .request(
            "POST",
            &format!("/api/projects/{project_id}/bindings"),
            Some(json!({ "node_id": node_id, "root_path": "/tmp/foundry-e2e-retry" })),
        )
        .await;
    let task = fixture
        .request(
            "POST",
            &format!("/api/projects/{project_id}/tasks"),
            Some(json!({
                "title": "retry", "prompt": "retry work", "done_when_description": "retry done",
                "allowed_node_ids": [node_id], "allowed_agent_ids": ["agent-only"]
            })),
        )
        .await;
    let task_id = task["task_id"].as_str().expect("task id");
    let assigned = fixture
        .request("POST", &format!("/api/tasks/{task_id}/assign"), None)
        .await;
    let execution_id = assigned["execution_id"].as_str().expect("execution id");
    let frame = timeout(Duration::from_secs(2), socket.next())
        .await
        .expect("retry frame timeout")
        .expect("retry frame")
        .expect("retry frame result");
    let Message::Text(text) = frame else {
        panic!("non-text retry frame")
    };
    let protocol::Command::TaskAssign(assign) =
        protocol::decode::<protocol::Command>(&text).expect("decode retry frame")
    else {
        panic!("expected TaskAssign frame");
    };
    assert_eq!(assign.execution_id, execution_id);
    assert_eq!(assign.task_id, task_id);
    assert_eq!(assign.node_id, node_id);

    // Drive the failure through the real node→Hub report path instead of
    // editing storage directly: the retry refusal below is only meaningful
    // if handle_task_state actually landed the failed state.
    let report = protocol::TaskStateReportPacket {
        execution_id: execution_id.to_owned(),
        task_id: task_id.to_owned(),
        node_id: node_id.clone(),
        state: protocol::vocabulary::TaskState::Failed,
        reason: Some("e2e simulated failure".to_owned()),
        output_json: None,
        finished_at: Some(now()),
    };
    socket
        .send(Message::Text(
            protocol::encode(&protocol::Command::TaskStateReport(report))
                .expect("encode failure report")
                .into(),
        ))
        .await
        .expect("send failure report");

    // The report is applied asynchronously by the storage actor; poll the
    // public API until the task observation reflects the failed state and
    // the failure reason, then retry must refuse the unchanged conditions.
    let mut failed_task: Option<Value> = None;
    for _ in 0..50 {
        let tasks = fixture
            .request("GET", &format!("/api/projects/{project_id}/tasks"), None)
            .await;
        if let Some(task) = tasks["tasks"]
            .as_array()
            .and_then(|items| items.iter().find(|item| item["task_id"] == task_id))
            .filter(|item| item["state"] == protocol::vocabulary::TASK_STATE_FAILED)
        {
            failed_task = Some(task.clone());
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let failed_task = failed_task.expect("task never became failed via TaskStateReport");
    assert_eq!(
        failed_task["failure_reason"].as_str(),
        Some("e2e simulated failure")
    );
    let (status, response) = fixture
        .response("POST", &format!("/api/tasks/{task_id}/retry"), None)
        .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT);
    assert_eq!(response["error"], RETRY_UNCHANGED);
}
