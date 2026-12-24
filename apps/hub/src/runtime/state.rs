use crate::api::{AppError, OkResponse};
use crate::auth::{random_token, unix_seconds};
use crate::commands::enqueue_command;
use crate::crypto::CredentialCipher;
use crate::environments::EnvironmentState;
use crate::history::{notify, record_audit};
use crate::objects::{hub_settings, list_provider_records, list_tag_records};
use crate::preview;
use crate::status::{
    COMMAND_DELIVERED, COMMAND_DONE, COMMAND_FAILED, COMMAND_PENDING, NODE_OFFLINE, NODE_ONLINE,
    OUTCOME_FAILED, OUTCOME_OK, TASK_DONE, TASK_FAILED,
};
use acp::{AgentProbe, RegistryEntry, SessionSummary};
pub use protocol::{
    AgentReportRequest, CommandResult, CommandResultRequest, HeartbeatRequest, HeartbeatResponse,
    JoinRequest, NodeCommand, ProviderSettings, SessionCommand, SessionReportRequest,
    SkillSettings, COMMAND_RESUME_SESSION, COMMAND_START_SESSION,
};
use protocol::{NOTICE_PROBE, PROBE_READY};
use serde::{Deserialize, Serialize};
use sqlx::{SqliteConnection, SqlitePool};
use std::collections::HashMap;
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

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct SessionCreateRequest {
    #[serde(default)]
    pub title: String,
    #[serde(default, alias = "node_name")]
    pub node: String,
    #[serde(default)]
    pub agent: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub tag: String,
    #[serde(default)]
    pub bypass: bool,
    #[serde(default)]
    pub environment: String,
}

