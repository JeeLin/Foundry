use crate::api::{AppError, OkResponse};
use crate::auth::{random_token, unix_seconds};
use crate::commands::enqueue_command;
use crate::environments::EnvironmentState;
use crate::history::{notify, record_audit};
use crate::status::{
    COMMAND_DELIVERED, COMMAND_DONE, COMMAND_FAILED, COMMAND_PENDING, NODE_OFFLINE, NODE_ONLINE,
    OUTCOME_FAILED, OUTCOME_OK, SYNC_DONE, SYNC_FAILED, TASK_DONE, TASK_FAILED,
};
use acp::{AgentProbe, RegistryEntry, SessionSummary};
pub use protocol::{
    AgentReportRequest, CommandResult, CommandResultRequest, HeartbeatRequest, HeartbeatResponse,
    JoinRequest, NodeCommand, SessionReportRequest, COMMAND_CONFIG_SYNC, COMMAND_RESUME_SESSION,
    COMMAND_START_SESSION,
};
use protocol::{NOTICE_PROBE, PROBE_READY};
use serde::{Deserialize, Serialize};
use sqlx::{SqliteConnection, SqlitePool};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

const OFFLINE_AFTER: Duration = Duration::from_secs(30);
/// How many pending commands one heartbeat delivers. The same bound marks
/// them delivered, so it must be one named value rather than a literal.
const COMMAND_BATCH: i64 = 20;
/// The name routes commands, so two nodes must not answer to the same one.
const NODE_NAME_TAKEN: &str = "node name is already used by another node";

/// The fingerprint of the node registered under `name`, if any. Callers decide
/// whether that owner is the joining node itself.
async fn node_named(conn: &mut SqliteConnection, name: &str) -> Result<Option<String>, AppError> {
    Ok(
        sqlx::query_scalar("SELECT fingerprint FROM nodes WHERE name = ?1")
            .bind(name)
            .fetch_optional(conn)
            .await?,
    )
}

