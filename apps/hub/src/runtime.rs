use crate::auth::{AppError, OkResponse};
use acp::{AgentProbe, RegistryEntry, SessionSummary};
use axum::extract::State;
use axum::Json;
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const OFFLINE_AFTER: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AdmissionToken {
    pub token: String,
    pub revoked: bool,
    pub used: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct JoinRequest {
    pub token: String,
    pub node_name: String,
    pub fingerprint: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct HeartbeatRequest {
    pub node_name: String,
    pub fingerprint: String,
    #[serde(default)]
    pub last_scan_epoch: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct HeartbeatResponse {
    pub ok: bool,
    pub scan_epoch: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AgentReportRequest {
    pub node_name: String,
    pub fingerprint: String,
    pub agents: Vec<AgentProbe>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SessionReportRequest {
    pub node_name: String,
    pub fingerprint: String,
    pub sessions: Vec<SessionSummary>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ManualBinRequest {
    pub bin: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SessionCreateRequest {
    pub title: String,
    pub node_name: String,
    pub agent: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SessionResumeRequest {
    pub session_id: String,
    pub fd_node: String,
    pub fd_agent: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct NodeProjection {
    pub name: String,
    pub fingerprint: String,
    pub status: String,
    pub last_seen: u64,
    pub agents: Vec<AgentProbe>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct NotificationRecord {
    pub id: u64,
    pub kind: String,
    pub title: String,
    pub meta: String,
    pub read: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AuditRecord {
    pub id: u64,
    pub object: String,
    pub action: String,
    pub source: String,
    pub result: String,
    pub at: u64,
}

#[derive(Clone, Debug)]
struct NodeRecord {
    name: String,
    fingerprint: String,
    last_seen: SystemTime,
    agents: Vec<AgentProbe>,
    sessions: Vec<SessionSummary>,
}

impl NodeRecord {
    fn new(name: String, fingerprint: String) -> Self {
        Self {
            name,
            fingerprint,
            last_seen: SystemTime::now(),
            agents: Vec::new(),
            sessions: Vec::new(),
        }
    }
}

#[derive(Default)]
struct RuntimeInner {
    tokens: Vec<AdmissionToken>,
    nodes: HashMap<String, NodeRecord>,
    registry: Vec<RegistryEntry>,
    manual_bins: Vec<String>,
    scan_epoch: u64,
    notifications: Vec<NotificationRecord>,
    audit: Vec<AuditRecord>,
    next_id: u64,
}

#[derive(Clone, Default)]
pub struct RuntimeState {
    inner: Arc<Mutex<RuntimeInner>>,
}

impl RuntimeState {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, RuntimeInner>, AppError> {
        self.inner
            .lock()
            .map_err(|error| AppError::Internal(error.to_string()))
    }

    fn next_id(inner: &mut RuntimeInner) -> u64 {
        inner.next_id += 1;
        inner.next_id
    }

    fn record_audit(inner: &mut RuntimeInner, object: &str, action: &str, result: &str) {
        let record = AuditRecord {
            id: Self::next_id(inner),
            object: object.to_string(),
            action: action.to_string(),
            source: "node".to_string(),
            result: result.to_string(),
            at: unix_seconds(SystemTime::now()),
        };
        inner.audit.push(record);
    }

    fn notify(inner: &mut RuntimeInner, kind: &str, title: &str, meta: &str) {
        let record = NotificationRecord {
            id: Self::next_id(inner),
            kind: kind.to_string(),
            title: title.to_string(),
            meta: meta.to_string(),
            read: false,
        };
        inner.notifications.push(record);
    }

    pub fn create_token(&self) -> Result<String, AppError> {
        let mut bytes = [0u8; 32];
        OsRng.fill_bytes(&mut bytes);
        let token: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        let mut inner = self.lock()?;
        inner.tokens.push(AdmissionToken {
            token: token.clone(),
            revoked: false,
            used: false,
        });
        Ok(token)
    }

    pub fn revoke_token(&self, token: &str) -> Result<OkResponse, AppError> {
        let mut inner = self.lock()?;
        let record = inner
            .tokens
            .iter_mut()
            .find(|record| record.token == token && !record.revoked)
            .ok_or(AppError::BadRequest("token not found"))?;
        record.revoked = true;
        Ok(OkResponse { ok: true })
    }

    pub fn join(&self, request: JoinRequest) -> Result<OkResponse, AppError> {
        let mut inner = self.lock()?;
        let token = inner
            .tokens
            .iter_mut()
            .find(|record| record.token == request.token)
            .ok_or(AppError::BadRequest("invalid token"))?;
        if token.revoked || token.used {
            return Err(AppError::BadRequest("token unavailable"));
        }
        token.used = true;
        let node = NodeRecord::new(request.node_name.clone(), request.fingerprint.clone());
        inner.nodes.insert(request.fingerprint.clone(), node);
        Self::notify(
            &mut inner,
            "系统",
            &format!("节点 {} 已接入", request.node_name),
            &format!("指纹 {}", request.fingerprint),
        );
        Self::record_audit(&mut inner, &request.node_name, "节点接入", "成功");
        Ok(OkResponse { ok: true })
    }

    pub fn heartbeat(&self, request: HeartbeatRequest) -> Result<HeartbeatResponse, AppError> {
        let mut inner = self.lock()?;
        let node = inner
            .nodes
            .get_mut(&request.fingerprint)
            .ok_or(AppError::BadRequest("unknown node"))?;
        if node.name != request.node_name {
            return Err(AppError::BadRequest("node name mismatch"));
        }
        node.last_seen = SystemTime::now();
        Ok(HeartbeatResponse {
            ok: true,
            scan_epoch: inner.scan_epoch,
        })
    }

    pub fn report_agents(&self, request: AgentReportRequest) -> Result<OkResponse, AppError> {
        let mut inner = self.lock()?;
        let node = inner
            .nodes
            .get_mut(&request.fingerprint)
            .ok_or(AppError::BadRequest("unknown node"))?;
        node.agents = request.agents.clone();
        for agent in request.agents.iter().filter(|agent| agent.status != "能用") {
            Self::notify(
                &mut inner,
                "失败",
                &format!("Agent {} {}", agent.name, agent.status),
                &format!("{} · {}", request.node_name, agent.fd_node),
            );
            Self::record_audit(&mut inner, &agent.name, "ACP initialize", &agent.status);
        }
        Ok(OkResponse { ok: true })
    }

    pub fn report_sessions(&self, request: SessionReportRequest) -> Result<OkResponse, AppError> {
        let mut inner = self.lock()?;
        let node = inner
            .nodes
            .get_mut(&request.fingerprint)
            .ok_or(AppError::BadRequest("unknown node"))?;
        node.sessions = request.sessions;
        Ok(OkResponse { ok: true })
    }

    pub fn nodes(&self) -> Result<Vec<NodeProjection>, AppError> {
        let inner = self.lock()?;
        let now = SystemTime::now();
        let mut rows: Vec<NodeProjection> = inner
            .nodes
            .values()
            .map(|node| NodeProjection {
                name: node.name.clone(),
                fingerprint: node.fingerprint.clone(),
                status: if online(node.last_seen, now) {
                    "在线".to_string()
                } else {
                    "离线".to_string()
                },
                last_seen: unix_seconds(node.last_seen),
                agents: node.agents.clone(),
            })
            .collect();
        rows.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(rows)
    }

    pub fn registry(&self) -> Result<Vec<RegistryEntry>, AppError> {
        let inner = self.lock()?;
        Ok(inner.registry.clone())
    }

    pub fn set_registry(&self, entries: Vec<RegistryEntry>) -> Result<(), AppError> {
        let mut inner = self.lock()?;
        inner.registry = entries;
        Ok(())
    }

    pub fn add_manual_bin(&self, bin: String) -> Result<OkResponse, AppError> {
        if !Path::new(&bin).is_file() {
            return Err(AppError::BadRequest("bin not found"));
        }
        let mut inner = self.lock()?;
        if !inner.manual_bins.contains(&bin) {
            inner.manual_bins.push(bin);
        }
        Ok(OkResponse { ok: true })
    }

    pub fn manual_bins(&self) -> Result<Vec<String>, AppError> {
        let inner = self.lock()?;
        Ok(inner.manual_bins.clone())
    }

    pub fn request_scan(&self) -> Result<u64, AppError> {
        let mut inner = self.lock()?;
        inner.scan_epoch += 1;
        Ok(inner.scan_epoch)
    }

    pub fn sessions(&self) -> Result<Vec<SessionSummary>, AppError> {
        let inner = self.lock()?;
        let mut rows: Vec<SessionSummary> = inner
            .nodes
            .values()
            .flat_map(|node| node.sessions.clone())
            .collect();
        rows.sort_by(|left, right| left.id.cmp(&right.id));
        Ok(rows)
    }

    pub fn create_session(&self, request: SessionCreateRequest) -> Result<OkResponse, AppError> {
        let mut inner = self.lock()?;
        let session_id = format!("s{}", Self::next_id(&mut inner));
        Self::notify(
            &mut inner,
            "完成",
            &format!("会话 {} 已创建", request.title),
            &format!("{} · {}", request.node_name, request.agent),
        );
        Self::record_audit(&mut inner, &session_id, "会话创建", "成功");
        Ok(OkResponse { ok: true })
    }

    pub fn resume_session(&self, request: SessionResumeRequest) -> Result<OkResponse, AppError> {
        let mut inner = self.lock()?;
        Self::notify(
            &mut inner,
            "完成",
            &format!("会话 {} 已恢复", request.session_id),
            &format!("{} · {}", request.fd_node, request.fd_agent),
        );
        Self::record_audit(&mut inner, &request.session_id, "session/resume", "成功");
        Ok(OkResponse { ok: true })
    }

    pub fn notifications(&self) -> Result<Vec<NotificationRecord>, AppError> {
        let inner = self.lock()?;
        let mut rows = inner.notifications.clone();
        rows.sort_by_key(|row| std::cmp::Reverse(row.id));
        Ok(rows)
    }

    pub fn read_all(&self) -> Result<OkResponse, AppError> {
        let mut inner = self.lock()?;
        for record in inner.notifications.iter_mut() {
            record.read = true;
        }
        Ok(OkResponse { ok: true })
    }

    pub fn audit(&self) -> Result<Vec<AuditRecord>, AppError> {
        let inner = self.lock()?;
        let mut rows = inner.audit.clone();
        rows.sort_by_key(|row| std::cmp::Reverse(row.id));
        Ok(rows)
    }
}

fn online(last_seen: SystemTime, now: SystemTime) -> bool {
    now.duration_since(last_seen).unwrap_or(Duration::ZERO) < OFFLINE_AFTER
}

fn unix_seconds(value: SystemTime) -> u64 {
    value
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn entry() -> RegistryEntry {
        RegistryEntry {
            id: "amp".to_string(),
            name: "Amp".to_string(),
            version: "0.13.0".to_string(),
            description: "ACP agent".to_string(),
            repository: "https://example.invalid/amp".to_string(),
            license: "Apache-2.0".to_string(),
            icon: "A".to_string(),
            distribution: "binary".to_string(),
            auth_methods: Vec::new(),
        }
    }

    fn probe(status: &str) -> AgentProbe {
        AgentProbe {
            id: "amp".to_string(),
            name: "Amp".to_string(),
            status: status.to_string(),
            fd_node: "devbox".to_string(),
            fd_reason: None,
        }
    }

    fn joined() -> RuntimeState {
        let state = RuntimeState::new();
        let token = state.create_token().unwrap();
        state
            .join(JoinRequest {
                token,
                node_name: "devbox".to_string(),
                fingerprint: "fp".to_string(),
            })
            .unwrap();
        state
    }

    #[test]
    fn token_lifecycle_is_one_time() {
        let state = RuntimeState::new();
        let token = state.create_token().unwrap();
        assert!(state.revoke_token("missing").is_err());
        assert!(state.revoke_token(&token).is_ok());
        assert!(state.revoke_token(&token).is_err());
        let fresh = state.create_token().unwrap();
        let request = JoinRequest {
            token: fresh.clone(),
            node_name: "devbox".to_string(),
            fingerprint: "fp".to_string(),
        };
        assert!(state.join(request.clone()).is_ok());
        assert!(state.join(request).is_err());
        assert!(state
            .join(JoinRequest {
                token: "unknown".to_string(),
                node_name: "devbox".to_string(),
                fingerprint: "fp2".to_string(),
            })
            .is_err());
    }

    #[test]
    fn heartbeat_requires_known_node_and_matching_name() {
        let state = joined();
        assert!(state
            .heartbeat(HeartbeatRequest {
                node_name: "devbox".to_string(),
                fingerprint: "missing".to_string(),
                last_scan_epoch: 0,
            })
            .is_err());
        assert!(state
            .heartbeat(HeartbeatRequest {
                node_name: "other".to_string(),
                fingerprint: "fp".to_string(),
                last_scan_epoch: 0,
            })
            .is_err());
        let response = state
            .heartbeat(HeartbeatRequest {
                node_name: "devbox".to_string(),
                fingerprint: "fp".to_string(),
                last_scan_epoch: 0,
            })
            .unwrap();
        assert!(response.ok);
    }

    #[test]
    fn reports_nodes_registry_and_sessions() {
        let state = joined();
        assert!(state
            .report_agents(AgentReportRequest {
                node_name: "devbox".to_string(),
                fingerprint: "missing".to_string(),
                agents: Vec::new(),
            })
            .is_err());
        assert!(state
            .report_agents(AgentReportRequest {
                node_name: "devbox".to_string(),
                fingerprint: "fp".to_string(),
                agents: vec![probe("能用"), probe("起不来")],
            })
            .is_ok());
        assert!(state
            .report_sessions(SessionReportRequest {
                node_name: "devbox".to_string(),
                fingerprint: "missing".to_string(),
                sessions: Vec::new(),
            })
            .is_err());
        let session = SessionSummary {
            id: "s1".to_string(),
            title: "会话".to_string(),
            cwd: "/tmp".to_string(),
            fd_node: None,
            fd_agent: None,
            fd_status: None,
        };
        assert!(state
            .report_sessions(SessionReportRequest {
                node_name: "devbox".to_string(),
                fingerprint: "fp".to_string(),
                sessions: vec![session],
            })
            .is_ok());
        let nodes = state.nodes().unwrap();
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].status, "在线");
        assert_eq!(nodes[0].agents.len(), 2);
        assert_eq!(state.sessions().unwrap().len(), 1);
        assert!(state.set_registry(vec![entry()]).is_ok());
        assert_eq!(state.registry().unwrap().len(), 1);
    }

    #[test]
    fn offline_nodes_are_projected() {
        let state = joined();
        {
            let mut inner = state.lock().unwrap();
            let node = inner.nodes.get_mut("fp").unwrap();
            node.last_seen = SystemTime::now() - OFFLINE_AFTER - Duration::from_secs(1);
        }
        assert_eq!(state.nodes().unwrap()[0].status, "离线");
    }

    #[test]
    fn scan_and_manual_bin_flow() {
        let state = joined();
        let path = std::env::temp_dir().join("foundry-test-bin");
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(b"#!/bin/sh\n").unwrap();
        drop(file);
        let bin = path.to_string_lossy().to_string();
        assert!(state.add_manual_bin("missing-bin".to_string()).is_err());
        assert!(state.add_manual_bin(bin.clone()).is_ok());
        assert!(state.add_manual_bin(bin.clone()).is_ok());
        assert_eq!(state.manual_bins().unwrap(), vec![bin]);
        assert_eq!(state.request_scan().unwrap(), 1);
        let response = state
            .heartbeat(HeartbeatRequest {
                node_name: "devbox".to_string(),
                fingerprint: "fp".to_string(),
                last_scan_epoch: 0,
            })
            .unwrap();
        assert_eq!(response.scan_epoch, 1);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn session_events_and_notifications_flow() {
        let state = joined();
        assert!(state
            .create_session(SessionCreateRequest {
                title: "新会话".to_string(),
                node_name: "devbox".to_string(),
                agent: "opencode".to_string(),
            })
            .is_ok());
        assert!(state
            .resume_session(SessionResumeRequest {
                session_id: "s1".to_string(),
                fd_node: "devbox".to_string(),
                fd_agent: "opencode".to_string(),
            })
            .is_ok());
        let notices = state.notifications().unwrap();
        assert_eq!(notices.len(), 3);
        assert!(notices.iter().any(|notice| !notice.read));
        assert!(state.read_all().is_ok());
        assert!(state
            .notifications()
            .unwrap()
            .iter()
            .all(|notice| notice.read));
        let audit = state.audit().unwrap();
        assert_eq!(audit.len(), 3);
        assert_eq!(audit[0].object, "s1");
    }

    #[test]
    fn lock_poison_is_reported() {
        let state = RuntimeState::new();
        let clone = state.clone();
        let handle = std::thread::spawn(move || {
            let _guard = clone.inner.lock().unwrap();
            panic!("poison");
        });
        assert!(handle.join().is_err());
        assert!(state.lock().is_err());
    }
}

#[cfg(test)]
mod route_tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use axum::routing::{get, post};
    use axum::Router;
    use tower::ServiceExt;

    fn app() -> (RuntimeState, Router) {
        let runtime = RuntimeState::new();
        let router = Router::new()
            .route("/api/nodes", get(nodes))
            .route("/api/nodes/join", post(join))
            .route("/api/nodes/heartbeat", post(heartbeat))
            .route("/api/nodes/agents", post(report_agents))
            .route("/api/nodes/sessions", post(report_sessions))
            .route("/api/nodes/tokens", get(list_tokens).post(create_token))
            .route("/api/nodes/tokens/revoke", post(revoke_token))
            .route("/api/registry", get(registry).post(set_registry))
            .route("/api/registry/scan", post(request_scan))
            .route("/api/registry/bin", post(add_manual_bin))
            .route("/api/registry/bins", get(manual_bins))
            .route("/api/sessions", get(sessions).post(create_session))
            .route("/api/sessions/resume", post(resume_session))
            .route("/api/notifications", get(notifications))
            .route("/api/notifications/read-all", post(read_all))
            .route("/api/audit", get(audit))
            .with_state(runtime.clone());
        (runtime, router)
    }

    async fn post_body(router: &Router, uri: &str, body: &str) -> axum::response::Response {
        router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(uri)
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    async fn get_body(router: &Router, uri: &str) -> axum::response::Response {
        router
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn node_routes_cover_join_and_projection() {
        let (_runtime, router) = app();
        let response = post_body(&router, "/api/nodes/tokens", "").await;
        assert_eq!(response.status(), 200);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let token: AdmissionToken = serde_json::from_slice(&body).unwrap();
        let response = get_body(&router, &format!("/api/nodes/tokens?token={}", token.token)).await;
        assert_eq!(response.status(), 200);

        let join = format!(
            r#"{{"token":"{}","node_name":"devbox","fingerprint":"fp"}}"#,
            token.token
        );
        assert_eq!(
            post_body(&router, "/api/nodes/join", &join).await.status(),
            200
        );
        assert_eq!(
            post_body(&router, "/api/nodes/join", &join).await.status(),
            400
        );
        let response = get_body(&router, "/api/nodes").await;
        assert_eq!(response.status(), 200);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let nodes: Vec<NodeProjection> = serde_json::from_slice(&body).unwrap();
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].name, "devbox");
    }

    #[tokio::test]
    async fn runtime_routes_cover_registry_sessions_and_events() {
        let (runtime, router) = app();
        let token = runtime.create_token().unwrap();
        assert_eq!(
            post_body(
                &router,
                "/api/nodes/join",
                &format!(
                    r#"{{"token":"{}","node_name":"devbox","fingerprint":"fp"}}"#,
                    token
                ),
            )
            .await
            .status(),
            200
        );
        assert_eq!(
            post_body(
                &router,
                "/api/nodes/heartbeat",
                r#"{"node_name":"devbox","fingerprint":"fp","last_scan_epoch":0}"#,
            )
            .await
            .status(),
            200
        );
        assert_eq!(
            post_body(
                &router,
                "/api/nodes/agents",
                r#"{"node_name":"devbox","fingerprint":"fp","agents":[{"id":"a","name":"Amp","status":"能用","fd_node":"devbox"}]}"#,
            )
            .await
            .status(),
            200
        );
        assert_eq!(
            post_body(
                &router,
                "/api/nodes/sessions",
                r#"{"node_name":"devbox","fingerprint":"fp","sessions":[{"id":"s1","title":"会话","cwd":"/tmp"}]}"#,
            )
            .await
            .status(),
            200
        );
        assert_eq!(get_body(&router, "/api/sessions").await.status(), 200);
        assert_eq!(
            post_body(
                &router,
                "/api/sessions",
                r#"{"title":"新会话","node_name":"devbox","agent":"opencode"}"#,
            )
            .await
            .status(),
            200
        );
        assert_eq!(
            post_body(
                &router,
                "/api/sessions/resume",
                r#"{"session_id":"s1","fd_node":"devbox","fd_agent":"opencode"}"#,
            )
            .await
            .status(),
            200
        );
        assert_eq!(
            post_body(
                &router,
                "/api/registry",
                r#"[{"id":"a","name":"Amp","version":"1","description":"d","repository":"r","license":"Apache-2.0","icon":"A","distribution":"binary","authMethods":[]}]"#,
            )
            .await
            .status(),
            200
        );
        assert_eq!(get_body(&router, "/api/registry").await.status(), 200);
        assert_eq!(
            post_body(&router, "/api/registry/scan", "").await.status(),
            200
        );
        assert_eq!(
            post_body(&router, "/api/registry/bin", r#"{"bin":"missing"}"#)
                .await
                .status(),
            400
        );
        assert_eq!(get_body(&router, "/api/registry/bins").await.status(), 200);
        assert_eq!(get_body(&router, "/api/notifications").await.status(), 200);
        assert_eq!(
            post_body(&router, "/api/notifications/read-all", "")
                .await
                .status(),
            200
        );
        assert_eq!(get_body(&router, "/api/audit").await.status(), 200);
    }

    #[tokio::test]
    async fn token_revoke_route_returns_bad_request_when_missing() {
        let (_runtime, router) = app();
        let response = post_body(
            &router,
            "/api/nodes/tokens/revoke",
            r#"{"token":"missing"}"#,
        )
        .await;
        assert_eq!(response.status(), 400);
    }
}

pub async fn nodes(
    State(state): State<RuntimeState>,
) -> Result<Json<Vec<NodeProjection>>, AppError> {
    Ok(Json(state.nodes()?))
}

pub async fn join(
    State(state): State<RuntimeState>,
    Json(request): Json<JoinRequest>,
) -> Result<Json<OkResponse>, AppError> {
    Ok(Json(state.join(request)?))
}

pub async fn heartbeat(
    State(state): State<RuntimeState>,
    Json(request): Json<HeartbeatRequest>,
) -> Result<Json<HeartbeatResponse>, AppError> {
    Ok(Json(state.heartbeat(request)?))
}

pub async fn report_agents(
    State(state): State<RuntimeState>,
    Json(request): Json<AgentReportRequest>,
) -> Result<Json<OkResponse>, AppError> {
    Ok(Json(state.report_agents(request)?))
}

pub async fn report_sessions(
    State(state): State<RuntimeState>,
    Json(request): Json<SessionReportRequest>,
) -> Result<Json<OkResponse>, AppError> {
    Ok(Json(state.report_sessions(request)?))
}

pub async fn list_tokens(
    State(state): State<RuntimeState>,
    axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>,
) -> Result<Json<Vec<AdmissionToken>>, AppError> {
    let inner = state.lock()?;
    let rows = inner
        .tokens
        .iter()
        .filter(|token| {
            query
                .get("token")
                .map(|value| value == &token.token)
                .unwrap_or(true)
        })
        .cloned()
        .collect();
    Ok(Json(rows))
}

pub async fn create_token(
    State(state): State<RuntimeState>,
) -> Result<Json<AdmissionToken>, AppError> {
    let token = state.create_token()?;
    Ok(Json(AdmissionToken {
        token,
        revoked: false,
        used: false,
    }))
}

pub async fn revoke_token(
    State(state): State<RuntimeState>,
    Json(request): Json<serde_json::Value>,
) -> Result<Json<OkResponse>, AppError> {
    let token = request
        .get("token")
        .and_then(|value| value.as_str())
        .ok_or(AppError::BadRequest("token is required"))?;
    Ok(Json(state.revoke_token(token)?))
}

pub async fn registry(
    State(state): State<RuntimeState>,
) -> Result<Json<Vec<RegistryEntry>>, AppError> {
    Ok(Json(state.registry()?))
}

pub async fn set_registry(
    State(state): State<RuntimeState>,
    Json(entries): Json<Vec<RegistryEntry>>,
) -> Result<Json<OkResponse>, AppError> {
    state.set_registry(entries)?;
    Ok(Json(OkResponse { ok: true }))
}

pub async fn request_scan(
    State(state): State<RuntimeState>,
) -> Result<Json<serde_json::Value>, AppError> {
    let scan_epoch = state.request_scan()?;
    Ok(Json(serde_json::json!({ "scan_epoch": scan_epoch })))
}

pub async fn add_manual_bin(
    State(state): State<RuntimeState>,
    Json(request): Json<ManualBinRequest>,
) -> Result<Json<OkResponse>, AppError> {
    Ok(Json(state.add_manual_bin(request.bin)?))
}

pub async fn manual_bins(State(state): State<RuntimeState>) -> Result<Json<Vec<String>>, AppError> {
    Ok(Json(state.manual_bins()?))
}

pub async fn sessions(
    State(state): State<RuntimeState>,
) -> Result<Json<Vec<SessionSummary>>, AppError> {
    Ok(Json(state.sessions()?))
}

pub async fn create_session(
    State(state): State<RuntimeState>,
    Json(request): Json<SessionCreateRequest>,
) -> Result<Json<OkResponse>, AppError> {
    Ok(Json(state.create_session(request)?))
}

pub async fn resume_session(
    State(state): State<RuntimeState>,
    Json(request): Json<SessionResumeRequest>,
) -> Result<Json<OkResponse>, AppError> {
    Ok(Json(state.resume_session(request)?))
}

pub async fn notifications(
    State(state): State<RuntimeState>,
) -> Result<Json<Vec<NotificationRecord>>, AppError> {
    Ok(Json(state.notifications()?))
}

pub async fn read_all(State(state): State<RuntimeState>) -> Result<Json<OkResponse>, AppError> {
    Ok(Json(state.read_all()?))
}

pub async fn audit(State(state): State<RuntimeState>) -> Result<Json<Vec<AuditRecord>>, AppError> {
    Ok(Json(state.audit()?))
}
