use crate::auth::{random_token, unix_seconds, AppError, OkResponse};
use acp::{AgentProbe, RegistryEntry, SessionSummary};
pub use protocol::{
    AgentReportRequest, CommandResult, CommandResultRequest, HeartbeatRequest, HeartbeatResponse,
    JoinRequest, NodeCommand, SessionReportRequest, COMMAND_CONFIG_SYNC, COMMAND_RESUME_SESSION,
    COMMAND_START_SESSION,
};
use serde::{Deserialize, Serialize};
use sqlx::{SqliteConnection, SqlitePool};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

const OFFLINE_AFTER: Duration = Duration::from_secs(30);
const MAX_NOTIFICATIONS: i64 = 500;
const MAX_AUDIT: i64 = 1000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdmissionToken {
    pub id: u64,
    pub token: String,
    pub revoked: bool,
    pub used: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct TokenRevokeRequest {
    pub id: u64,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct TokenView {
    pub id: u64,
    pub token: String,
    pub revoked: bool,
    pub used: bool,
}

impl AdmissionToken {
    /// Client-safe view: the admission secret itself is never listed.
    pub fn masked(&self) -> TokenView {
        TokenView {
            id: self.id,
            token: mask_token(&self.token),
            revoked: self.revoked,
            used: self.used,
        }
    }

    /// Full view, returned only once when the token is created.
    pub fn revealed(self) -> TokenView {
        TokenView {
            id: self.id,
            token: self.token,
            revoked: self.revoked,
            used: self.used,
        }
    }
}

fn mask_token(token: &str) -> String {
    let visible: String = token.chars().take(10).collect();
    format!("{visible}…")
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

#[derive(sqlx::FromRow)]
struct TokenRow {
    id: i64,
    token: String,
    revoked: bool,
    used: bool,
}

impl From<TokenRow> for AdmissionToken {
    fn from(row: TokenRow) -> Self {
        Self {
            id: row.id as u64,
            token: row.token,
            revoked: row.revoked,
            used: row.used,
        }
    }
}

#[derive(sqlx::FromRow)]
struct NodeRow {
    name: String,
    fingerprint: String,
    last_seen: i64,
    agents: String,
}

#[derive(sqlx::FromRow)]
struct NotificationRow {
    id: i64,
    kind: String,
    title: String,
    meta: String,
    read: bool,
    task_id: String,
    context: Option<String>,
}

#[derive(sqlx::FromRow)]
struct AuditRow {
    id: i64,
    object: String,
    action: String,
    source: String,
    result: String,
    at: i64,
}

fn internal<E: std::fmt::Display>(error: E) -> AppError {
    AppError::Internal(error.to_string())
}

pub(crate) fn now_seconds() -> i64 {
    unix_seconds()
}

/// Queue a command for a node. The node receives it on its next heartbeat,
/// executes it, and reports the result to `/api/nodes/commands`.
pub async fn enqueue_command(
    connection: &mut SqliteConnection,
    node_name: &str,
    kind: &str,
    payload: &str,
) -> Result<(), AppError> {
    let now = now_seconds();
    sqlx::query(
        "INSERT INTO node_commands (node_name, kind, payload, status, result, created_at, updated_at) VALUES (?1, ?2, ?3, '待下发', '', ?4, ?4)",
    )
    .bind(node_name)
    .bind(kind)
    .bind(payload)
    .bind(now)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

/// Hub runtime state persisted in SQLite: admission tokens, nodes, the agent
/// registry, notifications and audit survive a Hub restart.
#[derive(Clone)]
pub struct RuntimeState {
    pool: SqlitePool,
}

impl RuntimeState {
    pub fn from_pool(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Registry reads sign the request path instead of a body, so the handler
    /// only has a fingerprint: it must belong to a node that already joined.
    pub async fn require_joined_node(&self, fingerprint: &str) -> Result<(), AppError> {
        let known: Option<i64> = sqlx::query_scalar("SELECT 1 FROM nodes WHERE fingerprint = ?1")
            .bind(fingerprint)
            .fetch_optional(&self.pool)
            .await?;
        match known {
            Some(_) => Ok(()),
            None => Err(AppError::Unauthorized("unknown node")),
        }
    }

    async fn notify(
        connection: &mut SqliteConnection,
        kind: &str,
        title: &str,
        meta: &str,
        task_id: &str,
        context: Option<&HashMap<String, String>>,
    ) -> Result<(), AppError> {
        let context = match context {
            Some(value) => Some(serde_json::to_string(value).map_err(internal)?),
            None => None,
        };
        sqlx::query(
            "INSERT INTO notifications (kind, title, meta, read, task_id, context) VALUES (?1, ?2, ?3, 0, ?4, ?5)",
        )
        .bind(kind)
        .bind(title)
        .bind(meta)
        .bind(task_id)
        .bind(context)
        .execute(&mut *connection)
        .await?;
        sqlx::query(
            "DELETE FROM notifications WHERE id <= (SELECT id FROM notifications ORDER BY id DESC LIMIT 1 OFFSET ?1)",
        )
        .bind(MAX_NOTIFICATIONS)
        .execute(&mut *connection)
        .await?;
        Ok(())
    }

    async fn record_audit(
        connection: &mut SqliteConnection,
        object: &str,
        action: &str,
        source: &str,
        result: &str,
    ) -> Result<(), AppError> {
        sqlx::query(
            "INSERT INTO audit (object, action, source, result, at) VALUES (?1, ?2, ?3, ?4, ?5)",
        )
        .bind(object)
        .bind(action)
        .bind(source)
        .bind(result)
        .bind(now_seconds())
        .execute(&mut *connection)
        .await?;
        sqlx::query(
            "DELETE FROM audit WHERE id <= (SELECT id FROM audit ORDER BY id DESC LIMIT 1 OFFSET ?1)",
        )
        .bind(MAX_AUDIT)
        .execute(&mut *connection)
        .await?;
        Ok(())
    }

    async fn verify_node(
        connection: &mut SqliteConnection,
        fingerprint: &str,
        node_name: &str,
    ) -> Result<(), AppError> {
        let name: Option<String> =
            sqlx::query_scalar("SELECT name FROM nodes WHERE fingerprint = ?1")
                .bind(fingerprint)
                .fetch_optional(&mut *connection)
                .await?;
        match name {
            None => Err(AppError::BadRequest("unknown node")),
            Some(name) if name != node_name => Err(AppError::BadRequest("node name mismatch")),
            Some(_) => {
                sqlx::query("UPDATE nodes SET last_seen = ?1 WHERE fingerprint = ?2")
                    .bind(now_seconds())
                    .bind(fingerprint)
                    .execute(&mut *connection)
                    .await?;
                Ok(())
            }
        }
    }

    pub async fn create_token(&self) -> Result<AdmissionToken, AppError> {
        let token = random_token();
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO admission_tokens (token, revoked, used) VALUES (?1, 0, 0) RETURNING id",
        )
        .bind(&token)
        .fetch_one(&self.pool)
        .await?;
        Ok(AdmissionToken {
            id: id as u64,
            token,
            revoked: false,
            used: false,
        })
    }

    pub async fn tokens(&self) -> Result<Vec<TokenView>, AppError> {
        let rows = sqlx::query_as::<_, TokenRow>(
            "SELECT id, token, revoked, used FROM admission_tokens ORDER BY id",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| AdmissionToken::from(row).masked())
            .collect())
    }

    pub async fn revoke_token(&self, id: u64) -> Result<OkResponse, AppError> {
        let result =
            sqlx::query("UPDATE admission_tokens SET revoked = 1 WHERE id = ?1 AND revoked = 0")
                .bind(id as i64)
                .execute(&self.pool)
                .await?;
        if result.rows_affected() == 0 {
            return Err(AppError::BadRequest("token not found"));
        }
        Ok(OkResponse { ok: true })
    }

    pub async fn join(
        &self,
        request: JoinRequest,
        fingerprint: &str,
    ) -> Result<OkResponse, AppError> {
        let mut tx = self.pool.begin().await?;
        let existing: Option<String> =
            sqlx::query_scalar("SELECT name FROM nodes WHERE fingerprint = ?1")
                .bind(fingerprint)
                .fetch_optional(&mut *tx)
                .await?;
        if existing.is_some() {
            // The signature already proves this node owns the registered key,
            // so a restart must not spend another one-time admission token.
            sqlx::query("UPDATE nodes SET name = ?1, last_seen = ?2 WHERE fingerprint = ?3")
                .bind(&request.node_name)
                .bind(now_seconds())
                .bind(fingerprint)
                .execute(&mut *tx)
                .await?;
        } else {
            let token = sqlx::query_as::<_, (i64, bool, bool)>(
                "SELECT id, revoked, used FROM admission_tokens WHERE token = ?1",
            )
            .bind(&request.token)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(AppError::BadRequest("invalid token"))?;
            if token.1 || token.2 {
                return Err(AppError::BadRequest("token unavailable"));
            }
            sqlx::query("UPDATE admission_tokens SET used = 1 WHERE id = ?1")
                .bind(token.0)
                .execute(&mut *tx)
                .await?;
            sqlx::query("INSERT INTO nodes (fingerprint, name, last_seen) VALUES (?1, ?2, ?3)")
                .bind(fingerprint)
                .bind(&request.node_name)
                .bind(now_seconds())
                .execute(&mut *tx)
                .await?;
            Self::notify(
                &mut tx,
                "系统",
                &format!("节点 {} 已接入", request.node_name),
                &format!("指纹 {fingerprint}"),
                "",
                None,
            )
            .await?;
            Self::record_audit(&mut tx, &request.node_name, "节点接入", "node", "成功").await?;
        }
        tx.commit().await?;
        Ok(OkResponse { ok: true })
    }

    pub async fn heartbeat(
        &self,
        request: HeartbeatRequest,
        fingerprint: &str,
    ) -> Result<HeartbeatResponse, AppError> {
        let mut tx = self.pool.begin().await?;
        Self::verify_node(&mut tx, fingerprint, &request.node_name).await?;
        let scan_epoch: i64 =
            sqlx::query_scalar("SELECT value FROM runtime_meta WHERE key = 'scan_epoch'")
                .fetch_one(&mut *tx)
                .await?;
        let rows = sqlx::query_as::<_, (i64, String, String)>(
            "SELECT id, kind, payload FROM node_commands WHERE node_name = ?1 AND status = '待下发' ORDER BY id LIMIT 20",
        )
        .bind(&request.node_name)
        .fetch_all(&mut *tx)
        .await?;
        let commands: Vec<NodeCommand> = rows
            .into_iter()
            .map(|(id, kind, payload)| NodeCommand { id, kind, payload })
            .collect();
        if let Some(last) = commands.last() {
            sqlx::query(
                "UPDATE node_commands SET status = '已下发', updated_at = ?1 WHERE node_name = ?2 AND status = '待下发' AND id <= ?3",
            )
            .bind(now_seconds())
            .bind(&request.node_name)
            .bind(last.id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(HeartbeatResponse {
            ok: true,
            scan_epoch: scan_epoch as u64,
            commands,
        })
    }

    pub async fn report_commands(
        &self,
        request: CommandResultRequest,
        fingerprint: &str,
    ) -> Result<OkResponse, AppError> {
        let mut tx = self.pool.begin().await?;
        Self::verify_node(&mut tx, fingerprint, &request.node_name).await?;
        for result in &request.results {
            let row: Option<(String, String)> = sqlx::query_as(
                "SELECT kind, payload FROM node_commands WHERE id = ?1 AND node_name = ?2",
            )
            .bind(result.id)
            .bind(&request.node_name)
            .fetch_optional(&mut *tx)
            .await?;
            let Some((kind, payload)) = row else {
                continue;
            };
            let status = if result.ok { "完成" } else { "失败" };
            sqlx::query(
                "UPDATE node_commands SET status = ?1, result = ?2, updated_at = ?3 WHERE id = ?4",
            )
            .bind(status)
            .bind(&result.detail)
            .bind(now_seconds())
            .bind(result.id)
            .execute(&mut *tx)
            .await?;
            Self::apply_command_result(&mut tx, &kind, &payload, result).await?;
            Self::record_audit(
                &mut tx,
                &request.node_name,
                &kind,
                "节点",
                if result.ok { "成功" } else { "失败" },
            )
            .await?;
        }
        tx.commit().await?;
        Ok(OkResponse { ok: true })
    }

    /// A command result is the only place where the Hub learns whether an
    /// action it queued actually happened, so the visible state is updated here
    /// and never optimistically when the command is queued.
    async fn apply_command_result(
        connection: &mut SqliteConnection,
        kind: &str,
        payload: &str,
        result: &CommandResult,
    ) -> Result<(), AppError> {
        let payload_text = payload;
        let payload: serde_json::Value = serde_json::from_str(payload).map_err(internal)?;
        let text = |field: &str| {
            payload
                .get(field)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        if kind == COMMAND_CONFIG_SYNC {
            let environment = text("environment");
            if result.ok {
                // Several nodes receive the same configuration; only the last
                // report may flip the environment to synced, and a failure
                // reported by any node wins over success from another one.
                sqlx::query(
                    "UPDATE environments SET sync_status = '已同步', synced_at = ?1 WHERE name = ?2 AND NOT EXISTS (SELECT 1 FROM node_commands WHERE kind = ?5 AND payload = ?3 AND id != ?4 AND status IN ('待下发', '已下发', '失败'))",
                )
                .bind(now_seconds())
                .bind(&environment)
                .bind(payload_text)
                .bind(result.id)
                .bind(COMMAND_CONFIG_SYNC)
                .execute(&mut *connection)
                .await?;
            } else {
                sqlx::query("UPDATE environments SET sync_status = '同步失败' WHERE name = ?1")
                    .bind(&environment)
                    .execute(&mut *connection)
                    .await?;
                Self::notify(
                    connection,
                    "失败",
                    &format!("环境 {environment} 配置同步失败"),
                    &result.detail,
                    "",
                    None,
                )
                .await?;
            }
        } else if kind == COMMAND_START_SESSION || kind == COMMAND_RESUME_SESSION {
            let started = kind == COMMAND_START_SESSION;
            let verb = match (started, result.ok) {
                (true, true) => "已启动",
                (true, false) => "启动失败",
                (false, true) => "已恢复",
                (false, false) => "恢复失败",
            };
            Self::notify(
                connection,
                if result.ok { "完成" } else { "失败" },
                &format!(
                    "会话 {} {verb}",
                    text(if started { "title" } else { "session_id" })
                ),
                &result.detail,
                "",
                None,
            )
            .await?;
        }
        Ok(())
    }

    pub async fn report_agents(
        &self,
        request: AgentReportRequest,
        fingerprint: &str,
    ) -> Result<OkResponse, AppError> {
        let mut tx = self.pool.begin().await?;
        let previous: Option<String> =
            sqlx::query_scalar("SELECT agents FROM nodes WHERE fingerprint = ?1")
                .bind(fingerprint)
                .fetch_optional(&mut *tx)
                .await?;
        let previous: Vec<AgentProbe> = match previous {
            Some(body) => serde_json::from_str(&body).map_err(internal)?,
            None => Vec::new(),
        };
        Self::verify_node(&mut tx, fingerprint, &request.node_name).await?;
        let body = serde_json::to_string(&request.agents).map_err(internal)?;
        sqlx::query("UPDATE nodes SET agents = ?1 WHERE fingerprint = ?2")
            .bind(body)
            .bind(fingerprint)
            .execute(&mut *tx)
            .await?;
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
                &mut tx,
                "失败",
                &format!("Agent {} {}", agent.name, agent.status),
                &format!("{} · {}", request.node_name, agent.fd_node),
                "",
                None,
            )
            .await?;
            Self::record_audit(
                &mut tx,
                &agent.name,
                "ACP initialize",
                "node",
                &agent.status,
            )
            .await?;
        }
        tx.commit().await?;
        Ok(OkResponse { ok: true })
    }

    pub async fn report_sessions(
        &self,
        request: SessionReportRequest,
        fingerprint: &str,
    ) -> Result<OkResponse, AppError> {
        let mut tx = self.pool.begin().await?;
        Self::verify_node(&mut tx, fingerprint, &request.node_name).await?;
        let body = serde_json::to_string(&request.sessions).map_err(internal)?;
        sqlx::query("UPDATE nodes SET sessions = ?1 WHERE fingerprint = ?2")
            .bind(body)
            .bind(fingerprint)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(OkResponse { ok: true })
    }

    pub async fn nodes(&self) -> Result<Vec<NodeProjection>, AppError> {
        let rows =
            sqlx::query_as::<_, NodeRow>("SELECT name, fingerprint, last_seen, agents FROM nodes")
                .fetch_all(&self.pool)
                .await?;
        let now = unix_seconds() as u64;
        let mut projections = Vec::new();
        for row in rows {
            let agents: Vec<AgentProbe> = serde_json::from_str(&row.agents).map_err(internal)?;
            projections.push(NodeProjection {
                name: row.name,
                fingerprint: row.fingerprint,
                status: if online(row.last_seen as u64, now) {
                    "在线".to_string()
                } else {
                    "离线".to_string()
                },
                last_seen: row.last_seen as u64,
                agents,
            });
        }
        projections.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(projections)
    }

    pub async fn registry(&self) -> Result<Vec<RegistryEntry>, AppError> {
        let bodies: Vec<String> =
            sqlx::query_scalar("SELECT body FROM registry_entries ORDER BY position")
                .fetch_all(&self.pool)
                .await?;
        let mut entries = Vec::new();
        for body in bodies {
            entries.push(serde_json::from_str(&body).map_err(internal)?);
        }
        Ok(entries)
    }

    pub async fn set_registry(&self, entries: Vec<RegistryEntry>) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM registry_entries")
            .execute(&mut *tx)
            .await?;
        for (position, entry) in entries.iter().enumerate() {
            let body = serde_json::to_string(entry).map_err(internal)?;
            sqlx::query("INSERT INTO registry_entries (position, body) VALUES (?1, ?2)")
                .bind(position as i64)
                .bind(body)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn add_manual_bin(&self, bin: String) -> Result<OkResponse, AppError> {
        if !Path::new(&bin).is_file() {
            return Err(AppError::BadRequest("bin not found"));
        }
        sqlx::query("INSERT OR IGNORE INTO manual_bins (bin) VALUES (?1)")
            .bind(bin)
            .execute(&self.pool)
            .await?;
        Ok(OkResponse { ok: true })
    }

    pub async fn manual_bins(&self) -> Result<Vec<String>, AppError> {
        let bins = sqlx::query_scalar("SELECT bin FROM manual_bins ORDER BY bin")
            .fetch_all(&self.pool)
            .await?;
        Ok(bins)
    }

    pub async fn request_scan(&self) -> Result<u64, AppError> {
        let value: i64 = sqlx::query_scalar(
            "UPDATE runtime_meta SET value = value + 1 WHERE key = 'scan_epoch' RETURNING value",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(value as u64)
    }

    pub async fn sessions(&self) -> Result<Vec<SessionSummary>, AppError> {
        let bodies: Vec<String> = sqlx::query_scalar("SELECT sessions FROM nodes")
            .fetch_all(&self.pool)
            .await?;
        let mut rows = Vec::new();
        for body in bodies {
            let mut sessions: Vec<SessionSummary> =
                serde_json::from_str(&body).map_err(internal)?;
            rows.append(&mut sessions);
        }
        rows.sort_by_key(|row| (row.id.clone(), row.fd_node.clone(), row.title.clone()));
        Ok(rows)
    }

    pub async fn create_session(
        &self,
        request: SessionCreateRequest,
    ) -> Result<OkResponse, AppError> {
        let mut tx = self.pool.begin().await?;
        let sequence: i64 = sqlx::query_scalar(
            "UPDATE runtime_meta SET value = value + 1 WHERE key = 'session_seq' RETURNING value",
        )
        .fetch_one(&mut *tx)
        .await?;
        let session_id = format!("s{sequence}");
        let payload = serde_json::json!({
            "session_id": session_id,
            "title": request.title,
            "agent": request.agent,
        });
        enqueue_command(
            &mut tx,
            &request.node_name,
            COMMAND_START_SESSION,
            &payload.to_string(),
        )
        .await?;
        Self::record_audit(&mut tx, &session_id, "会话创建", "页面", "成功").await?;
        tx.commit().await?;
        Ok(OkResponse { ok: true })
    }

    pub async fn resume_session(
        &self,
        request: SessionResumeRequest,
    ) -> Result<OkResponse, AppError> {
        let mut tx = self.pool.begin().await?;
        let payload = serde_json::json!({
            "session_id": request.session_id,
            "agent": request.fd_agent,
        });
        enqueue_command(
            &mut tx,
            &request.fd_node,
            COMMAND_RESUME_SESSION,
            &payload.to_string(),
        )
        .await?;
        Self::record_audit(
            &mut tx,
            &request.session_id,
            "session/resume",
            "页面",
            "成功",
        )
        .await?;
        tx.commit().await?;
        Ok(OkResponse { ok: true })
    }

    pub async fn notifications(&self) -> Result<Vec<NotificationRecord>, AppError> {
        let rows = sqlx::query_as::<_, NotificationRow>(
            "SELECT id, kind, title, meta, read, task_id, context FROM notifications ORDER BY id DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut records = Vec::new();
        for row in rows {
            let context: Option<HashMap<String, String>> = row
                .context
                .map(|body| serde_json::from_str(&body).map_err(internal))
                .transpose()?;
            records.push(NotificationRecord {
                id: row.id as u64,
                kind: row.kind,
                title: row.title,
                meta: row.meta,
                read: row.read,
                task_id: row.task_id,
                context,
            });
        }
        Ok(records)
    }

    pub async fn decide_task(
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
        let mut tx = self.pool.begin().await?;
        let title = format!("任务 {task_id} {decision}");
        Self::notify(&mut tx, decision, &title, reason, task_id, context.as_ref()).await?;
        Self::record_audit(
            &mut tx,
            task_id,
            &format!("task/{decision}"),
            "页面",
            "成功",
        )
        .await?;
        tx.commit().await?;
        Ok(OkResponse { ok: true })
    }

    pub async fn read_all(&self) -> Result<OkResponse, AppError> {
        sqlx::query("UPDATE notifications SET read = 1 WHERE read = 0")
            .execute(&self.pool)
            .await?;
        Ok(OkResponse { ok: true })
    }

    pub async fn audit(&self) -> Result<Vec<AuditRecord>, AppError> {
        let rows = sqlx::query_as::<_, AuditRow>(
            "SELECT id, object, action, source, result, at FROM audit ORDER BY id DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| AuditRecord {
                id: row.id as u64,
                object: row.object,
                action: row.action,
                source: row.source,
                result: row.result,
                at: row.at as u64,
            })
            .collect())
    }
}

fn online(last_seen: u64, now: u64) -> bool {
    // Saturating subtraction keeps a future timestamp (clock skew) online.
    now.saturating_sub(last_seen) < OFFLINE_AFTER.as_secs()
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

    async fn state() -> RuntimeState {
        RuntimeState::from_pool(crate::db::open_in_memory().await.unwrap())
    }

    async fn joined() -> RuntimeState {
        let state = state().await;
        let token = state.create_token().await.unwrap();
        state
            .join(
                JoinRequest {
                    token: token.token,
                    node_name: "devbox".to_string(),
                },
                "fp",
            )
            .await
            .unwrap();
        state
    }

    #[tokio::test]
    async fn token_lifecycle_is_one_time() {
        let state = state().await;
        let token = state.create_token().await.unwrap();
        assert_eq!(token.id, 1);
        let listed = state.tokens().await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, 1);
        assert_ne!(listed[0].token, token.token);
        assert!(listed[0].token.ends_with('…'));
        assert!(token
            .token
            .starts_with(listed[0].token.trim_end_matches('…')));
        assert!(state.revoke_token(999).await.is_err());
        assert!(state.revoke_token(token.id).await.is_ok());
        assert!(state.revoke_token(token.id).await.is_err());
        let fresh = state.create_token().await.unwrap();
        assert_eq!(fresh.id, 2);
        let request = JoinRequest {
            token: fresh.token,
            node_name: "devbox".to_string(),
        };
        assert!(state.join(request.clone(), "fp").await.is_ok());
        // Rejoining an already-registered node is key-authenticated and always
        // succeeds, but the spent token still cannot admit a new node.
        assert!(state.join(request.clone(), "fp").await.is_ok());
        assert!(state.join(request, "fp2").await.is_err());
        assert!(state
            .join(
                JoinRequest {
                    token: "unknown".to_string(),
                    node_name: "devbox".to_string(),
                },
                "fp2"
            )
            .await
            .is_err());
        let revoked = state.create_token().await.unwrap();
        state.revoke_token(revoked.id).await.unwrap();
        assert!(state
            .join(
                JoinRequest {
                    token: revoked.token,
                    node_name: "devbox".to_string(),
                },
                "fp3"
            )
            .await
            .is_err());
    }

    #[tokio::test]
    async fn rejoin_keeps_agents_and_sessions() {
        let state = joined().await;
        state
            .report_agents(
                AgentReportRequest {
                    node_name: "devbox".to_string(),
                    agents: vec![probe("能用")],
                },
                "fp",
            )
            .await
            .unwrap();
        let unused = state.create_token().await.unwrap();
        // A restart is authenticated by the registered key, so it must not
        // spend another one-time admission token.
        state
            .join(
                JoinRequest {
                    token: "already-consumed".to_string(),
                    node_name: "devbox".to_string(),
                },
                "fp",
            )
            .await
            .unwrap();
        let nodes = state.nodes().await.unwrap();
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].agents.len(), 1);
        let tokens = state.tokens().await.unwrap();
        let fresh = tokens.iter().find(|token| token.id == unused.id).unwrap();
        assert!(!fresh.used);
    }

    #[tokio::test]
    async fn heartbeat_requires_known_node_and_matching_name() {
        let state = joined().await;
        assert!(state
            .heartbeat(
                HeartbeatRequest {
                    node_name: "devbox".to_string(),
                    last_scan_epoch: 0,
                },
                "missing",
            )
            .await
            .is_err());
        assert!(state
            .heartbeat(
                HeartbeatRequest {
                    node_name: "other".to_string(),
                    last_scan_epoch: 0,
                },
                "fp",
            )
            .await
            .is_err());
        let response = state
            .heartbeat(
                HeartbeatRequest {
                    node_name: "devbox".to_string(),
                    last_scan_epoch: 0,
                },
                "fp",
            )
            .await
            .unwrap();
        assert!(response.ok);
    }

    #[tokio::test]
    async fn heartbeat_delivers_commands_and_results_update_visible_state() {
        let state = joined().await;
        sqlx::query("INSERT INTO environments (name) VALUES ('主环境')")
            .execute(&state.pool)
            .await
            .unwrap();
        let mut connection = state.pool.acquire().await.unwrap();
        enqueue_command(
            &mut connection,
            "devbox",
            "配置同步",
            r#"{"environment":"主环境"}"#,
        )
        .await
        .unwrap();
        enqueue_command(&mut connection, "devbox", "未知命令", "{}")
            .await
            .unwrap();
        drop(connection);
        let heartbeat = || HeartbeatRequest {
            node_name: "devbox".to_string(),
            last_scan_epoch: 0,
        };
        let delivered = state.heartbeat(heartbeat(), "fp").await.unwrap();
        assert_eq!(delivered.commands.len(), 2);
        assert!(state
            .heartbeat(heartbeat(), "fp")
            .await
            .unwrap()
            .commands
            .is_empty());
        assert!(state
            .report_commands(
                CommandResultRequest {
                    node_name: "other".to_string(),
                    results: Vec::new(),
                },
                "fp",
            )
            .await
            .is_err());
        state
            .report_commands(
                CommandResultRequest {
                    node_name: "devbox".to_string(),
                    results: vec![
                        CommandResult {
                            id: 999,
                            ok: true,
                            detail: String::new(),
                        },
                        CommandResult {
                            id: delivered.commands[0].id,
                            ok: true,
                            detail: "applied".to_string(),
                        },
                        CommandResult {
                            id: delivered.commands[1].id,
                            ok: false,
                            detail: "unknown".to_string(),
                        },
                    ],
                },
                "fp",
            )
            .await
            .unwrap();
        let sync_status: String =
            sqlx::query_scalar("SELECT sync_status FROM environments WHERE name = '主环境'")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(sync_status, "已同步");
        let statuses: Vec<String> =
            sqlx::query_scalar("SELECT status FROM node_commands ORDER BY id")
                .fetch_all(&state.pool)
                .await
                .unwrap();
        assert_eq!(statuses, vec!["完成".to_string(), "失败".to_string()]);
        let audit = state.audit().await.unwrap();
        assert_eq!(audit.len(), 3);
        assert_eq!(audit[0].action, "未知命令");
        assert_eq!(audit[1].action, "配置同步");

        let mut connection = state.pool.acquire().await.unwrap();
        enqueue_command(
            &mut connection,
            "devbox",
            "配置同步",
            r#"{"environment":"主环境"}"#,
        )
        .await
        .unwrap();
        drop(connection);
        let delivered = state.heartbeat(heartbeat(), "fp").await.unwrap();
        state
            .report_commands(
                CommandResultRequest {
                    node_name: "devbox".to_string(),
                    results: vec![CommandResult {
                        id: delivered.commands[0].id,
                        ok: false,
                        detail: "write failed".to_string(),
                    }],
                },
                "fp",
            )
            .await
            .unwrap();
        let sync_status: String =
            sqlx::query_scalar("SELECT sync_status FROM environments WHERE name = '主环境'")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(sync_status, "同步失败");

        state
            .create_session(SessionCreateRequest {
                title: "新会话".to_string(),
                node_name: "devbox".to_string(),
                agent: "opencode".to_string(),
            })
            .await
            .unwrap();
        state
            .resume_session(SessionResumeRequest {
                session_id: "s1".to_string(),
                fd_node: "devbox".to_string(),
                fd_agent: "opencode".to_string(),
            })
            .await
            .unwrap();
        let delivered = state.heartbeat(heartbeat(), "fp").await.unwrap();
        assert_eq!(delivered.commands.len(), 2);
        state
            .report_commands(
                CommandResultRequest {
                    node_name: "devbox".to_string(),
                    results: delivered
                        .commands
                        .iter()
                        .map(|command| CommandResult {
                            id: command.id,
                            ok: false,
                            detail: "agent missing".to_string(),
                        })
                        .collect(),
                },
                "fp",
            )
            .await
            .unwrap();
        let titles: Vec<String> = state
            .notifications()
            .await
            .unwrap()
            .into_iter()
            .map(|notice| notice.title)
            .collect();
        assert!(titles.iter().any(|title| title.contains("配置同步失败")));
        assert!(titles.iter().any(|title| title.contains("启动失败")));
        assert!(titles.iter().any(|title| title.contains("恢复失败")));

        state
            .create_session(SessionCreateRequest {
                title: "第二个会话".to_string(),
                node_name: "devbox".to_string(),
                agent: "opencode".to_string(),
            })
            .await
            .unwrap();
        state
            .resume_session(SessionResumeRequest {
                session_id: "s2".to_string(),
                fd_node: "devbox".to_string(),
                fd_agent: "opencode".to_string(),
            })
            .await
            .unwrap();
        let pending: Vec<String> = state
            .notifications()
            .await
            .unwrap()
            .into_iter()
            .map(|notice| notice.title)
            .collect();
        assert!(!pending
            .iter()
            .any(|title| title.contains("已启动") || title.contains("已恢复")));
        let delivered = state.heartbeat(heartbeat(), "fp").await.unwrap();
        assert_eq!(delivered.commands.len(), 2);
        state
            .report_commands(
                CommandResultRequest {
                    node_name: "devbox".to_string(),
                    results: delivered
                        .commands
                        .iter()
                        .map(|command| CommandResult {
                            id: command.id,
                            ok: true,
                            detail: "done".to_string(),
                        })
                        .collect(),
                },
                "fp",
            )
            .await
            .unwrap();
        let titles: Vec<String> = state
            .notifications()
            .await
            .unwrap()
            .into_iter()
            .map(|notice| notice.title)
            .collect();
        assert!(titles
            .iter()
            .any(|title| title.contains("第二个会话 已启动")));
        assert!(titles.iter().any(|title| title.contains("会话 s2 已恢复")));
    }

    #[tokio::test]
    async fn multi_node_sync_status_never_hides_a_failure() {
        let state = joined().await;
        let token = state.create_token().await.unwrap();
        state
            .join(
                JoinRequest {
                    token: token.token,
                    node_name: "box2".to_string(),
                },
                "fp2",
            )
            .await
            .unwrap();
        for environment in ["先成功后失败", "先失败后成功"] {
            sqlx::query("INSERT INTO environments (name, sync_status) VALUES (?1, '已下发')")
                .bind(environment)
                .execute(&state.pool)
                .await
                .unwrap();
        }
        let payload =
            |environment: &str| format!(r#"{{"environment":"{environment}","config_version":1}}"#);
        let mut connection = state.pool.acquire().await.unwrap();
        enqueue_command(
            &mut connection,
            "devbox",
            "配置同步",
            &payload("先成功后失败"),
        )
        .await
        .unwrap();
        enqueue_command(
            &mut connection,
            "box2",
            "配置同步",
            &payload("先成功后失败"),
        )
        .await
        .unwrap();
        enqueue_command(
            &mut connection,
            "devbox",
            "配置同步",
            &payload("先失败后成功"),
        )
        .await
        .unwrap();
        enqueue_command(
            &mut connection,
            "box2",
            "配置同步",
            &payload("先失败后成功"),
        )
        .await
        .unwrap();
        drop(connection);
        for (node, fingerprint) in [("devbox", "fp"), ("box2", "fp2")] {
            state
                .heartbeat(
                    HeartbeatRequest {
                        node_name: node.to_string(),
                        last_scan_epoch: 0,
                    },
                    fingerprint,
                )
                .await
                .unwrap();
        }
        let report = |node: &str, fingerprint: &str, id: i64, ok: bool| {
            let state = state.clone();
            let request = CommandResultRequest {
                node_name: node.to_string(),
                results: vec![CommandResult {
                    id,
                    ok,
                    detail: String::new(),
                }],
            };
            let fingerprint = fingerprint.to_string();
            async move { state.report_commands(request, &fingerprint).await }
        };
        let status = |environment: &str| {
            let pool = state.pool.clone();
            let environment = environment.to_string();
            async move {
                sqlx::query_scalar::<_, String>(
                    "SELECT sync_status FROM environments WHERE name = ?1",
                )
                .bind(environment)
                .fetch_one(&pool)
                .await
                .unwrap()
            }
        };
        report("devbox", "fp", 1, true).await.unwrap();
        assert_eq!(status("先成功后失败").await, "已下发");
        report("box2", "fp2", 2, false).await.unwrap();
        assert_eq!(status("先成功后失败").await, "同步失败");
        report("devbox", "fp", 3, false).await.unwrap();
        assert_eq!(status("先失败后成功").await, "同步失败");
        report("box2", "fp2", 4, true).await.unwrap();
        assert_eq!(status("先失败后成功").await, "同步失败");
    }

    #[tokio::test]
    async fn resync_supersedes_a_delivered_command_so_the_latest_report_syncs() {
        let state = joined().await;
        sqlx::query("INSERT INTO environments (name) VALUES ('环境')")
            .execute(&state.pool)
            .await
            .unwrap();
        let environments = crate::environments::EnvironmentState::from_pool(state.pool.clone());
        let heartbeat = || HeartbeatRequest {
            node_name: "devbox".to_string(),
            last_scan_epoch: 0,
        };
        environments.sync("环境").await.unwrap();
        state.heartbeat(heartbeat(), "fp").await.unwrap();
        // The node took command 1 but never reported it; a new sync round must
        // not let that in-flight command keep the environment out of 已同步.
        environments.sync("环境").await.unwrap();
        state.heartbeat(heartbeat(), "fp").await.unwrap();
        state
            .report_commands(
                CommandResultRequest {
                    node_name: "devbox".to_string(),
                    results: vec![CommandResult {
                        id: 2,
                        ok: true,
                        detail: String::new(),
                    }],
                },
                "fp",
            )
            .await
            .unwrap();
        let status: String =
            sqlx::query_scalar("SELECT sync_status FROM environments WHERE name = '环境'")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(status, "已同步");
    }

    #[tokio::test]
    async fn reports_nodes_registry_and_sessions() {
        let state = joined().await;
        assert!(state
            .report_agents(
                AgentReportRequest {
                    node_name: "devbox".to_string(),
                    agents: Vec::new(),
                },
                "missing",
            )
            .await
            .is_err());
        assert!(state
            .report_agents(
                AgentReportRequest {
                    node_name: "other".to_string(),
                    agents: Vec::new(),
                },
                "fp",
            )
            .await
            .is_err());
        assert!(state
            .report_agents(
                AgentReportRequest {
                    node_name: "devbox".to_string(),
                    agents: vec![probe("能用"), probe("起不来")],
                },
                "fp",
            )
            .await
            .is_ok());
        let failures = state.notifications().await.unwrap().len();
        // Repeating the same failing status does not spam notifications.
        assert!(state
            .report_agents(
                AgentReportRequest {
                    node_name: "devbox".to_string(),
                    agents: vec![probe("能用"), probe("起不来")],
                },
                "fp",
            )
            .await
            .is_ok());
        assert_eq!(state.notifications().await.unwrap().len(), failures);
        assert!(state
            .report_sessions(
                SessionReportRequest {
                    node_name: "devbox".to_string(),
                    sessions: Vec::new(),
                },
                "missing",
            )
            .await
            .is_err());
        assert!(state
            .report_sessions(
                SessionReportRequest {
                    node_name: "other".to_string(),
                    sessions: Vec::new(),
                },
                "fp",
            )
            .await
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
            .await
            .is_ok());
        let nodes = state.nodes().await.unwrap();
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].status, "在线");
        assert_eq!(nodes[0].agents.len(), 2);
        assert_eq!(state.sessions().await.unwrap().len(), 1);
        assert!(state.set_registry(vec![entry()]).await.is_ok());
        assert_eq!(state.registry().await.unwrap().len(), 1);
        assert!(state.set_registry(Vec::new()).await.is_ok());
        assert!(state.registry().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn offline_nodes_are_projected() {
        let state = joined().await;
        sqlx::query("UPDATE nodes SET last_seen = ?1")
            .bind(now_seconds() - OFFLINE_AFTER.as_secs() as i64 - 1)
            .execute(&state.pool)
            .await
            .unwrap();
        assert_eq!(state.nodes().await.unwrap()[0].status, "离线");
    }

    #[tokio::test]
    async fn scan_and_manual_bin_flow() {
        let state = joined().await;
        let path = std::env::temp_dir().join(format!("foundry-test-bin-{}", std::process::id()));
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(b"#!/bin/sh\n").unwrap();
        drop(file);
        let bin = path.to_string_lossy().to_string();
        assert!(state
            .add_manual_bin("missing-bin".to_string())
            .await
            .is_err());
        assert!(state.add_manual_bin(bin.clone()).await.is_ok());
        assert!(state.add_manual_bin(bin.clone()).await.is_ok());
        assert_eq!(state.manual_bins().await.unwrap(), vec![bin]);
        assert_eq!(state.request_scan().await.unwrap(), 1);
        let response = state
            .heartbeat(
                HeartbeatRequest {
                    node_name: "devbox".to_string(),
                    last_scan_epoch: 0,
                },
                "fp",
            )
            .await
            .unwrap();
        assert_eq!(response.scan_epoch, 1);
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn session_events_and_notifications_flow() {
        let state = joined().await;
        assert!(state
            .create_session(SessionCreateRequest {
                title: "新会话".to_string(),
                node_name: "devbox".to_string(),
                agent: "opencode".to_string(),
            })
            .await
            .is_ok());
        assert!(state
            .resume_session(SessionResumeRequest {
                session_id: "s1".to_string(),
                fd_node: "devbox".to_string(),
                fd_agent: "opencode".to_string(),
            })
            .await
            .is_ok());
        let notices = state.notifications().await.unwrap();
        assert_eq!(notices.len(), 1);
        assert!(notices[0].title.contains("节点 devbox 已接入"));
        assert!(notices.iter().any(|notice| !notice.read));
        assert!(state.read_all().await.is_ok());
        assert!(state
            .notifications()
            .await
            .unwrap()
            .iter()
            .all(|notice| notice.read));
        let audit = state.audit().await.unwrap();
        assert_eq!(audit.len(), 3);
        assert_eq!(audit[0].object, "s1");
    }

    #[tokio::test]
    async fn notification_and_audit_history_is_capped() {
        let state = state().await;
        for _ in 0..(MAX_NOTIFICATIONS + 1) {
            state.decide_task("#42", "审批", "", None).await.unwrap();
        }
        assert_eq!(
            state.notifications().await.unwrap().len(),
            MAX_NOTIFICATIONS as usize
        );
        for _ in 0..=MAX_AUDIT {
            state.decide_task("#42", "审批", "", None).await.unwrap();
        }
        assert_eq!(state.audit().await.unwrap().len(), MAX_AUDIT as usize);
        assert!(state.decide_task("#42", "未知", "", None).await.is_err());
        assert!(state.decide_task("  ", "审批", "", None).await.is_err());
    }

    #[tokio::test]
    async fn runtime_state_survives_reopening_the_database() {
        let dir = std::env::temp_dir().join(format!("foundry-runtime-{}", std::process::id()));
        let cleared = std::fs::remove_dir_all(&dir).is_ok();
        assert!(cleared || !dir.exists(), "cannot clear {dir:?}");
        let path = dir.join("foundry.db");
        let pool = crate::db::open(&path).await.unwrap();
        let state = RuntimeState::from_pool(pool.clone());
        let token = state.create_token().await.unwrap();
        state
            .join(
                JoinRequest {
                    token: token.token,
                    node_name: "devbox".to_string(),
                },
                "fp",
            )
            .await
            .unwrap();
        state.set_registry(vec![entry()]).await.unwrap();
        state.request_scan().await.unwrap();
        pool.close().await;

        let pool = crate::db::open(&path).await.unwrap();
        let state = RuntimeState::from_pool(pool.clone());
        assert_eq!(state.tokens().await.unwrap().len(), 1);
        assert_eq!(state.nodes().await.unwrap()[0].name, "devbox");
        assert_eq!(state.registry().await.unwrap().len(), 1);
        assert_eq!(state.request_scan().await.unwrap(), 2);
        assert_eq!(state.notifications().await.unwrap().len(), 1);
        assert_eq!(state.audit().await.unwrap().len(), 1);
        pool.close().await;
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn corrupt_stored_json_is_reported() {
        let state = joined().await;
        sqlx::query("UPDATE nodes SET agents = 'not-json'")
            .execute(&state.pool)
            .await
            .unwrap();
        assert!(state.nodes().await.is_err());
        sqlx::query("UPDATE nodes SET sessions = 'not-json'")
            .execute(&state.pool)
            .await
            .unwrap();
        assert!(state.sessions().await.is_err());
        sqlx::query("INSERT INTO registry_entries (position, body) VALUES (0, 'not-json')")
            .execute(&state.pool)
            .await
            .unwrap();
        assert!(state.registry().await.is_err());
        sqlx::query("INSERT INTO notifications (kind, title, meta, context) VALUES ('系统', 't', 'm', 'not-json')")
            .execute(&state.pool)
            .await
            .unwrap();
        assert!(state.notifications().await.is_err());
    }
}