/// The name the node with this fingerprint registered under, if it has joined.
async fn node_name_for(
    conn: &mut SqliteConnection,
    fingerprint: &str,
) -> Result<Option<String>, AppError> {
    Ok(
        sqlx::query_scalar("SELECT name FROM nodes WHERE fingerprint = ?1")
            .bind(fingerprint)
            .fetch_optional(conn)
            .await?,
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdmissionToken {
    pub id: u64,
    pub token: String,
    pub environment: String,
    pub revoked: bool,
    pub used: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct TokenCreateRequest {
    pub environment: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct TokenRevokeRequest {
    pub id: u64,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct TokenView {
    pub id: u64,
    pub token: String,
    pub environment: String,
    pub revoked: bool,
    pub used: bool,
}

impl AdmissionToken {
    /// Client-safe view: the admission secret itself is never listed.
    pub fn masked(&self) -> TokenView {
        TokenView {
            id: self.id,
            token: mask_token(&self.token),
            environment: self.environment.clone(),
            revoked: self.revoked,
            used: self.used,
        }
    }

    /// Full view, returned only once when the token is created.
    pub fn revealed(self) -> TokenView {
        TokenView {
            id: self.id,
            token: self.token,
            environment: self.environment,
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
    pub environment: String,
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
    environment: String,
    revoked: bool,
    used: bool,
}

impl From<TokenRow> for AdmissionToken {
    fn from(row: TokenRow) -> Self {
        Self {
            id: row.id as u64,
            token: row.token,
            environment: row.environment,
            revoked: row.revoked,
            used: row.used,
        }
    }
}

#[derive(sqlx::FromRow)]
struct NodeRow {
    name: String,
    fingerprint: String,
    environment: String,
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

    /// Registry reads sign the request target (path plus query) instead of a
    /// body, so the handler only has a fingerprint: it must belong to a node
    /// that already joined.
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

    /// Starts a transaction and checks that the signing key belongs to a joined
    /// node with the claimed name. Every node report (heartbeat, command and
    /// session results, agent reports) begins this way, so the two steps
    /// cannot drift apart. The check also marks the node as seen, so a report
    /// keeps it online.
    async fn verified_tx(
        &self,
        fingerprint: &str,
        node_name: &str,
    ) -> Result<sqlx::Transaction<'_, sqlx::Sqlite>, AppError> {
        let mut tx = self.pool.begin().await?;
        Self::verify_node(&mut tx, fingerprint, node_name).await?;
        Ok(tx)
    }

    async fn verify_node(
        connection: &mut SqliteConnection,
        fingerprint: &str,
        node_name: &str,
    ) -> Result<(), AppError> {
        match node_name_for(&mut *connection, fingerprint).await? {
            None => Err(AppError::BadRequest("unknown node")),
            Some(name) if name != node_name => Err(AppError::BadRequest("node name mismatch")),
            Some(_) => {
                sqlx::query("UPDATE nodes SET last_seen = ?1 WHERE fingerprint = ?2")
                    .bind(unix_seconds())
                    .bind(fingerprint)
                    .execute(&mut *connection)
                    .await?;
                Ok(())
            }
        }
    }

    /// A token admits into exactly one environment, so the environment must
    /// exist first: a token for a typo'd name would be unusable and the user
    /// would only find out when a node fails to join.
    ///
    /// Minting a new token revokes the environment's older ones in the same
    /// transaction: only the token shown to the user right now may admit.
    pub async fn create_token(&self, environment: &str) -> Result<AdmissionToken, AppError> {
        if !EnvironmentState::exists(&self.pool, environment).await? {
            return Err(AppError::BadRequest(
                crate::environments::ENVIRONMENT_NOT_FOUND,
            ));
        }
        let token = random_token();
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "UPDATE admission_tokens SET revoked = 1 WHERE environment = ?1 AND revoked = 0",
        )
        .bind(environment)
        .execute(&mut *tx)
        .await?;
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO admission_tokens (token, environment, revoked, used) VALUES (?1, ?2, 0, 0) RETURNING id",
        )
        .bind(&token)
        .bind(environment)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(AdmissionToken {
            id: id as u64,
            token,
            environment: environment.to_string(),
            revoked: false,
            used: false,
        })
    }

    pub async fn tokens(&self) -> Result<Vec<TokenView>, AppError> {
        let rows = sqlx::query_as::<_, TokenRow>(
            "SELECT id, token, environment, revoked, used FROM admission_tokens ORDER BY id",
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
        let existing = node_name_for(&mut tx, fingerprint).await?;
        if existing.is_some() {
            // The signature already proves this node owns the registered key,
            // so a restart must not spend another one-time admission token.
            // The name, however, routes commands: it must stay unique.
            let taken = node_named(&mut tx, &request.node_name).await?;
            if taken.as_deref().is_some_and(|owner| owner != fingerprint) {
                return Err(AppError::BadRequest(NODE_NAME_TAKEN));
            }
            sqlx::query("UPDATE nodes SET name = ?1, last_seen = ?2 WHERE fingerprint = ?3")
                .bind(&request.node_name)
                .bind(unix_seconds())
                .bind(fingerprint)
                .execute(&mut *tx)
                .await?;
        } else {
            // Consume the token in one conditional statement: a check
            // followed by a separate update lets two concurrent joins both
            // pass the check. The token's environment is read in the same
            // statement, so the node cannot be admitted into a different one.
            let consumed: Option<String> = sqlx::query_scalar(
                "UPDATE admission_tokens SET used = 1 WHERE token = ?1 AND used = 0 AND revoked = 0 AND environment IN (SELECT name FROM environments) RETURNING environment",
            )
            .bind(&request.token)
            .fetch_optional(&mut *tx)
            .await?;
            let Some(environment) = consumed else {
                let known: Option<String> =
                    sqlx::query_scalar("SELECT environment FROM admission_tokens WHERE token = ?1")
                        .bind(&request.token)
                        .fetch_optional(&mut *tx)
                        .await?;
                return Err(AppError::BadRequest(match known {
                    Some(environment) if environment.is_empty() => {
                        "token is not bound to an environment"
                    }
                    Some(_) => "token unavailable",
                    None => "invalid token",
                }));
            };
            if node_named(&mut tx, &request.node_name).await?.is_some() {
                return Err(AppError::BadRequest(NODE_NAME_TAKEN));
            }
            sqlx::query(
                "INSERT INTO nodes (fingerprint, name, last_seen, environment) VALUES (?1, ?2, ?3, ?4)",
            )
            .bind(fingerprint)
            .bind(&request.node_name)
            .bind(unix_seconds())
            .bind(&environment)
            .execute(&mut *tx)
            .await?;
            notify(
                &mut tx,
                "系统",
                &format!("节点 {} 已接入", request.node_name),
                &format!("指纹 {fingerprint}"),
                "",
                None,
            )
            .await?;
            record_audit(&mut tx, &request.node_name, "节点接入", "node", OUTCOME_OK).await?;
        }
        tx.commit().await?;
        Ok(OkResponse { ok: true })
    }

    pub async fn heartbeat(
        &self,
        request: HeartbeatRequest,
        fingerprint: &str,
    ) -> Result<HeartbeatResponse, AppError> {
        let mut tx = self.verified_tx(fingerprint, &request.node_name).await?;
        let scan_epoch: i64 =
            sqlx::query_scalar("SELECT value FROM runtime_meta WHERE key = 'scan_epoch'")
                .fetch_one(&mut *tx)
                .await?;
        let rows = sqlx::query_as::<_, (i64, String, String)>(
            &format!("SELECT id, kind, payload FROM node_commands WHERE node_name = ?1 AND status = '{COMMAND_PENDING}' ORDER BY id LIMIT {COMMAND_BATCH}"),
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
                &format!("UPDATE node_commands SET status = '{COMMAND_DELIVERED}', updated_at = ?1 WHERE node_name = ?2 AND status = '{COMMAND_PENDING}' AND id <= ?3"),
            )
            .bind(unix_seconds())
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
        let mut tx = self.verified_tx(fingerprint, &request.node_name).await?;
        for result in &request.results {
            let row: Option<(String, String, String)> = sqlx::query_as(
                "SELECT kind, payload, status FROM node_commands WHERE id = ?1 AND node_name = ?2",
            )
            .bind(result.id)
            .bind(&request.node_name)
            .fetch_optional(&mut *tx)
            .await?;
            let Some((kind, payload, status)) = row else {
                continue;
            };
            // A superseded command can still be reported late by the node;
            // its result must not overwrite the state of the newer round.
            if status != COMMAND_PENDING && status != COMMAND_DELIVERED {
                continue;
            }
            let status = if result.ok {
                COMMAND_DONE
            } else {
                COMMAND_FAILED
            };
            sqlx::query(
                "UPDATE node_commands SET status = ?1, result = ?2, updated_at = ?3 WHERE id = ?4",
            )
            .bind(status)
            .bind(&result.detail)
            .bind(unix_seconds())
            .bind(result.id)
            .execute(&mut *tx)
            .await?;
            Self::apply_command_result(&mut tx, &kind, &payload, result).await?;
            record_audit(
                &mut tx,
                &request.node_name,
                &kind,
                "节点",
                if result.ok {
                    OUTCOME_OK
                } else {
                    OUTCOME_FAILED
                },
            )
            .await?;
        }
        tx.commit().await?;
        Ok(OkResponse { ok: true })
    }

    /// A command result is the only place where the Hub learns whether an
    /// action it queued actually happened, so the visible state is updated here
    /// and never optimistically when the command is queued.
    /// A command for an unknown node would sit in the queue forever, so the
    /// request fails up front instead of reporting success.
    async fn require_node(
        connection: &mut SqliteConnection,
        node_name: &str,
    ) -> Result<(), AppError> {
        let known: Option<String> = sqlx::query_scalar("SELECT name FROM nodes WHERE name = ?1")
            .bind(node_name)
            .fetch_optional(&mut *connection)
            .await?;
        match known {
            Some(_) => Ok(()),
            None => Err(AppError::BadRequest("node not found")),
        }
    }

    async fn apply_command_result(
        connection: &mut SqliteConnection,
        kind: &str,
        payload: &str,
        result: &CommandResult,
    ) -> Result<(), AppError> {
        let payload_json: serde_json::Value = serde_json::from_str(payload).map_err(internal)?;
        let text = |field: &str| {
            payload_json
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
                    &format!("UPDATE environments SET sync_status = '{SYNC_DONE}', synced_at = ?1 WHERE name = ?2 AND NOT EXISTS (SELECT 1 FROM node_commands WHERE kind = ?5 AND payload = ?3 AND id != ?4 AND status IN ('{COMMAND_PENDING}', '{COMMAND_DELIVERED}', '{COMMAND_FAILED}'))"),
                )
                .bind(unix_seconds())
                .bind(&environment)
                .bind(payload)
                .bind(result.id)
                .bind(COMMAND_CONFIG_SYNC)
                .execute(&mut *connection)
                .await?;
            } else {
                sqlx::query(&format!(
                    "UPDATE environments SET sync_status = '{SYNC_FAILED}' WHERE name = ?1"
                ))
                .bind(&environment)
                .execute(&mut *connection)
                .await?;
                notify(
                    connection,
                    OUTCOME_FAILED,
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
            notify(
                connection,
                if result.ok { TASK_DONE } else { TASK_FAILED },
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
        let mut tx = self.verified_tx(fingerprint, &request.node_name).await?;
        // `agents` is NOT NULL, and verified_tx just proved the row exists, so
        // reading it always yields the stored list.
        let previous: String =
            sqlx::query_scalar("SELECT agents FROM nodes WHERE fingerprint = ?1")
                .bind(fingerprint)
                .fetch_one(&mut *tx)
                .await?;
        let previous: Vec<AgentProbe> = serde_json::from_str(&previous).map_err(internal)?;
        let body = serde_json::to_string(&request.agents).map_err(internal)?;
        sqlx::query("UPDATE nodes SET agents = ?1 WHERE fingerprint = ?2")
            .bind(body)
            .bind(fingerprint)
            .execute(&mut *tx)
            .await?;
        let mut fresh_failures = Vec::new();
        for agent in request
            .agents
            .iter()
            .filter(|agent| agent.status != PROBE_READY)
        {
            let unchanged = previous
                .iter()
                .any(|old| old.id == agent.id && old.status == agent.status);
            if !unchanged {
                fresh_failures.push(agent.clone());
            }
        }
        for agent in fresh_failures {
            // "没找到" is a legitimate probe verdict, not a failure, so the
            // notice carries the verdict itself instead of borrowing a kind
            // that the failure filter would fold in.
            notify(
                &mut tx,
                NOTICE_PROBE,
                &format!("Agent {} {}", agent.name, agent.status),
                &format!("{} · {}", request.node_name, agent.fd_node),
                "",
                None,
            )
            .await?;
            record_audit(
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
        let mut tx = self.verified_tx(fingerprint, &request.node_name).await?;
        // Older nodes do not stamp a session time; the report itself is the
        // moment the node saw these sessions, so the 更新 column stays useful.
        let now = unix_seconds();
        let sessions: Vec<SessionSummary> = request
            .sessions
            .into_iter()
            .map(|mut session| {
                session.fd_updated_at = session.fd_updated_at.or(Some(now));
                session
            })
            .collect();
        let body = serde_json::to_string(&sessions).map_err(internal)?;
        sqlx::query("UPDATE nodes SET sessions = ?1 WHERE fingerprint = ?2")
            .bind(body)
            .bind(fingerprint)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(OkResponse { ok: true })
    }

    pub async fn nodes(&self) -> Result<Vec<NodeProjection>, AppError> {
        let rows = sqlx::query_as::<_, NodeRow>(
            "SELECT name, fingerprint, environment, last_seen, agents FROM nodes",
        )
        .fetch_all(&self.pool)
        .await?;
        let now = unix_seconds() as u64;
        let mut projections = Vec::new();
        for row in rows {
            let agents: Vec<AgentProbe> = serde_json::from_str(&row.agents).map_err(internal)?;
            projections.push(NodeProjection {
                name: row.name,
                fingerprint: row.fingerprint,
                environment: row.environment,
                status: if online(row.last_seen as u64, now) {
                    NODE_ONLINE.to_string()
                } else {
                    NODE_OFFLINE.to_string()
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
        Self::require_node(&mut tx, &request.node_name).await?;
        // The agent assigns the session id when it creates the session, and
        // the node reports it back; inventing one here would show the user an
        // id that no session ever has.
        let payload = serde_json::json!({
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
        record_audit(&mut tx, &request.title, "会话创建", "页面", OUTCOME_OK).await?;
        tx.commit().await?;
        Ok(OkResponse { ok: true })
    }

    pub async fn resume_session(
        &self,
        request: SessionResumeRequest,
    ) -> Result<OkResponse, AppError> {
        let mut tx = self.pool.begin().await?;
        Self::require_node(&mut tx, &request.fd_node).await?;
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
        record_audit(
            &mut tx,
            &request.session_id,
            "session/resume",
            "页面",
            OUTCOME_OK,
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
    use crate::history::{MAX_AUDIT, MAX_NOTIFICATIONS};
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

    /// A token needs an environment to admit into; tests that only care about
    /// token behavior use a dedicated one so they never collide with an
    /// environment a test creates itself.
    async fn admission(state: &RuntimeState) -> AdmissionToken {
        sqlx::query("INSERT OR IGNORE INTO environments (name) VALUES ('准入环境')")
            .execute(&state.pool)
            .await
            .unwrap();
        state.create_token("准入环境").await.unwrap()
    }

    async fn joined() -> RuntimeState {
        let state = state().await;
        let token = admission(&state).await;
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
        let token = admission(&state).await;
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
        let fresh = admission(&state).await;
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
        let revoked = admission(&state).await;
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
        state
            .report_sessions(
                SessionReportRequest {
                    node_name: "devbox".to_string(),
                    sessions: vec![SessionSummary {
                        id: "s1".to_string(),
                        title: "会话".to_string(),
                        cwd: "/tmp".to_string(),
                        fd_node: None,
                        fd_agent: None,
                        fd_updated_at: None,
                    }],
                },
                "fp",
            )
            .await
            .unwrap();
        let unused = admission(&state).await;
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
        let sessions = state.sessions().await.unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].id, "s1");
        let tokens = state.tokens().await.unwrap();
        let fresh = tokens.iter().find(|token| token.id == unused.id).unwrap();
        assert!(!fresh.used);
        // The name routes commands, so a second node cannot claim it.
        let other = admission(&state).await;
        let hijack = state
            .join(
                JoinRequest {
                    token: other.token,
                    node_name: "devbox".to_string(),
                },
                "other-fp",
            )
            .await;
        assert_eq!(
            hijack.err().map(|error| error.to_string()),
            Some("node name is already used by another node".to_string())
        );
        // A reconnect cannot rename itself onto another node's name either.
        let second = admission(&state).await;
        state
            .join(
                JoinRequest {
                    token: second.token,
                    node_name: "laptop".to_string(),
                },
                "fp2",
            )
            .await
            .unwrap();
        let rename = state
            .join(
                JoinRequest {
                    token: String::new(),
                    node_name: "laptop".to_string(),
                },
                "fp",
            )
            .await;
        assert_eq!(
            rename.err().map(|error| error.to_string()),
            Some("node name is already used by another node".to_string())
        );
        assert_eq!(state.nodes().await.unwrap().len(), 2);

        let session = SessionSummary {
            id: "s1".to_string(),
            title: "会话".to_string(),
            cwd: "/tmp".to_string(),
            fd_node: None,
            fd_agent: None,
            fd_updated_at: None,
        };
        state
            .report_sessions(
                SessionReportRequest {
                    node_name: "devbox".to_string(),
                    sessions: vec![session],
                },
                "fp",
            )
            .await
            .unwrap();
        assert_eq!(state.sessions().await.unwrap().len(), 1);

        // Commands for an unknown node would queue forever, so they fail now.
        let create = state
            .create_session(SessionCreateRequest {
                title: "无处可去".to_string(),
                node_name: "nope".to_string(),
                agent: "opencode".to_string(),
            })
            .await;
        assert_eq!(
            create.err().map(|error| error.to_string()),
            Some("node not found".to_string())
        );
        let resume = state
            .resume_session(SessionResumeRequest {
                session_id: "s1".to_string(),
                fd_node: "nope".to_string(),
                fd_agent: "opencode".to_string(),
            })
            .await;
        assert_eq!(
            resume.err().map(|error| error.to_string()),
            Some("node not found".to_string())
        );
    }

    fn heartbeat(node: &str) -> HeartbeatRequest {
        HeartbeatRequest {
            node_name: node.to_string(),
            last_scan_epoch: 0,
        }
    }

    #[tokio::test]
    async fn heartbeat_requires_known_node_and_matching_name() {
        let state = joined().await;
        assert!(state
            .heartbeat(heartbeat("devbox"), "missing")
            .await
            .is_err());
        assert!(state.heartbeat(heartbeat("other"), "fp").await.is_err());
        let response = state.heartbeat(heartbeat("devbox"), "fp").await.unwrap();
        assert!(response.ok);
    }

    /// A joined node plus one environment: the starting point for the command
    /// delivery tests below.
    async fn joined_with_environment() -> RuntimeState {
        let state = joined().await;
        sqlx::query("INSERT INTO environments (name) VALUES ('主环境')")
            .execute(&state.pool)
            .await
            .unwrap();
        state
    }

    async fn queue(state: &RuntimeState, node: &str, kind: &str, payload: &str) {
        let mut connection = state.pool.acquire().await.unwrap();
        enqueue_command(&mut connection, node, kind, payload)
            .await
            .unwrap();
    }

    async fn report(state: &RuntimeState, results: Vec<CommandResult>) {
        state
            .report_commands(
                CommandResultRequest {
                    node_name: "devbox".to_string(),
                    results,
                },
                "fp",
            )
            .await
            .unwrap();
    }

    async fn sync_status(state: &RuntimeState) -> String {
        sqlx::query_scalar("SELECT sync_status FROM environments WHERE name = '主环境'")
            .fetch_one(&state.pool)
            .await
            .unwrap()
    }

    async fn notification_titles(state: &RuntimeState) -> Vec<String> {
        state
            .notifications()
            .await
            .unwrap()
            .into_iter()
            .map(|notice| notice.title)
            .collect()
    }

    /// Queues the start and resume commands a session round produces.
    async fn session_round(state: &RuntimeState, title: &str, session_id: &str) {
        state
            .create_session(SessionCreateRequest {
                title: title.to_string(),
                node_name: "devbox".to_string(),
                agent: "opencode".to_string(),
            })
            .await
            .unwrap();
        state
            .resume_session(SessionResumeRequest {
                session_id: session_id.to_string(),
                fd_node: "devbox".to_string(),
                fd_agent: "opencode".to_string(),
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn finished_commands_are_bounded_but_pending_ones_survive() {
        let state = joined().await;
        let mut connection = state.pool.acquire().await.unwrap();
        // One pending command, then more finished ones than the limit allows.
        enqueue_command(&mut connection, "devbox", "配置同步", "{}")
            .await
            .unwrap();
        for _ in 0..4 {
            enqueue_command(&mut connection, "devbox", "配置同步", "{}")
                .await
                .unwrap();
        }
        sqlx::query("UPDATE node_commands SET status = '完成' WHERE id > 1")
            .execute(&mut *connection)
            .await
            .unwrap();
        crate::history::trim_commands(&mut connection, 2)
            .await
            .unwrap();
        let remaining: Vec<(i64, String)> =
            sqlx::query_as("SELECT id, status FROM node_commands ORDER BY id")
                .fetch_all(&mut *connection)
                .await
                .unwrap();
        // The pending command is never removed, and only the newest finished
        // commands inside the limit stay.
        assert_eq!(
            remaining,
            vec![
                (1, COMMAND_PENDING.to_string()),
                (4, "完成".to_string()),
                (5, "完成".to_string())
            ]
        );
    }

    #[tokio::test]
    async fn heartbeat_delivers_commands_once_and_results_update_visible_state() {
        let state = joined_with_environment().await;
        queue(&state, "devbox", "配置同步", r#"{"environment":"主环境"}"#).await;
        queue(&state, "devbox", "未知命令", "{}").await;
        let delivered = state.heartbeat(heartbeat("devbox"), "fp").await.unwrap();
        assert_eq!(delivered.commands.len(), 2);
        assert!(state
            .heartbeat(heartbeat("devbox"), "fp")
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
        report(
            &state,
            vec![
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
        )
        .await;
        assert_eq!(sync_status(&state).await, "已同步");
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
    }

    #[tokio::test]
    async fn a_failed_sync_report_marks_the_environment() {
        let state = joined_with_environment().await;
        queue(&state, "devbox", "配置同步", r#"{"environment":"主环境"}"#).await;
        let delivered = state.heartbeat(heartbeat("devbox"), "fp").await.unwrap();
        report(
            &state,
            vec![CommandResult {
                id: delivered.commands[0].id,
                ok: false,
                detail: "write failed".to_string(),
            }],
        )
        .await;
        assert_eq!(sync_status(&state).await, "同步失败");
        assert!(notification_titles(&state)
            .await
            .iter()
            .any(|title| title.contains("配置同步失败")));
    }

    #[tokio::test]
    async fn a_late_report_for_a_superseded_round_is_ignored() {
        let state = joined_with_environment().await;
        queue(&state, "devbox", "配置同步", r#"{"environment":"主环境"}"#).await;
        let delivered = state.heartbeat(heartbeat("devbox"), "fp").await.unwrap();
        sqlx::query("UPDATE environments SET sync_status = '已同步' WHERE name = '主环境'")
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE node_commands SET status = '已取代' WHERE id = ?1")
            .bind(delivered.commands[0].id)
            .execute(&state.pool)
            .await
            .unwrap();
        report(
            &state,
            vec![CommandResult {
                id: delivered.commands[0].id,
                ok: false,
                detail: "late".to_string(),
            }],
        )
        .await;
        assert_eq!(sync_status(&state).await, "已同步");
    }

    #[tokio::test]
    async fn session_commands_report_start_and_resume_outcomes() {
        let state = joined_with_environment().await;
        session_round(&state, "新会话", "s1").await;
        let delivered = state.heartbeat(heartbeat("devbox"), "fp").await.unwrap();
        assert_eq!(delivered.commands.len(), 2);
        report(
            &state,
            delivered
                .commands
                .iter()
                .map(|command| CommandResult {
                    id: command.id,
                    ok: false,
                    detail: "agent missing".to_string(),
                })
                .collect(),
        )
        .await;
        let titles = notification_titles(&state).await;
        assert!(titles.iter().any(|title| title.contains("启动失败")));
        assert!(titles.iter().any(|title| title.contains("恢复失败")));

        session_round(&state, "第二个会话", "s2").await;
        let pending = notification_titles(&state).await;
        assert!(!pending
            .iter()
            .any(|title| title.contains("已启动") || title.contains("已恢复")));
        let delivered = state.heartbeat(heartbeat("devbox"), "fp").await.unwrap();
        assert_eq!(delivered.commands.len(), 2);
        report(
            &state,
            delivered
                .commands
                .iter()
                .map(|command| CommandResult {
                    id: command.id,
                    ok: true,
                    detail: "done".to_string(),
                })
                .collect(),
        )
        .await;
        let titles = notification_titles(&state).await;
        assert!(titles
            .iter()
            .any(|title| title.contains("第二个会话 已启动")));
        assert!(titles.iter().any(|title| title.contains("会话 s2 已恢复")));
    }

    #[tokio::test]
    async fn multi_node_sync_status_never_hides_a_failure() {
        let state = joined().await;
        let token = admission(&state).await;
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
            state.heartbeat(heartbeat(node), fingerprint).await.unwrap();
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
    async fn a_token_needs_an_existing_environment_and_a_usable_token_to_admit() {
        let state = joined().await;
        /// The refusal text the node and the web page both show; `Ok` keeps
        /// the acceptance case explicit instead of hiding it in a bool.
        fn refusal<T>(result: Result<T, AppError>) -> Result<(), String> {
            result.map(|_| ()).map_err(|error| error.to_string())
        }
        sqlx::query("DELETE FROM environments")
            .execute(&state.pool)
            .await
            .unwrap();
        assert_eq!(
            refusal(state.create_token("不存在").await),
            Err("environment not found".to_string())
        );
        sqlx::query("INSERT INTO environments (name) VALUES ('主环境')")
            .execute(&state.pool)
            .await
            .unwrap();
        let join = |token: &str| JoinRequest {
            token: token.to_string(),
            node_name: "other-node".to_string(),
        };
        assert_eq!(
            refusal(state.join(join("missing"), "fp-missing").await),
            Err("invalid token".to_string())
        );
        let spent = state.create_token("主环境").await.unwrap().token;
        assert!(state.join(join(&spent), "fp-spent").await.is_ok());
        assert_eq!(
            refusal(state.join(join(&spent), "fp-spent-again").await),
            Err("token unavailable".to_string())
        );
        let revoked = state.create_token("主环境").await.unwrap().token;
        sqlx::query("UPDATE admission_tokens SET revoked = 1 WHERE token = ?1")
            .bind(&revoked)
            .execute(&state.pool)
            .await
            .unwrap();
        assert_eq!(
            refusal(state.join(join(&revoked), "fp-revoked").await),
            Err("token unavailable".to_string())
        );
        sqlx::query("INSERT INTO admission_tokens (token, environment, revoked, used) VALUES ('unbound', '', 0, 0)")
            .execute(&state.pool)
            .await
            .unwrap();
        assert_eq!(
            refusal(state.join(join("unbound"), "fp-unbound").await),
            Err("token is not bound to an environment".to_string())
        );
    }

    #[tokio::test]
    async fn minting_a_new_token_revokes_the_older_tokens_of_the_environment() {
        let state = joined().await;
        sqlx::query("INSERT INTO environments (name) VALUES ('环境甲'), ('环境乙')")
            .execute(&state.pool)
            .await
            .unwrap();
        let old = state.create_token("环境甲").await.unwrap().token;
        let other = state.create_token("环境乙").await.unwrap().token;
        let fresh = state.create_token("环境甲").await.unwrap().token;
        let join = |token: &str, node_name: &str| JoinRequest {
            token: token.to_string(),
            node_name: node_name.to_string(),
        };
        // Only the newest token still admits; the old one is refused rather
        // than left capable of admitting a node.
        assert!(state
            .join(join(&fresh, "fresh-node"), "fp-fresh")
            .await
            .is_ok());
        assert_eq!(
            state
                .join(join(&old, "old-node"), "fp-old")
                .await
                .err()
                .map(|e| e.to_string()),
            Some("token unavailable".to_string())
        );
        // Revoking stops at the environment boundary.
        assert!(state
            .join(join(&other, "other-node"), "fp-other")
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn resync_supersedes_a_delivered_command_so_the_latest_report_syncs() {
        let state = joined().await;
        sqlx::query("INSERT INTO environments (name) VALUES ('环境')")
            .execute(&state.pool)
            .await
            .unwrap();
        // The joined node was admitted into its own environment; this test is
        // about command superseding, so move it into the synced one.
        sqlx::query("UPDATE nodes SET environment = '环境'")
            .execute(&state.pool)
            .await
            .unwrap();
        let environments = crate::environments::EnvironmentState::from_pool(state.pool.clone());
        environments.sync("环境").await.unwrap();
        state.heartbeat(heartbeat("devbox"), "fp").await.unwrap();
        // The node took command 1 but never reported it; a new sync round must
        // not let that in-flight command keep the environment out of 已同步.
        environments.sync("环境").await.unwrap();
        state.heartbeat(heartbeat("devbox"), "fp").await.unwrap();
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
    async fn not_found_probes_are_not_reported_as_failures() {
        use protocol::{PROBE_FAILED, PROBE_NOT_FOUND};
        let state = joined().await;
        state
            .report_agents(
                AgentReportRequest {
                    node_name: "devbox".to_string(),
                    agents: vec![probe(PROBE_NOT_FOUND)],
                },
                "fp",
            )
            .await
            .unwrap();
        state
            .report_agents(
                AgentReportRequest {
                    node_name: "devbox".to_string(),
                    agents: vec![probe(PROBE_FAILED)],
                },
                "fp",
            )
            .await
            .unwrap();
        let kinds: Vec<String> = state
            .notifications()
            .await
            .unwrap()
            .into_iter()
            .map(|notice| notice.kind)
            .collect();
        // A missing binary is a probe verdict of its own, not a failure: both
        // verdicts land under the probe kind, never under the failure kind.
        let probe_kinds: Vec<&String> = kinds
            .iter()
            .filter(|kind| kind.as_str() == NOTICE_PROBE)
            .collect();
        assert_eq!(probe_kinds.len(), 2);
        assert!(!kinds
            .iter()
            .any(|kind| kind == PROBE_NOT_FOUND || kind == PROBE_FAILED));
        assert!(!kinds.iter().any(|kind| kind == "失败"));
        let titles: Vec<String> = state
            .notifications()
            .await
            .unwrap()
            .into_iter()
            .map(|notice| notice.title)
            .collect();
        assert!(
            titles.iter().any(|title| title.contains(PROBE_NOT_FOUND)),
            "{titles:?}"
        );
        assert!(
            titles.iter().any(|title| title.contains(PROBE_FAILED)),
            "{titles:?}"
        );
    }

    // An agent report goes through the same verified transaction as every
    // other report: an unknown key or a mismatched name fails, and a valid
    // one keeps the node online.
    #[tokio::test]
    async fn report_agents_verifies_the_signing_node() {
        let state = joined().await;
        assert!(state
            .report_agents(
                AgentReportRequest {
                    node_name: "devbox".to_string(),
                    agents: vec![probe(PROBE_READY)],
                },
                "other-fp",
            )
            .await
            .is_err());
        assert!(state
            .report_agents(
                AgentReportRequest {
                    node_name: "other".to_string(),
                    agents: vec![probe(PROBE_READY)],
                },
                "fp",
            )
            .await
            .is_err());
        // A node that has never reported agents stores the default empty list,
        // so the first report compares against nothing.
        state
            .report_agents(
                AgentReportRequest {
                    node_name: "devbox".to_string(),
                    agents: Vec::new(),
                },
                "fp",
            )
            .await
            .unwrap();
        assert!(state.nodes().await.unwrap()[0].agents.is_empty());
        sqlx::query("UPDATE nodes SET last_seen = 0")
            .execute(&state.pool)
            .await
            .unwrap();
        state
            .report_agents(
                AgentReportRequest {
                    node_name: "devbox".to_string(),
                    agents: vec![probe(PROBE_READY)],
                },
                "fp",
            )
            .await
            .unwrap();
        let nodes = state.nodes().await.unwrap();
        assert_eq!(nodes[0].status, "在线");
        assert_eq!(nodes[0].agents.len(), 1);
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
            fd_updated_at: None,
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
            .bind(unix_seconds() - OFFLINE_AFTER.as_secs() as i64 - 1)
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
        let response = state.heartbeat(heartbeat("devbox"), "fp").await.unwrap();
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
        // The start command has no session id yet, so its audit names the
        // session by the title the user typed instead of an invented id.
        assert_eq!(audit[1].object, "新会话");
    }

    #[tokio::test]
    async fn notification_and_audit_history_is_capped() {
        let state = state().await;
        let mut tx = state.pool.begin().await.unwrap();
        for _ in 0..(MAX_NOTIFICATIONS + 1) {
            notify(&mut tx, "系统", "t", "", "", None).await.unwrap();
        }
        tx.commit().await.unwrap();
        assert_eq!(
            state.notifications().await.unwrap().len(),
            MAX_NOTIFICATIONS as usize
        );
        let mut tx = state.pool.begin().await.unwrap();
        for _ in 0..=MAX_AUDIT {
            record_audit(&mut tx, "o", "a", "页面", "成功")
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
        assert_eq!(state.audit().await.unwrap().len(), MAX_AUDIT as usize);
    }

    #[tokio::test]
    async fn runtime_state_survives_reopening_the_database() {
        let dir = std::env::temp_dir().join(format!("foundry-runtime-{}", std::process::id()));
        let cleared = std::fs::remove_dir_all(&dir).is_ok();
        assert!(cleared || !dir.exists(), "cannot clear {dir:?}");
        let path = dir.join("foundry.db");
        let pool = crate::db::open(&path).await.unwrap();
        let state = RuntimeState::from_pool(pool.clone());
        let token = admission(&state).await;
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
