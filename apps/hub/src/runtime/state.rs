use crate::auth::{AppError, OkResponse};
use acp::{AgentProbe, RegistryEntry, SessionSummary};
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
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct HeartbeatRequest {
    pub node_name: String,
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
    pub agents: Vec<AgentProbe>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SessionReportRequest {
    pub node_name: String,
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
#[serde(rename_all = "camelCase")]
pub struct NotificationRecord {
    pub id: u64,
    pub kind: String,
    pub title: String,
    pub meta: String,
    pub read: bool,
    pub task_id: String,
    pub context: Option<HashMap<String, String>>,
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
pub(crate) struct NodeRecord {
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

const MAX_NOTIFICATIONS: usize = 500;
const MAX_AUDIT: usize = 1000;

#[derive(Default)]
pub(crate) struct RuntimeInner {
    pub(crate) tokens: Vec<AdmissionToken>,
    pub(crate) nodes: HashMap<String, NodeRecord>,
    pub(crate) registry: Vec<RegistryEntry>,
    pub(crate) manual_bins: Vec<String>,
    pub(crate) scan_epoch: u64,
    pub(crate) notifications: Vec<NotificationRecord>,
    pub(crate) audit: Vec<AuditRecord>,
    pub(crate) next_id: u64,
}

#[derive(Clone, Default)]
pub struct RuntimeState {
    inner: Arc<Mutex<RuntimeInner>>,
}

impl RuntimeState {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn lock(&self) -> Result<std::sync::MutexGuard<'_, RuntimeInner>, AppError> {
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
        if inner.audit.len() > MAX_AUDIT {
            inner.audit.remove(0);
        }
    }

    fn notify(inner: &mut RuntimeInner, kind: &str, title: &str, meta: &str) {
        Self::notify_task(inner, kind, title, meta, "", None);
    }

    fn notify_task(
        inner: &mut RuntimeInner,
        kind: &str,
        title: &str,
        meta: &str,
        task_id: &str,
        context: Option<HashMap<String, String>>,
    ) {
        let record = NotificationRecord {
            id: Self::next_id(inner),
            kind: kind.to_string(),
            title: title.to_string(),
            meta: meta.to_string(),
            read: false,
            task_id: task_id.to_string(),
            context,
        };
        inner.notifications.push(record);
        if inner.notifications.len() > MAX_NOTIFICATIONS {
            inner.notifications.remove(0);
        }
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

    pub fn join(&self, request: JoinRequest, fingerprint: &str) -> Result<OkResponse, AppError> {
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
        if let Some(node) = inner.nodes.get_mut(fingerprint) {
            node.name = request.node_name;
            node.last_seen = SystemTime::now();
        } else {
            let node = NodeRecord::new(request.node_name.clone(), fingerprint.to_string());
            inner.nodes.insert(fingerprint.to_string(), node);
            Self::notify(
                &mut inner,
                "系统",
                &format!("节点 {} 已接入", request.node_name),
                &format!("指纹 {fingerprint}"),
            );
            Self::record_audit(&mut inner, &request.node_name, "节点接入", "成功");
        }
        Ok(OkResponse { ok: true })
    }

    fn verified_node<'a>(
        inner: &'a mut RuntimeInner,
        fingerprint: &str,
        node_name: &str,
    ) -> Result<&'a mut NodeRecord, AppError> {
        let node = inner
            .nodes
            .get_mut(fingerprint)
            .ok_or(AppError::BadRequest("unknown node"))?;
        if node.name != node_name {
            return Err(AppError::BadRequest("node name mismatch"));
        }
        node.last_seen = SystemTime::now();
        Ok(node)
    }

    pub fn heartbeat(
        &self,
        request: HeartbeatRequest,
        fingerprint: &str,
    ) -> Result<HeartbeatResponse, AppError> {
        let mut inner = self.lock()?;
        Self::verified_node(&mut inner, fingerprint, &request.node_name)?;
        Ok(HeartbeatResponse {
            ok: true,
            scan_epoch: inner.scan_epoch,
        })
    }

    pub fn report_agents(
        &self,
        request: AgentReportRequest,
        fingerprint: &str,
    ) -> Result<OkResponse, AppError> {
        let mut inner = self.lock()?;
        let previous = inner
            .nodes
            .get(fingerprint)
            .map(|node| node.agents.clone())
            .unwrap_or_default();
        let node = Self::verified_node(&mut inner, fingerprint, &request.node_name)?;
        node.agents = request.agents.clone();
        let mut fresh_failures = Vec::new();
        for agent in request.agents.iter().filter(|agent| agent.status != "能用") {
            let unchanged = previous
                .iter()
                .any(|old| old.id == agent.id && old.status == agent.status);
            if !unchanged {
                fresh_failures.push(agent.clone());
            }
        }
        for agent in fresh_failures {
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

    pub fn report_sessions(
        &self,
        request: SessionReportRequest,
        fingerprint: &str,
    ) -> Result<OkResponse, AppError> {
        let mut inner = self.lock()?;
        let node = Self::verified_node(&mut inner, fingerprint, &request.node_name)?;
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
        rows.sort_by(|left, right| {
            left.id
                .cmp(&right.id)
                .then_with(|| left.fd_node.cmp(&right.fd_node))
                .then_with(|| left.title.cmp(&right.title))
        });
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

    pub fn decide_task(
        &self,
        task_id: &str,
        decision: &str,
        reason: &str,
        context: Option<HashMap<String, String>>,
    ) -> Result<OkResponse, AppError> {
        let valid = matches!(decision, "审批" | "拒绝" | "完成" | "失败");
        if !valid {
            return Err(AppError::BadRequest("invalid task decision"));
        }
        let task_id = task_id.trim();
        if task_id.is_empty() {
            return Err(AppError::BadRequest("task id is required"));
        }
        let mut inner = self.lock()?;
        let title = format!("任务 {task_id} {decision}");
        Self::notify_task(&mut inner, decision, &title, reason, task_id, context);
        let record = AuditRecord {
            id: Self::next_id(&mut inner),
            object: task_id.to_string(),
            action: format!("task/{decision}"),
            source: "页面".to_string(),
            result: "成功".to_string(),
            at: unix_seconds(SystemTime::now()),
        };
        inner.audit.push(record);
        if inner.audit.len() > MAX_AUDIT {
            inner.audit.remove(0);
        }
        Ok(OkResponse { ok: true })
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
    match now.duration_since(last_seen) {
        Ok(age) => age < OFFLINE_AFTER,
        // The clock moved backwards; treat the node as just seen.
        Err(_) => true,
    }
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
            .join(
                JoinRequest {
                    token,
                    node_name: "devbox".to_string(),
                },
                "fp",
            )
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
        };
        assert!(state.join(request.clone(), "fp").is_ok());
        assert!(state.join(request, "fp").is_err());
        assert!(state
            .join(
                JoinRequest {
                    token: "unknown".to_string(),
                    node_name: "devbox".to_string(),
                },
                "fp2"
            )
            .is_err());
    }

    #[test]
    fn rejoin_keeps_agents_and_sessions() {
        let state = joined();
        state
            .report_agents(
                AgentReportRequest {
                    node_name: "devbox".to_string(),
                    agents: vec![probe("能用")],
                },
                "fp",
            )
            .unwrap();
        let token = state.create_token().unwrap();
        state
            .join(
                JoinRequest {
                    token,
                    node_name: "devbox".to_string(),
                },
                "fp",
            )
            .unwrap();
        let nodes = state.nodes().unwrap();
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].agents.len(), 1);
    }

    #[test]
    fn heartbeat_requires_known_node_and_matching_name() {
        let state = joined();
        assert!(state
            .heartbeat(
                HeartbeatRequest {
                    node_name: "devbox".to_string(),
                    last_scan_epoch: 0,
                },
                "missing",
            )
            .is_err());
        assert!(state
            .heartbeat(
                HeartbeatRequest {
                    node_name: "other".to_string(),
                    last_scan_epoch: 0,
                },
                "fp",
            )
            .is_err());
        let response = state
            .heartbeat(
                HeartbeatRequest {
                    node_name: "devbox".to_string(),
                    last_scan_epoch: 0,
                },
                "fp",
            )
            .unwrap();
        assert!(response.ok);
    }

    #[test]
    fn reports_nodes_registry_and_sessions() {
        let state = joined();
        assert!(state
            .report_agents(
                AgentReportRequest {
                    node_name: "devbox".to_string(),
                    agents: Vec::new(),
                },
                "missing",
            )
            .is_err());
        assert!(state
            .report_agents(
                AgentReportRequest {
                    node_name: "other".to_string(),
                    agents: Vec::new(),
                },
                "fp",
            )
            .is_err());
        assert!(state
            .report_agents(
                AgentReportRequest {
                    node_name: "devbox".to_string(),
                    agents: vec![probe("能用"), probe("起不来")],
                },
                "fp",
            )
            .is_ok());
        let failures = state.notifications().unwrap().len();
        // Repeating the same failing status does not spam notifications.
        assert!(state
            .report_agents(
                AgentReportRequest {
                    node_name: "devbox".to_string(),
                    agents: vec![probe("能用"), probe("起不来")],
                },
                "fp",
            )
            .is_ok());
        assert_eq!(state.notifications().unwrap().len(), failures);
        assert!(state
            .report_sessions(
                SessionReportRequest {
                    node_name: "devbox".to_string(),
                    sessions: Vec::new(),
                },
                "missing",
            )
            .is_err());
        assert!(state
            .report_sessions(
                SessionReportRequest {
                    node_name: "other".to_string(),
                    sessions: Vec::new(),
                },
                "fp",
            )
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
            .report_sessions(
                SessionReportRequest {
                    node_name: "devbox".to_string(),
                    sessions: vec![session],
                },
                "fp",
            )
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
        let path = std::env::temp_dir().join(format!("foundry-test-bin-{}", std::process::id()));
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
            .heartbeat(
                HeartbeatRequest {
                    node_name: "devbox".to_string(),
                    last_scan_epoch: 0,
                },
                "fp",
            )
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
    fn notification_and_audit_history_is_capped() {
        let state = RuntimeState::new();
        for _ in 0..(MAX_NOTIFICATIONS + 1) {
            state
                .create_session(SessionCreateRequest {
                    title: "会话".to_string(),
                    node_name: "devbox".to_string(),
                    agent: "opencode".to_string(),
                })
                .unwrap();
        }
        assert_eq!(state.notifications().unwrap().len(), MAX_NOTIFICATIONS);
        for _ in 0..MAX_AUDIT {
            state.decide_task("#42", "审批", "", None).unwrap();
        }
        assert_eq!(state.audit().unwrap().len(), MAX_AUDIT);
        assert!(state.decide_task("#42", "未知", "", None).is_err());
        assert!(state.decide_task("  ", "审批", "", None).is_err());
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