impl SessionCreateRequest {
    pub fn display_title(&self) -> String {
        if self.title.trim().is_empty() {
            let trimmed = self.message.trim();
            if trimmed.is_empty() {
                self.agent.trim().to_string()
            } else {
                trimmed.chars().take(30).collect()
            }
        } else {
            self.title.trim().to_string()
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SessionResumeRequest {
    pub session_id: String,
    pub fd_node: String,
    pub fd_agent: String,
    #[serde(default)]
    pub fd_message: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct NodeProjection {
    pub name: String,
    pub fingerprint: String,
    pub environment: String,
    pub status: String,
    pub last_seen: u64,
    pub agents: Vec<AgentProbe>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Current running session label; empty when idle.
    #[serde(default)]
    pub current: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct CreatedSession {
    pub session: crate::events::ChatSession,
    pub event: crate::events::SessionEvent,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct SessionOptions {
    pub agents: Vec<String>,
    pub providers: Vec<crate::objects::Provider>,
    pub tags: Vec<crate::objects::Tag>,
    pub nodes: Vec<NodeProjection>,
    pub default_environment: String,
    pub last_choices: crate::objects::LastSessionChoices,
    pub preview: preview::SessionPlan,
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
    tags: String,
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

/// Hub runtime state persisted in SQLite: admission tokens, nodes, the agent
/// registry, notifications and audit survive a Hub restart.
#[derive(Clone)]
pub struct RuntimeState {
    pool: SqlitePool,
    cipher: Option<CredentialCipher>,
    registry_client: reqwest::Client,
    registry_url: String,
}

impl RuntimeState {
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub fn from_pool(pool: SqlitePool) -> Self {
        Self {
            pool,
            cipher: None,
            registry_client: reqwest::Client::new(),
            registry_url: crate::registry::REGISTRY_URL.to_string(),
        }
    }

    /// Overrides the online registry source, so tests can point at a stub
    /// server instead of the public CDN.
    #[cfg(test)]
    pub fn with_registry_fetch(mut self, client: reqwest::Client, url: &str) -> Self {
        self.registry_client = client;
        self.registry_url = url.to_string();
        self
    }

    /// Credentials are decrypted only for the start-session command payload.
    pub fn with_cipher(mut self, cipher: CredentialCipher) -> Self {
        self.cipher = Some(cipher);
        self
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
        let tags_json = serde_json::to_string(&request.tags).map_err(crate::api::internal_error)?;
        sqlx::query("UPDATE nodes SET tags = ?1 WHERE fingerprint = ?2")
            .bind(tags_json)
            .bind(fingerprint)
            .execute(&mut *tx)
            .await?;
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
            .map(|(id, kind, stored)| {
                crate::commands::decrypt_payload(&stored, self.cipher.as_ref()).map(|payload| {
                    NodeCommand { id, kind, payload }
                })
            })
            .collect::<Result<Vec<_>, AppError>>()?;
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
            let payload = crate::commands::decrypt_payload(&payload, self.cipher.as_ref())?;
            Self::apply_command_result(&mut tx, &kind, &payload, result).await?;
            if kind == COMMAND_START_SESSION && result.ok {
                Self::link_agent_session(&mut tx, &payload, &result.detail).await?;
            }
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

    /// The node reports `会话 {title} 已启动：{agent_session}`; the trailing id
    /// is what lets streamed events find their chat session.
    async fn link_agent_session(
        connection: &mut SqliteConnection,
        payload: &str,
        detail: &str,
    ) -> Result<(), AppError> {
        let payload_json: serde_json::Value = serde_json::from_str(payload).map_err(crate::api::internal_error)?;
        let id = payload_json
            .get("session_id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        let agent_session = detail
            .rsplit_once('：')
            .map(|(_, tail)| tail.trim())
            .unwrap_or_default();
        if id.is_empty() || agent_session.is_empty() {
            return Ok(());
        }
        sqlx::query("UPDATE chat_sessions SET agent_session_id = ?1 WHERE id = ?2")
            .bind(agent_session)
            .bind(id)
            .execute(connection)
            .await?;
        Ok(())
    }

    async fn apply_command_result(
        connection: &mut SqliteConnection,
        kind: &str,
        payload: &str,
        result: &CommandResult,
    ) -> Result<(), AppError> {
        let payload_json: serde_json::Value = serde_json::from_str(payload).map_err(crate::api::internal_error)?;
        let text = |field: &str| {
            payload_json
                .get(field)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        if kind == COMMAND_START_SESSION || kind == COMMAND_RESUME_SESSION {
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

    pub async fn report_events(
        &self,
        request: protocol::SessionEventReport,
        fingerprint: &str,
    ) -> Result<OkResponse, AppError> {
        let mut tx = self.verified_tx(fingerprint, &request.node_name).await?;
        let session = crate::events::find_session_by_agent_id(&mut tx, &request.session_id).await?;
        let Some(session_id) = session else {
            return Err(AppError::BadRequest(
                "agent session is not linked to a chat session",
            ));
        };
        for event in &request.events {
            crate::events::insert_event_full(
                &mut tx,
                &session_id,
                &event.kind,
                &event.body,
                &event.tool_name,
                &event.tool_detail,
            )
            .await?;
        }
        tx.commit().await?;
        Ok(OkResponse { ok: true })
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
        let previous: Vec<AgentProbe> = serde_json::from_str(&previous).map_err(crate::api::internal_error)?;
        let body = serde_json::to_string(&request.agents).map_err(crate::api::internal_error)?;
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
        let body = serde_json::to_string(&sessions).map_err(crate::api::internal_error)?;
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
            "SELECT name, fingerprint, environment, last_seen, agents, tags FROM nodes",
        )
        .fetch_all(&self.pool)
        .await?;
        let now = unix_seconds() as u64;
        let mut projections = Vec::new();
        for row in rows {
            let agents: Vec<AgentProbe> = serde_json::from_str(&row.agents).map_err(crate::api::internal_error)?;
            let tags: Vec<String> = serde_json::from_str(&row.tags).map_err(crate::api::internal_error)?;
            let running: Option<(String, String)> = sqlx::query_as(
                "SELECT id, title FROM chat_sessions WHERE node = ?1 AND status = ?2 ORDER BY updated_at DESC LIMIT 1",
            )
            .bind(&row.name)
            .bind(crate::status::TASK_RUNNING)
            .fetch_optional(&self.pool)
            .await?;
            let current = match running {
                Some((id, title)) => {
                    let short: String = id.chars().take(4).collect();
                    format!("#{short} {title}")
                }
                None => String::new(),
            };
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
                tags,
                current,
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
            entries.push(serde_json::from_str(&body).map_err(crate::api::internal_error)?);
        }
        Ok(entries)
    }

    /// Pulls the published metadata and replaces the local cache only when the
    /// fetch and projection both succeed; a failure leaves the old cache intact.
    pub async fn refresh_registry(&self) -> Result<usize, AppError> {
        let entries =
            crate::registry::fetch_entries(&self.registry_client, &self.registry_url).await?;
        let count = entries.len();
        self.set_registry(entries).await?;
        Ok(count)
    }

    pub async fn set_registry(&self, entries: Vec<RegistryEntry>) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM registry_entries")
            .execute(&mut *tx)
            .await?;
        for (position, entry) in entries.iter().enumerate() {
            let body = serde_json::to_string(entry).map_err(crate::api::internal_error)?;
            sqlx::query("INSERT INTO registry_entries (position, body) VALUES (?1, ?2)")
                .bind(position as i64)
                .bind(body)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// The bin path lives on the node's machine, not the Hub's, so it cannot
    /// be checked here. Adding one bumps the scan epoch so the node immediately
    /// probes it, matching the "添加并扫描" button.
    pub async fn add_manual_bin(&self, bin: String) -> Result<OkResponse, AppError> {
        if bin.trim().is_empty() {
            return Err(AppError::BadRequest("bin is required"));
        }
        sqlx::query("INSERT OR IGNORE INTO manual_bins (bin) VALUES (?1)")
            .bind(bin.trim())
            .execute(&self.pool)
            .await?;
        self.request_scan().await?;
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

    pub async fn sessions(&self) -> Result<Vec<crate::events::ChatSession>, AppError> {
        crate::events::list_sessions(&self.pool).await
    }

    /// Everything the chat page needs to render its four selectors and the
    /// submit preview line.
    pub async fn session_options(
        &self,
        input: preview::SessionInput,
    ) -> Result<SessionOptions, AppError> {
        let ctx = self.plan_context().await?;
        let settings = hub_settings(&self.pool).await?;
        let nodes = self.nodes().await?;
        let agents: Vec<String> = nodes
            .iter()
            .flat_map(|node| node.agents.iter())
            .filter(|probe| probe.status == PROBE_READY)
            .map(|probe| probe.id.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let providers = list_provider_records(&self.pool).await?;
        let tags = list_tag_records(&self.pool).await?;
        let plan = preview::plan(&input, &ctx);
        Ok(SessionOptions {
            agents,
            providers,
            tags,
            nodes,
            default_environment: settings.default_environment,
            last_choices: settings.last_choices,
            preview: plan,
        })
    }

    async fn plan_context(&self) -> Result<preview::PlanContext, AppError> {
        let settings = hub_settings(&self.pool).await?;
        let environments: Vec<String> =
            sqlx::query_scalar("SELECT name FROM environments ORDER BY name")
                .fetch_all(&self.pool)
                .await?;
        let nodes = self.nodes().await?;
        let ctx = preview::PlanContext {
            environments,
            default_environment: settings.default_environment,
            tags: crate::objects::list_tag_records(&self.pool)
                .await?
                .into_iter()
                .map(|tag| preview::TagChoice {
                    name: tag.name,
                    environments: tag.environments,
                    node_selector: tag.node_selector,
                    defaults: tag.defaults,
                })
                .collect(),
            nodes: nodes
                .iter()
                .map(|node| preview::NodeChoice {
                    name: node.name.clone(),
                    environment: node.environment.clone(),
                    online: node.status == NODE_ONLINE,
                    agents: node
                        .agents
                        .iter()
                        .filter(|probe| probe.status == PROBE_READY)
                        .map(|probe| probe.id.clone())
                        .collect(),
                    tags: node.tags.clone(),
                })
                .collect(),
            providers: crate::objects::list_provider_records(&self.pool)
                .await?
                .into_iter()
                .map(|provider| preview::ProviderChoice {
                    name: provider.name,
                    default_model: provider.default_model,
                    models: provider.models,
                })
                .collect(),
        };
        Ok(ctx)
    }

    pub async fn create_session(
        &self,
        request: SessionCreateRequest,
    ) -> Result<CreatedSession, AppError> {
        let ctx = self.plan_context().await?;
        let input = preview::SessionInput {
            agent: request.agent.clone(),
            provider: request.provider.clone(),
            model: request.model.clone(),
            tag: request.tag.clone(),
            node: request.node.clone(),
            environment: request.environment.clone(),
        };
        let resolved = preview::resolve(&input, &ctx).map_err(AppError::InvalidRequest)?;
        let id = crate::auth::random_token();
        let title = request.display_title();
        let now = unix_seconds();
        let provider = list_provider_records(&self.pool)
            .await?
            .into_iter()
            .find(|provider| provider.name == request.provider.trim());
        let model = if request.model.trim().is_empty() {
            provider
                .as_ref()
                .map(|provider| provider.default_model.clone())
                .unwrap_or_default()
        } else {
            request.model.trim().to_string()
        };
        let payload = self
            .start_session_payload(
                &id,
                &title,
                &request.agent,
                &request.message,
                &model,
                provider.as_ref(),
                request.bypass,
            )
            .await?;
        let payload_text = payload.to_string();
        let mut tx = self.pool.begin().await?;
        Self::require_node(&mut tx, &resolved.node).await?;
        sqlx::query(
            "INSERT INTO chat_sessions (id, title, message, environment, agent, model_provider, model, tag, node, bypass, status, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12)",
        )
        .bind(&id)
        .bind(&title)
        .bind(&request.message)
        .bind(&resolved.environment)
        .bind(request.agent.trim())
        .bind(request.provider.trim())
        .bind(&model)
        .bind(preview::normalize_tag(&request.tag))
        .bind(&resolved.node)
        .bind(request.bypass)
        .bind(crate::status::TASK_RUNNING)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        let event = crate::events::insert_event(&mut tx, &id, "user", &request.message).await?;
        enqueue_command(
            &mut tx,
            &resolved.node,
            COMMAND_START_SESSION,
            &payload_text,
            self.cipher.as_ref(),
        )
        .await?;
        let choices = serde_json::to_string(&crate::objects::LastSessionChoices {
            agent: request.agent.trim().to_string(),
            provider: request.provider.trim().to_string(),
            model,
            tag: preview::normalize_tag(&request.tag).to_string(),
            node: request.node.trim().to_string(),
        })
        .map_err(crate::api::internal_error)?;
        sqlx::query(
            "INSERT INTO settings (key, value) VALUES ('session_last_choices', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .bind(choices)
        .execute(&mut *tx)
        .await?;
        record_audit(&mut tx, &id, "会话创建", "页面", OUTCOME_OK).await?;
        tx.commit().await?;
        let session = crate::events::fetch_session(&self.pool, &id).await?;
        Ok(CreatedSession { session, event })
    }

    #[allow(clippy::too_many_arguments)]
    async fn start_session_payload(
        &self,
        id: &str,
        title: &str,
        agent: &str,
        message: &str,
        model: &str,
        provider: Option<&crate::objects::Provider>,
        bypass: bool,
    ) -> Result<serde_json::Value, AppError> {
        let skills: Vec<SkillSettings> =
            sqlx::query_as::<_, (String, String)>("SELECT name, body FROM skills ORDER BY name")
                .fetch_all(&self.pool)
                .await
                .map_err(crate::api::internal_error)?
                .into_iter()
                .map(|(name, body)| SkillSettings { name, body })
                .collect();
        let fd_provider = match provider {
            Some(provider) => {
                let credential = self.provider_credential(&provider.name).await?;
                Some(ProviderSettings {
                    name: provider.name.clone(),
                    endpoint: provider.endpoint.clone(),
                    default_model: provider.default_model.clone(),
                    models: provider.models.clone(),
                    credential,
                })
            }
            None => None,
        };
        let command = SessionCommand {
            session_id: id.to_string(),
            title: title.to_string(),
            agent: agent.trim().to_string(),
            fd_message: message.to_string(),
            fd_model: model.to_string(),
            fd_provider,
            fd_skills: skills,
            fd_bypass: bypass,
        };
        serde_json::to_value(command).map_err(crate::api::internal_error)
    }

    async fn provider_credential(&self, name: &str) -> Result<String, AppError> {
        let encrypted: Option<String> =
            sqlx::query_scalar("SELECT credential_enc FROM providers WHERE name = ?1")
                .bind(name)
                .fetch_optional(&self.pool)
                .await?;
        let encrypted = encrypted.unwrap_or_default();
        if encrypted.is_empty() {
            return Ok(String::new());
        }
        let failure = AppError::Internal("credential cipher is not configured".to_string());
        let cipher = self.cipher.as_ref().ok_or(failure)?;
        cipher.decrypt(&encrypted)
    }

    pub async fn session_events(
        &self,
        session_id: &str,
    ) -> Result<Vec<crate::events::SessionEvent>, AppError> {
        if crate::events::get_session(&self.pool, session_id)
            .await?
            .is_none()
        {
            return Err(AppError::InvalidRequest(format!(
                "会话 {session_id} 不存在"
            )));
        }
        let mut connection = self.pool.acquire().await?;
        crate::events::list_events(&mut connection, session_id).await
    }

    pub async fn resume_session(
        &self,
        request: SessionResumeRequest,
    ) -> Result<OkResponse, AppError> {
        let session = find_session_for_resume(&self.pool, &request.session_id).await?;
        let payload = match session {
            Some(session) => {
                let provider = list_provider_records(&self.pool)
                    .await?
                    .into_iter()
                    .find(|provider| provider.name == session.model_provider);
                self.start_session_payload(
                    &session.id,
                    &session.title,
                    &request.fd_agent,
                    &request.fd_message,
                    &session.model,
                    provider.as_ref(),
                    session.bypass,
                )
                .await?
            }
            None => serde_json::json!({
                "session_id": request.session_id,
                "agent": request.fd_agent,
                "fd_message": request.fd_message,
            }),
        };
        let mut tx = self.pool.begin().await?;
        Self::require_node(&mut tx, &request.fd_node).await?;
        enqueue_command(
            &mut tx,
            &request.fd_node,
            COMMAND_RESUME_SESSION,
            &payload.to_string(),
            self.cipher.as_ref(),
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

    pub async fn report_permission(
        &self,
        report: protocol::PermissionReport,
        fingerprint: &str,
    ) -> Result<crate::permissions::PermissionView, AppError> {
        let tx = self.verified_tx(fingerprint, &report.node_name).await?;
        tx.commit().await?;
        crate::permissions::record_request(&self.pool, &report.node_name, &report.request).await
    }

    pub async fn session_permission(
        &self,
        session_id: &str,
    ) -> Result<Option<crate::permissions::PermissionView>, AppError> {
        if crate::events::get_session(&self.pool, session_id)
            .await?
            .is_none()
        {
            return Err(AppError::BadRequest("会话不存在"));
        }
        crate::permissions::current(&self.pool, session_id).await
    }

    pub async fn decide_permission(
        &self,
        session_id: &str,
        request_id: &str,
        decision: &str,
    ) -> Result<crate::permissions::PermissionView, AppError> {
        crate::permissions::decide(&self.pool, session_id, request_id, decision).await
    }

    pub async fn set_session_bypass(
        &self,
        session_id: &str,
        enabled: bool,
    ) -> Result<(), AppError> {
        crate::permissions::set_bypass(&self.pool, session_id, enabled).await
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
                .map(|body| serde_json::from_str(&body).map_err(crate::api::internal_error))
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

    pub(super) async fn joined() -> RuntimeState {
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
        let reported: String =
            sqlx::query_scalar("SELECT sessions FROM nodes WHERE fingerprint = 'fp'")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert!(reported.contains("s1"));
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
        // Commands for an unknown node would queue forever, so they fail now.
        ready_opencode(&state).await;
        let create = state
            .create_session(SessionCreateRequest {
                title: "无处可去".to_string(),
                node: "nope".to_string(),
                agent: "opencode".to_string(),
                ..Default::default()
            })
            .await;
        assert_eq!(
            create.err().map(|error| error.to_string()),
            Some("节点 nope 不存在".to_string())
        );
        let resume = state
            .resume_session(SessionResumeRequest {
                session_id: "s1".to_string(),
                fd_node: "nope".to_string(),
                fd_agent: "opencode".to_string(),
                fd_message: String::new(),
            })
            .await;
        assert_eq!(
            resume.err().map(|error| error.to_string()),
            Some("node not found".to_string())
        );
    }

    pub(super) fn heartbeat(node: &str) -> HeartbeatRequest {
        HeartbeatRequest {
            node_name: node.to_string(),
            last_scan_epoch: 0,
            tags: Vec::new(),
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

    pub(super) async fn ready_opencode(state: &RuntimeState) {
        state
            .report_agents(
                AgentReportRequest {
                    node_name: "devbox".to_string(),
                    agents: vec![AgentProbe {
                        id: "opencode".to_string(),
                        name: "OpenCode".to_string(),
                        status: PROBE_READY.to_string(),
                        fd_node: "devbox".to_string(),
                        fd_reason: None,
                    }],
                },
                "fp",
            )
            .await
            .unwrap();
    }

    pub(super) async fn set_default_environment(state: &RuntimeState, environment: &str) {
        sqlx::query(
            "INSERT INTO settings (key, value) VALUES ('default_environment', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .bind(environment)
        .execute(&state.pool)
        .await
        .unwrap();
    }

    async fn queue(state: &RuntimeState, node: &str, kind: &str, payload: &str) {
        let mut connection = state.pool.acquire().await.unwrap();
        enqueue_command(&mut connection, node, kind, payload, None)
            .await
            .unwrap();
    }

    pub(super) async fn report(state: &RuntimeState, results: Vec<CommandResult>) {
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
    async fn session_round(state: &RuntimeState, title: &str) {
        ready_opencode(state).await;
        set_default_environment(state, "准入环境").await;
        let created = state
            .create_session(SessionCreateRequest {
                title: title.to_string(),
                node: "devbox".to_string(),
                agent: "opencode".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        state
            .resume_session(SessionResumeRequest {
                session_id: created.session.id,
                fd_node: "devbox".to_string(),
                fd_agent: "opencode".to_string(),
                fd_message: "继续".to_string(),
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn finished_commands_are_bounded_but_pending_ones_survive() {
        let state = joined().await;
        let mut connection = state.pool.acquire().await.unwrap();
        // One pending command, then more finished ones than the limit allows.
        enqueue_command(&mut connection, "devbox", "会话开始", "{}", None)
            .await
            .unwrap();
        for _ in 0..4 {
            enqueue_command(&mut connection, "devbox", "会话开始", "{}", None)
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
        queue(
            &state,
            "devbox",
            "自定义命令",
            r#"{"environment":"主环境"}"#,
        )
        .await;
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
        let statuses: Vec<String> =
            sqlx::query_scalar("SELECT status FROM node_commands ORDER BY id")
                .fetch_all(&state.pool)
                .await
                .unwrap();
        assert_eq!(statuses, vec!["完成".to_string(), "失败".to_string()]);
        report(
            &state,
            vec![CommandResult {
                id: delivered.commands[0].id,
                ok: true,
                detail: "late duplicate".to_string(),
            }],
        )
        .await;
        assert_eq!(state.audit().await.unwrap().len(), 3);
        let audit = state.audit().await.unwrap();
        assert_eq!(audit.len(), 3);
        assert_eq!(audit[0].action, "未知命令");
        assert_eq!(audit[1].action, "自定义命令");
    }

    #[tokio::test]
    async fn session_commands_report_start_and_resume_outcomes() {
        let state = joined_with_environment().await;
        session_round(&state, "新会话").await;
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

        session_round(&state, "第二个会话").await;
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
        assert!(titles.iter().any(|title| title.contains("已恢复")));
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
        let bin = "/usr/local/bin/opencode".to_string();
        assert!(state.add_manual_bin("  ".to_string()).await.is_err());
        let response = state.heartbeat(heartbeat("devbox"), "fp").await.unwrap();
        assert_eq!(response.scan_epoch, 0);
        assert!(state.add_manual_bin(bin.clone()).await.is_ok());
        assert_eq!(state.manual_bins().await.unwrap(), vec![bin]);
        // Adding a bin triggers a scan epoch bump so the node re-probes it.
        let response = state.heartbeat(heartbeat("devbox"), "fp").await.unwrap();
        assert_eq!(response.scan_epoch, 1);
        assert_eq!(state.request_scan().await.unwrap(), 2);
    }

    #[tokio::test]
    async fn session_events_and_notifications_flow() {
        let state = joined().await;
        ready_opencode(&state).await;
        assert!(state
            .create_session(SessionCreateRequest {
                title: "新会话".to_string(),
                node: "devbox".to_string(),
                agent: "opencode".to_string(),
                ..Default::default()
            })
            .await
            .is_ok());
        assert!(state
            .resume_session(SessionResumeRequest {
                session_id: "s1".to_string(),
                fd_node: "devbox".to_string(),
                fd_agent: "opencode".to_string(),
                fd_message: "继续".to_string(),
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
        let sessions = state.sessions().await.unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(audit[1].object, sessions[0].id);
        assert_eq!(sessions[0].title, "新会话");
        assert_eq!(
            SessionCreateRequest {
                agent: " opencode ".to_string(),
                ..Default::default()
            }
            .display_title(),
            "opencode"
        );
    }

    #[tokio::test]
    async fn notification_and_audit_history_is_capped() {
        let state = state().await;
        let mut tx = state.pool.begin().await.unwrap();
        for _ in 0..(MAX_NOTIFICATIONS + 1) {
            notify(&mut tx, "系统", "t", "", "", None).await.unwrap();
        }
        {
            let mut map = std::collections::HashMap::new();
            map.insert("k".to_string(), "v".to_string());
            notify(&mut tx, "系统", "t", "", "", Some(&map))
                .await
                .unwrap();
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
        sqlx::query("INSERT INTO chat_sessions (id, title, created_at, updated_at) VALUES ('bad', 't', 1, 1)")
            .execute(&state.pool)
            .await
            .unwrap();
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

#[cfg(test)]
mod session_start_tests {
    use super::tests::{heartbeat, joined, ready_opencode, report};
    use super::*;

    #[tokio::test]
    async fn session_options_lists_choices_and_preview() {
        let state = joined().await;
        ready_opencode(&state).await;
        let options = state
            .session_options(preview::SessionInput {
                agent: "opencode".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(options.agents, vec!["opencode".to_string()]);
        assert_eq!(options.default_environment, "准入环境");
        assert_eq!(options.nodes.len(), 1);
        assert_eq!(options.nodes[0].tags, Vec::<String>::new());
        assert!(options.preview.can_submit);
        assert_eq!(options.preview.node, "devbox");
        // Every offered agent must be accepted by preview resolution on a
        // ready node: name/id drift used to make the UI's own options unusable.
        let ctx = state.plan_context().await.unwrap();
        for agent in &options.agents {
            let resolved = preview::resolve(
                &preview::SessionInput {
                    agent: agent.clone(),
                    ..Default::default()
                },
                &ctx,
            );
            assert!(resolved.is_ok(), "offered agent {agent} failed: {resolved:?}");
        }
    }

    #[tokio::test]
    async fn create_session_rejects_with_readable_reason_and_does_not_queue() {
        let state = joined().await;
        let error = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "你好".to_string(),
                ..Default::default()
            })
            .await
            .err()
            .unwrap();
        assert_eq!(
            error.to_string(),
            "环境 准入环境 在线节点上没有可用的 opencode"
        );
        assert!(state.sessions().await.unwrap().is_empty());
        let mut connection = state.pool.acquire().await.unwrap();
        let queued: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM node_commands")
            .fetch_one(&mut *connection)
            .await
            .unwrap();
        assert_eq!(queued, 0);
    }

    #[tokio::test]
    async fn create_session_stores_choice_payload_and_remembers_it() {
        let state = joined().await;
        ready_opencode(&state).await;
        let created = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "查一下慢查询".to_string(),
                provider: "openrouter".to_string(),
                model: "m2".to_string(),
                tag: String::new(),
                bypass: true,
                ..Default::default()
            })
            .await
            .unwrap_err();
        // A provider that is not configured is a readable rejection, not a 500.
        assert_eq!(created.to_string(), "提供商 openrouter 不存在");

        sqlx::query(
            "INSERT INTO providers (name, endpoint, default_model, models, credential_hint) VALUES ('openrouter', 'https://example.invalid', 'm1', '[\"m1\",\"m2\"]', '')",
        )
        .execute(&state.pool)
        .await
        .unwrap();
        let created = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "查一下慢查询".to_string(),
                provider: "openrouter".to_string(),
                model: "m2".to_string(),
                bypass: true,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(created.session.environment, "准入环境");
        assert_eq!(created.session.node, "devbox");
        assert_eq!(created.session.model_provider, "openrouter");
        assert_eq!(created.session.model, "m2");
        assert!(created.session.bypass);
        assert_eq!(created.event.kind, "user");
        assert_eq!(created.event.body, "查一下慢查询");

        let mut connection = state.pool.acquire().await.unwrap();
        let payload: String = sqlx::query_scalar(
            "SELECT payload FROM node_commands WHERE kind = ?1 ORDER BY id DESC LIMIT 1",
        )
        .bind(COMMAND_START_SESSION)
        .fetch_one(&mut *connection)
        .await
        .unwrap();
        let payload: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(payload["fd_message"], "查一下慢查询");
        assert_eq!(payload["fd_model"], "m2");
        assert_eq!(payload["fd_provider"]["name"], "openrouter");
        assert_eq!(payload["fd_provider"]["credential"], "");
        assert_eq!(payload["fd_bypass"], true);
        assert!(payload.get("fd_skills").is_none());
        drop(connection);

        let options = state
            .session_options(preview::SessionInput::default())
            .await
            .unwrap();
        assert_eq!(options.last_choices.agent, "opencode");
        assert_eq!(options.last_choices.provider, "openrouter");
        assert_eq!(options.last_choices.model, "m2");
        assert_eq!(options.last_choices.node, "");
    }

    #[tokio::test]
    async fn session_events_are_listed_in_order_and_unknown_session_fails() {
        let state = joined().await;
        ready_opencode(&state).await;
        let created = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "第一条".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        let events = state.session_events(&created.session.id).await.unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].body, "第一条");
        assert_eq!(
            state
                .session_events("missing")
                .await
                .unwrap_err()
                .to_string(),
            "会话 missing 不存在"
        );
    }

    #[tokio::test]
    async fn node_streamed_events_are_persisted_against_the_linked_session() {
        let state = joined().await;
        ready_opencode(&state).await;
        let created = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "你好".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        let delivered = state.heartbeat(heartbeat("devbox"), "fp").await.unwrap();
        let start = delivered
            .commands
            .iter()
            .find(|command| command.kind == COMMAND_START_SESSION)
            .unwrap();
        report(
            &state,
            vec![CommandResult {
                id: start.id,
                ok: true,
                detail: "会话 新会话 已启动：agent-s1".to_string(),
            }],
        )
        .await;
        let unlinked = state
            .report_events(
                protocol::SessionEventReport {
                    node_name: "devbox".to_string(),
                    session_id: "other".to_string(),
                    events: Vec::new(),
                },
                "fp",
            )
            .await;
        assert!(unlinked.is_err());
        state
            .report_events(
                protocol::SessionEventReport {
                    node_name: "devbox".to_string(),
                    session_id: "agent-s1".to_string(),
                    events: vec![
                        protocol::SessionEventInput {
                            kind: "agent".to_string(),
                            body: "回复".to_string(),
                            tool_name: String::new(),
                            tool_detail: String::new(),
                        },
                        protocol::SessionEventInput {
                            kind: "tool".to_string(),
                            body: "读取文件".to_string(),
                            tool_name: "读取文件".to_string(),
                            tool_detail: "in_progress".to_string(),
                        },
                        protocol::SessionEventInput {
                            kind: "error".to_string(),
                            body: "出错".to_string(),
                            tool_name: String::new(),
                            tool_detail: String::new(),
                        },
                    ],
                },
                "fp",
            )
            .await
            .unwrap();
        let events = state.session_events(&created.session.id).await.unwrap();
        assert_eq!(events.len(), 4);
        assert_eq!(events[1].kind, "agent");
        assert_eq!(events[2].tool_name, "读取文件");
        assert_eq!(events[3].kind, "error");
    }

    #[tokio::test]
    async fn create_session_sends_sealed_credentials_skills_and_provider_default_model() {
        let pool = crate::db::open_in_memory().await.unwrap();
        sqlx::query("INSERT INTO environments (name) VALUES ('主环境')")
            .execute(&pool)
            .await
            .unwrap();
        let cipher = crate::crypto::CredentialCipher::new(&[7u8; 32]).unwrap();
        let state = RuntimeState::from_pool(pool).with_cipher(cipher.clone());
        let token = state.create_token("主环境").await.unwrap();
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
        ready_opencode(&state).await;
        let sealed = cipher.encrypt("sk-secret").unwrap();
        sqlx::query(
            "INSERT INTO providers (name, endpoint, default_model, models, credential_enc, credential_hint) VALUES ('openrouter', 'https://example.invalid', 'm1', '[\"m1\"]', ?1, 'sk-… 已保存')",
        )
        .bind(&sealed)
        .execute(&state.pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO skills (name, body) VALUES ('review', '先读测试')")
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO tags (name, environments, node_selector, defaults) VALUES ('docs', '[\"主环境\"]', '', '{}')",
        )
        .execute(&state.pool)
        .await
        .unwrap();
        let created = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "看一下".to_string(),
                provider: "openrouter".to_string(),
                tag: "docs".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(created.session.model, "m1");
        let mut connection = state.pool.acquire().await.unwrap();
        let payload: String = sqlx::query_scalar(
            "SELECT payload FROM node_commands WHERE kind = ?1 ORDER BY id DESC LIMIT 1",
        )
        .bind(COMMAND_START_SESSION)
        .fetch_one(&mut *connection)
        .await
        .unwrap();
        assert!(!payload.contains("sk-secret"), "node_commands must not store plaintext credentials");
        let delivered = crate::commands::decrypt_payload(&payload, Some(&cipher)).unwrap();
        let payload: serde_json::Value = serde_json::from_str(&delivered).unwrap();
        assert_eq!(payload["fd_provider"]["credential"], "sk-secret");
        assert_eq!(payload["fd_skills"][0]["name"], "review");
        drop(connection);
        state
            .resume_session(SessionResumeRequest {
                session_id: created.session.id.clone(),
                fd_node: "devbox".to_string(),
                fd_agent: "opencode".to_string(),
                fd_message: "继续".to_string(),
            })
            .await
            .unwrap();
        let mut connection = state.pool.acquire().await.unwrap();
        let resumed: String = sqlx::query_scalar(
            "SELECT payload FROM node_commands WHERE kind = ?1 ORDER BY id DESC LIMIT 1",
        )
        .bind(COMMAND_RESUME_SESSION)
        .fetch_one(&mut *connection)
        .await
        .unwrap();
        assert!(!resumed.contains("sk-secret"), "node_commands must not store plaintext credentials");
        let resumed: serde_json::Value =
            serde_json::from_str(&crate::commands::decrypt_payload(&resumed, Some(&cipher)).unwrap()).unwrap();
        assert_eq!(resumed["fd_provider"]["credential"], "sk-secret");
        assert_eq!(resumed["fd_skills"][0]["name"], "review");
        assert_eq!(resumed["fd_model"], "m1");
        drop(connection);
        let options = state
            .session_options(preview::SessionInput::default())
            .await
            .unwrap();
        assert_eq!(options.tags.len(), 1);
        assert_eq!(options.tags[0].name, "docs");
        // The credential must not appear in anything the page, audit or
        // notification list shows after a refresh.
        let audit_log = serde_json::to_string(&state.audit().await.unwrap()).unwrap();
        let notice_log = serde_json::to_string(&state.notifications().await.unwrap()).unwrap();
        let page = serde_json::to_string(&options).unwrap();
        assert!(!audit_log.contains("sk-secret"));
        assert!(!notice_log.contains("sk-secret"));
        assert!(!page.contains("sk-secret"));

        // A provider row whose credential is empty still yields a start payload.
        let bare = RuntimeState::from_pool(crate::db::open_in_memory().await.unwrap());
        sqlx::query("INSERT INTO environments (name) VALUES ('主环境')")
            .execute(&bare.pool)
            .await
            .unwrap();
        let token = bare.create_token("主环境").await.unwrap();
        bare.join(
            JoinRequest {
                token: token.token,
                node_name: "devbox".to_string(),
            },
            "fp",
        )
        .await
        .unwrap();
        ready_opencode(&bare).await;
        sqlx::query(
            "INSERT INTO providers (name, endpoint, default_model, models, credential_hint) VALUES ('openrouter', 'https://example.invalid', 'm1', '[\"m1\"]', '')",
        )
        .execute(&bare.pool)
        .await
        .unwrap();
        bare.create_session(SessionCreateRequest {
            agent: "opencode".to_string(),
            message: "你好".to_string(),
            provider: "openrouter".to_string(),
            ..Default::default()
        })
        .await
        .unwrap();
        let mut connection = bare.pool.acquire().await.unwrap();
        let payload: String = sqlx::query_scalar(
            "SELECT payload FROM node_commands WHERE kind = ?1 ORDER BY id DESC LIMIT 1",
        )
        .bind(COMMAND_START_SESSION)
        .fetch_one(&mut *connection)
        .await
        .unwrap();
        let payload: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(payload["fd_provider"]["credential"], "");
    }
}

/// Resumes a conversation by its Hub id or the agent session id recorded on
/// it; a resume without a row still forwards the request verbatim.
async fn find_session_for_resume(
    pool: &sqlx::SqlitePool,
    id: &str,
) -> Result<Option<crate::events::ChatSession>, AppError> {
    let rows = sqlx::query(
        "SELECT id, title, message, environment, agent, model_provider, model, tag, node, agent_session_id, bypass, status, created_at, updated_at FROM chat_sessions WHERE id = ?1 OR agent_session_id = ?1 LIMIT 1",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(crate::events::session_from_row).next())
}
