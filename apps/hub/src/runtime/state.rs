use crate::api::{AppError, OkResponse};
use crate::auth::{random_token, unix_seconds};
use crate::commands::enqueue_command;
use crate::crypto::CredentialCipher;
use crate::environments::EnvironmentState;
use crate::history::{notify, record_audit};
use crate::preview;
use crate::status::{
    COMMAND_DELIVERED, COMMAND_DONE, COMMAND_FAILED, COMMAND_PENDING, MERGE_CLEANING,
    MERGE_CREATING_PR, OUTCOME_FAILED, OUTCOME_OK, TASK_DONE, TASK_FAILED, TASK_REVIEW,
    TASK_RUNNING,
};
use acp::AgentProbe;
pub use protocol::{
    CommandResult, CommandResultRequest, HeartbeatRequest, HeartbeatResponse, JoinRequest,
    NodeCommand, COMMAND_RESUME_SESSION, COMMAND_START_SESSION,
};
use serde::{Deserialize, Serialize};
use sqlx::{SqliteConnection, SqlitePool};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

pub(crate) const OFFLINE_AFTER: Duration = Duration::from_secs(30);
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
    pub project_id: String,
    #[serde(default)]
    pub bypass: bool,
    #[serde(default)]
    pub environment: String,
    /// Optional working directory on the node; empty creates a per-session subdirectory.
    #[serde(default)]
    pub work_dir: String,
    /// Optional linked Git issue number in the selected project.
    #[serde(default)]
    pub issue_number: u64,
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

/// The HTTP shape for creating a session allows files to be uploaded first
/// and then bound by id when the session is created.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct SessionCreateApiRequest {
    #[serde(flatten)]
    pub session: SessionCreateRequest,
    #[serde(default)]
    pub attachments: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SessionResumeApiRequest {
    #[serde(flatten)]
    pub session: SessionResumeRequest,
    #[serde(default)]
    pub attachments: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct SwitchModelRequest {
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub provider: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct SwitchAgentRequest {
    #[serde(default)]
    pub agent: String,
    #[serde(default)]
    pub message: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct HandoffRequest {
    /// Empty means the new session has no project.
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub node: String,
    #[serde(default)]
    pub environment: String,
    #[serde(default)]
    pub message: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct MergeRequest {
    /// Empty uses the project's default merge strategy.
    #[serde(default)]
    pub strategy: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct CleanupRequest {
    #[serde(default)]
    pub confirm_force: bool,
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
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub arch: String,
    #[serde(default)]
    pub hostname: String,
    #[serde(default)]
    pub version: String,
}

/// Maximum number of node log lines returned when the caller does not ask.
pub const NODE_LOG_DEFAULT_LIMIT: usize = 200;
/// Upper bound for a single node log request.
pub const NODE_LOG_MAX_LIMIT: usize = 1000;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct NodeLogs {
    pub node: String,
    pub lines: Vec<String>,
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub has_more: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct NodeActivityItem {
    pub id: i64,
    pub kind: String,
    pub status: String,
    pub result: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct NodeActivity {
    pub node: String,
    pub items: Vec<NodeActivityItem>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct CreatedSession {
    pub session: crate::events::ChatSession,
    pub event: crate::events::SessionEvent,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct SessionOptions {
    pub agents: Vec<String>,
    pub environments: Vec<String>,
    pub providers: Vec<crate::objects::Provider>,
    pub projects: Vec<preview::ProjectChoice>,
    pub nodes: Vec<NodeProjection>,
    pub default_environment: String,
    pub last_choices: crate::objects::LastSessionChoices,
    pub preview: preview::SessionPlan,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ImportableSession {
    pub id: String,
    pub title: String,
    pub node: String,
    pub agent: String,
    pub environment: String,
    pub updated_at: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ImportSessionRequest {
    pub session_id: String,
    pub node: String,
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
    pub detail: String,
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
pub(super) struct NotificationRow {
    pub(super) id: i64,
    pub(super) kind: String,
    pub(super) title: String,
    pub(super) meta: String,
    pub(super) read: bool,
    pub(super) task_id: String,
    pub(super) context: Option<String>,
}

#[derive(sqlx::FromRow)]
pub(super) struct AuditRow {
    pub(super) id: i64,
    pub(super) object: String,
    pub(super) action: String,
    pub(super) source: String,
    pub(super) result: String,
    pub(super) detail: String,
    pub(super) at: i64,
}

/// Hub runtime state persisted in SQLite: admission tokens, nodes, the agent
/// registry, notifications and audit survive a Hub restart.
#[derive(Clone)]
pub struct RuntimeState {
    pub(super) pool: SqlitePool,
    pub(super) cipher: Option<CredentialCipher>,
    pub(super) registry_client: reqwest::Client,
    pub(super) registry_url: String,
    pub(super) tunnels: crate::workbench::TunnelHub,
    pub(super) attachments_dir: PathBuf,
}

impl RuntimeState {
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub fn tunnels(&self) -> &crate::workbench::TunnelHub {
        &self.tunnels
    }

    pub async fn node_name_for_fingerprint(
        &self,
        fingerprint: &str,
    ) -> Result<Option<String>, AppError> {
        let mut connection = self.pool.acquire().await?;
        node_name_for(&mut connection, fingerprint).await
    }

    pub fn from_pool(pool: SqlitePool) -> Self {
        Self {
            pool,
            cipher: None,
            registry_client: reqwest::Client::new(),
            registry_url: crate::registry::REGISTRY_URL.to_string(),
            tunnels: crate::workbench::TunnelHub::default(),
            attachments_dir: crate::auth::AppState::default_data_dir().join("attachments"),
        }
    }

    /// Overrides the local attachment directory, so tests never write into
    /// the working tree and deployments can keep files beside the database.
    #[cfg(test)]
    pub fn with_attachments_dir(mut self, dir: PathBuf) -> Self {
        self.attachments_dir = dir;
        self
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
    pub(super) async fn verified_tx(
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
            None => Err(AppError::InvalidRequest("unknown node".to_string())),
            Some(name) if name != node_name => {
                Err(AppError::InvalidRequest("node name mismatch".to_string()))
            }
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
            return Err(AppError::InvalidRequest(
                crate::environments::ENVIRONMENT_NOT_FOUND.to_string(),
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
            return Err(AppError::InvalidRequest("token not found".to_string()));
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
                return Err(AppError::InvalidRequest(NODE_NAME_TAKEN.to_string()));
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
                let reason = match known {
                    Some(environment) if environment.is_empty() => {
                        "token is not bound to an environment"
                    }
                    Some(_) => "token unavailable",
                    None => "invalid token",
                };
                return Err(AppError::InvalidRequest(reason.to_string()));
            };
            if node_named(&mut tx, &request.node_name).await?.is_some() {
                return Err(AppError::InvalidRequest(NODE_NAME_TAKEN.to_string()));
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
            record_audit(
                &mut tx,
                &request.node_name,
                "节点接入",
                "node",
                OUTCOME_OK,
                fingerprint,
            )
            .await?;
        }
        tx.commit().await?;
        tracing::info!(node = %request.node_name, fingerprint, "node joined");
        Ok(OkResponse { ok: true })
    }

    pub async fn heartbeat(
        &self,
        request: HeartbeatRequest,
        fingerprint: &str,
    ) -> Result<HeartbeatResponse, AppError> {
        let mut tx = self.pool.begin().await?;
        let previous_seen: Option<i64> =
            sqlx::query_scalar("SELECT last_seen FROM nodes WHERE fingerprint = ?1")
                .bind(fingerprint)
                .fetch_optional(&mut *tx)
                .await?;
        Self::verify_node(&mut tx, fingerprint, &request.node_name).await?;
        let now = unix_seconds();
        if previous_seen.is_some_and(|seen| !online(seen as u64, now as u64)) {
            tracing::info!(node = %request.node_name, "node is back online");
        }
        let tags_json = serde_json::to_string(&request.tags).map_err(crate::api::internal_error)?;
        sqlx::query(
            "UPDATE nodes SET tags = ?1, os = ?2, arch = ?3, hostname = ?4, version = ?5, log_tail = ?6 WHERE fingerprint = ?7",
        )
            .bind(tags_json)
            .bind(&request.os)
            .bind(&request.arch)
            .bind(&request.hostname)
            .bind(&request.version)
            .bind(&request.log_tail)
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
                crate::commands::decrypt_payload(&stored, self.cipher.as_ref())
                    .map(|payload| NodeCommand { id, kind, payload })
            })
            .collect::<Result<Vec<_>, AppError>>()?;
        if let Some(last) = commands.last() {
            tracing::info!(node = %request.node_name, count = commands.len(), "commands delivered");
            sqlx::query(
                &format!("UPDATE node_commands SET status = '{COMMAND_DELIVERED}', updated_at = ?1 WHERE node_name = ?2 AND status = '{COMMAND_PENDING}' AND id <= ?3"),
            )
            .bind(unix_seconds())
            .bind(&request.node_name)
            .bind(last.id)
            .execute(&mut *tx)
            .await?;
            for command in &commands {
                if command.kind != COMMAND_START_SESSION && command.kind != COMMAND_RESUME_SESSION {
                    continue;
                }
                let Ok(payload) = serde_json::from_str::<serde_json::Value>(&command.payload)
                else {
                    continue;
                };
                let Some(session_id) = payload
                    .get("session_id")
                    .and_then(serde_json::Value::as_str)
                    .filter(|id| !id.is_empty())
                else {
                    continue;
                };
                sqlx::query("UPDATE chat_sessions SET status = ?1, updated_at = ?2 WHERE id = ?3 AND status = ?4")
                    .bind(TASK_RUNNING)
                    .bind(unix_seconds())
                    .bind(session_id)
                    .bind(COMMAND_PENDING)
                    .execute(&mut *tx)
                    .await?;
                tracing::info!(session = %session_id, status = TASK_RUNNING, "session status changed");
            }
        }
        tx.commit().await?;
        Ok(HeartbeatResponse {
            ok: true,
            scan_epoch: scan_epoch as u64,
            commands,
            hub_version: env!("CARGO_PKG_VERSION").to_string(),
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
            if result.ok {
                tracing::info!(node = %request.node_name, command = result.id, kind = %kind, "command succeeded");
            } else {
                tracing::warn!(node = %request.node_name, command = result.id, kind = %kind, detail = %result.detail, "command failed");
            }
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
            Self::link_agent_session(&mut tx, &kind, &payload, result).await?;
            Self::apply_command_result(
                &mut tx,
                &kind,
                &payload,
                result,
                &request.node_name,
                self.cipher.as_ref(),
            )
            .await?;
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
                result.fd_work_dir.as_deref().unwrap_or(""),
            )
            .await?;
        }
        tx.commit().await?;
        if let Err(error) = self.process_git_transitions_once().await {
            tracing::warn!(%error, "git transition processing failed");
        }
        Ok(OkResponse { ok: true })
    }

    /// A command result is the only place where the Hub learns whether an
    /// action it queued actually happened, so the visible state is updated here
    /// and never optimistically when the command is queued.
    /// A command for an unknown node would sit in the queue forever, so the
    /// request fails up front instead of reporting success.
    pub(super) async fn require_node(
        connection: &mut SqliteConnection,
        node_name: &str,
    ) -> Result<(), AppError> {
        let known: Option<String> = sqlx::query_scalar("SELECT name FROM nodes WHERE name = ?1")
            .bind(node_name)
            .fetch_optional(&mut *connection)
            .await?;
        match known {
            Some(_) => Ok(()),
            None => Err(AppError::InvalidRequest("node not found".to_string())),
        }
    }

    /// Links the ACP session id to the Hub chat session before any event or
    /// permission report can arrive. The id travels in `fd_agent_session_id`
    /// on the command result; the detail text is only a fallback for older
    /// nodes that report `会话 {title} 已启动：{agent_session}`.
    async fn link_agent_session(
        connection: &mut SqliteConnection,
        kind: &str,
        payload: &str,
        result: &CommandResult,
    ) -> Result<(), AppError> {
        if !result.ok
            || (kind != COMMAND_START_SESSION
                && kind != COMMAND_RESUME_SESSION
                && kind != protocol::COMMAND_SWITCH_MODEL
                && kind != protocol::COMMAND_SWITCH_AGENT)
        {
            return Ok(());
        }
        let payload_json: serde_json::Value =
            serde_json::from_str(payload).map_err(crate::api::internal_error)?;
        let id = payload_json
            .get("session_id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        let agent_session = result
            .fd_agent_session_id
            .clone()
            .filter(|value| !value.trim().is_empty())
            .or_else(|| {
                if kind == COMMAND_START_SESSION {
                    result
                        .detail
                        .rsplit_once('：')
                        .map(|(_, tail)| tail.trim().to_string())
                        .filter(|value| !value.is_empty())
                } else {
                    None
                }
            });
        let Some(agent_session) = agent_session else {
            return Ok(());
        };
        if id.is_empty() {
            return Ok(());
        }
        let overwrite = kind == protocol::COMMAND_SWITCH_AGENT;
        let sql = if overwrite {
            "UPDATE chat_sessions SET agent_session_id = ?1, work_dir = COALESCE(?3, work_dir), updated_at = ?4 WHERE id = ?2"
        } else {
            "UPDATE chat_sessions SET agent_session_id = CASE WHEN agent_session_id = '' THEN ?1 ELSE agent_session_id END, work_dir = COALESCE(?3, work_dir), updated_at = ?4 WHERE id = ?2"
        };
        sqlx::query(sql)
            .bind(&agent_session)
            .bind(id)
            .bind(&result.fd_work_dir)
            .bind(unix_seconds())
            .execute(&mut *connection)
            .await?;
        Ok(())
    }

    async fn apply_command_result(
        connection: &mut SqliteConnection,
        kind: &str,
        payload: &str,
        result: &CommandResult,
        node_name: &str,
        cipher: Option<&CredentialCipher>,
    ) -> Result<(), AppError> {
        let payload_json: serde_json::Value =
            serde_json::from_str(payload).map_err(crate::api::internal_error)?;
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
            let hub_id = text("session_id");
            let current: Option<String> =
                sqlx::query_scalar("SELECT status FROM chat_sessions WHERE id = ?1")
                    .bind(&hub_id)
                    .fetch_optional(&mut *connection)
                    .await?;
            let pending: i64 = sqlx::query_scalar(
                "SELECT COUNT(*) FROM permission_requests WHERE session_id = ?1 AND status = '待批准'",
            )
            .bind(&hub_id)
            .fetch_one(&mut *connection)
            .await?;
            let status = if !result.ok {
                TASK_FAILED
            } else if pending > 0 {
                crate::permissions::SESSION_PENDING_DECISION
            } else if current.as_deref() == Some(TASK_FAILED) {
                TASK_FAILED
            } else {
                TASK_REVIEW
            };
            sqlx::query(
                "UPDATE chat_sessions SET status = ?1, updated_at = ?2, work_dir = COALESCE(NULLIF(?4, ''), work_dir), base_commit = COALESCE(NULLIF(base_commit, ''), ?5), fd_work_branch = COALESCE(NULLIF(fd_work_branch, ''), ?6), fd_node_id = COALESCE(NULLIF(fd_node_id, ''), ?7) WHERE id = ?3",
            )
            .bind(status)
            .bind(unix_seconds())
            .bind(&hub_id)
            .bind(result.fd_work_dir.clone().unwrap_or_default())
            .bind(result.fd_base_commit.clone().unwrap_or_default())
            .bind(result.fd_work_branch.clone().unwrap_or_default())
            .bind(node_name)
            .execute(&mut *connection)
            .await?;
            tracing::info!(session = %hub_id, status, "session status changed");
            notify(
                connection,
                status,
                &format!(
                    "会话 {} {verb}",
                    text(if started { "title" } else { "session_id" })
                ),
                &result.detail,
                &hub_id,
                None,
            )
            .await?;
        } else if kind == protocol::COMMAND_SWITCH_MODEL {
            let hub_id = text("session_id");
            if !hub_id.is_empty() {
                let now = unix_seconds();
                if result.ok {
                    let model = text("fd_model");
                    let provider = payload_json
                        .get("fd_provider")
                        .and_then(|provider| provider.get("name"))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    sqlx::query(
                        "UPDATE chat_sessions SET model = ?1, model_provider = ?2, fd_switch_state = '', updated_at = ?3 WHERE id = ?4",
                    )
                    .bind(&model)
                    .bind(&provider)
                    .bind(now)
                    .bind(&hub_id)
                    .execute(&mut *connection)
                    .await?;
                    let detail = if provider.is_empty() {
                        format!("已切换模型：{model}")
                    } else {
                        format!("已切换模型：{provider} / {model}")
                    };
                    crate::events::insert_event_full(
                        &mut *connection,
                        &hub_id,
                        "tool",
                        &detail,
                        "fd.model",
                        "",
                    )
                    .await?;
                } else {
                    sqlx::query(
                        "UPDATE chat_sessions SET status = ?1, fd_switch_state = '', updated_at = ?2 WHERE id = ?3",
                    )
                    .bind(TASK_FAILED)
                    .bind(now)
                    .bind(&hub_id)
                    .execute(&mut *connection)
                    .await?;
                    tracing::warn!(session = %hub_id, status = TASK_FAILED, "session status changed");
                    crate::events::insert_event_full(
                        &mut *connection,
                        &hub_id,
                        "error",
                        &result.detail,
                        "fd.model",
                        "",
                    )
                    .await?;
                }
            }
        } else if kind == protocol::COMMAND_SWITCH_AGENT {
            let hub_id = text("session_id");
            if !hub_id.is_empty() {
                let now = unix_seconds();
                if result.ok {
                    let agent = text("agent");
                    sqlx::query(
                        "UPDATE chat_sessions SET agent = ?1, fd_switch_state = '', fd_flow = '', fd_step_current = '', fd_step_done = 0, fd_step_total = 0, updated_at = ?2 WHERE id = ?3",
                    )
                    .bind(&agent)
                    .bind(now)
                    .bind(&hub_id)
                    .execute(&mut *connection)
                    .await?;
                    sqlx::query("DELETE FROM session_steps WHERE session_id = ?1")
                        .bind(&hub_id)
                        .execute(&mut *connection)
                        .await?;
                    crate::events::insert_event_full(
                        &mut *connection,
                        &hub_id,
                        "tool",
                        &format!("已切换 agent：{agent}"),
                        "fd.agent",
                        "",
                    )
                    .await?;
                } else {
                    sqlx::query(
                        "UPDATE chat_sessions SET status = ?1, fd_switch_state = '', updated_at = ?2 WHERE id = ?3",
                    )
                    .bind(TASK_FAILED)
                    .bind(now)
                    .bind(&hub_id)
                    .execute(&mut *connection)
                    .await?;
                    tracing::warn!(session = %hub_id, status = TASK_FAILED, "session status changed");
                    crate::events::insert_event_full(
                        &mut *connection,
                        &hub_id,
                        "error",
                        &result.detail,
                        "fd.agent",
                        "",
                    )
                    .await?;
                }
            }
        } else if kind == protocol::COMMAND_GIT_SYNC {
            let hub_id = text("session_id");
            if !hub_id.is_empty() {
                if result.ok {
                    crate::events::insert_event_full(
                        &mut *connection,
                        &hub_id,
                        "tool",
                        &result.detail,
                        "fd.git",
                        "",
                    )
                    .await?;
                } else {
                    crate::events::insert_event_full(
                        &mut *connection,
                        &hub_id,
                        "error",
                        &result.detail,
                        "fd.git",
                        "",
                    )
                    .await?;
                    sqlx::query(
                        "UPDATE chat_sessions SET status = ?1, updated_at = ?2 WHERE id = ?3",
                    )
                    .bind(TASK_FAILED)
                    .bind(unix_seconds())
                    .bind(&hub_id)
                    .execute(&mut *connection)
                    .await?;
                    tracing::warn!(session = %hub_id, status = TASK_FAILED, "session status changed");
                }
            }
        } else if kind == protocol::COMMAND_GIT_PUSH_BRANCH {
            let hub_id = text("session_id");
            if !hub_id.is_empty() {
                if result.ok {
                    crate::events::insert_event_full(
                        &mut *connection,
                        &hub_id,
                        "tool",
                        "分支已推送，正在创建 PR/MR…",
                        "fd.merge",
                        "",
                    )
                    .await?;
                    sqlx::query(
                        "UPDATE chat_sessions SET fd_merge_state = ?1, updated_at = ?2 WHERE id = ?3",
                    )
                    .bind(MERGE_CREATING_PR)
                    .bind(unix_seconds())
                    .bind(&hub_id)
                    .execute(&mut *connection)
                    .await?;
                } else {
                    crate::events::insert_event_full(
                        &mut *connection,
                        &hub_id,
                        "error",
                        &format!("推送分支失败：{}", result.detail),
                        "fd.merge",
                        "",
                    )
                    .await?;
                    sqlx::query(
                        "UPDATE chat_sessions SET status = ?1, fd_merge_state = '', updated_at = ?2 WHERE id = ?3",
                    )
                    .bind(TASK_FAILED)
                    .bind(unix_seconds())
                    .bind(&hub_id)
                    .execute(&mut *connection)
                    .await?;
                    tracing::warn!(session = %hub_id, status = TASK_FAILED, "session status changed");
                }
            }
        } else if kind == protocol::COMMAND_GIT_LOCAL_MERGE {
            let hub_id = text("session_id");
            if !hub_id.is_empty() {
                if result.ok {
                    sqlx::query(
                        "UPDATE chat_sessions SET status = ?1, fd_merge_state = ?2, updated_at = ?3 WHERE id = ?4",
                    )
                    .bind(TASK_DONE)
                    .bind(MERGE_CLEANING)
                    .bind(unix_seconds())
                    .bind(&hub_id)
                    .execute(&mut *connection)
                    .await?;
                    tracing::info!(session = %hub_id, status = TASK_DONE, "session status changed");
                    crate::events::insert_event_full(
                        &mut *connection,
                        &hub_id,
                        "tool",
                        &result.detail,
                        "fd.merge",
                        "",
                    )
                    .await?;
                    let mut cleanup: protocol::GitCommandPayload =
                        serde_json::from_str(payload).map_err(crate::api::internal_error)?;
                    cleanup.fd_force_cleanup = false;
                    let serialized =
                        serde_json::to_string(&cleanup).map_err(crate::api::internal_error)?;
                    enqueue_command(
                        connection,
                        node_name,
                        protocol::COMMAND_WORKTREE_CLEANUP,
                        &serialized,
                        cipher,
                    )
                    .await?;
                } else {
                    crate::events::insert_event_full(
                        &mut *connection,
                        &hub_id,
                        "error",
                        &format!(
                            "本地合入失败：{}；可在会话里让 agent 处理冲突或同步主分支后重试",
                            result.detail
                        ),
                        "fd.merge",
                        "",
                    )
                    .await?;
                    sqlx::query(
                        "UPDATE chat_sessions SET status = ?1, fd_merge_state = '', updated_at = ?2 WHERE id = ?3",
                    )
                    .bind(TASK_FAILED)
                    .bind(unix_seconds())
                    .bind(&hub_id)
                    .execute(&mut *connection)
                    .await?;
                    tracing::warn!(session = %hub_id, status = TASK_FAILED, "session status changed");
                }
            }
        } else if kind == protocol::COMMAND_WORKTREE_CLEANUP {
            let hub_id = text("session_id");
            if !hub_id.is_empty() {
                if result.ok && result.detail.starts_with("kept:") {
                    crate::events::insert_event_full(
                        &mut *connection,
                        &hub_id,
                        "warn",
                        &result.detail,
                        "fd.worktree",
                        "",
                    )
                    .await?;
                } else if result.ok {
                    crate::events::insert_event_full(
                        &mut *connection,
                        &hub_id,
                        "tool",
                        &result.detail,
                        "fd.worktree",
                        "",
                    )
                    .await?;
                } else {
                    crate::events::insert_event_full(
                        &mut *connection,
                        &hub_id,
                        "error",
                        &format!("清理工作目录失败：{}", result.detail),
                        "fd.worktree",
                        "",
                    )
                    .await?;
                }
                sqlx::query(
                    "UPDATE chat_sessions SET fd_merge_state = '', updated_at = ?1 WHERE id = ?2",
                )
                .bind(unix_seconds())
                .bind(&hub_id)
                .execute(&mut *connection)
                .await?;
            }
        } else if kind == protocol::COMMAND_SESSION_CLEANUP {
            // The session row was already deleted before the cleanup command
            // was queued, so there is no projection left to update.
        } else if !result.ok {
            let hub_id = text("session_id");
            if !hub_id.is_empty() {
                sqlx::query(
                    "UPDATE chat_sessions SET status = ?1, updated_at = ?2 WHERE id = ?3 AND status = ?4",
                )
                .bind(TASK_FAILED)
                .bind(unix_seconds())
                .bind(&hub_id)
                .bind(crate::status::TASK_RUNNING)
                .execute(&mut *connection)
                .await?;
                tracing::warn!(session = %hub_id, status = TASK_FAILED, "session status changed");
            }
        }
        Ok(())
    }

    pub async fn report_events(
        &self,
        request: protocol::SessionEventReport,
        fingerprint: &str,
    ) -> Result<OkResponse, AppError> {
        let mut tx = self.verified_tx(fingerprint, &request.node_name).await?;
        let explicit = request.events.iter().find_map(|event| {
            let id = event.fd_chat_session_id.trim();
            (!id.is_empty()).then(|| id.to_string())
        });
        let mut session = None;
        if let Some(hub_id) = explicit {
            session = sqlx::query_scalar::<_, String>(
                "SELECT id FROM chat_sessions WHERE id = ?1 AND node = ?2",
            )
            .bind(hub_id)
            .bind(&request.node_name)
            .fetch_optional(&mut *tx)
            .await?;
        }
        if session.is_none() {
            session = crate::events::find_session_by_agent_id(&mut tx, &request.session_id).await?;
        }
        let Some(session_id) = session else {
            return Err(AppError::InvalidRequest(
                "agent session is not linked to a chat session".to_string(),
            ));
        };
        let mut failed = false;
        for event in &request.events {
            if event.kind == "error" {
                failed = true;
            }
            if event.tool_name == "fd.workdir" {
                if let Ok(detail) = serde_json::from_str::<serde_json::Value>(&event.tool_detail) {
                    let text = |key: &str| {
                        detail
                            .get(key)
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or_default()
                            .to_string()
                    };
                    sqlx::query(
                        "UPDATE chat_sessions SET work_dir = COALESCE(NULLIF(?2, ''), work_dir), base_commit = COALESCE(NULLIF(base_commit, ''), ?3), fd_work_branch = COALESCE(NULLIF(?4, ''), fd_work_branch) WHERE id = ?1",
                    )
                    .bind(&session_id)
                    .bind(text("work_dir"))
                    .bind(text("base_commit"))
                    .bind(text("work_branch"))
                    .execute(&mut *tx)
                    .await?;
                }
            }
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
        if failed {
            tracing::warn!(session = %session_id, node = %request.node_name, "session reported an error");
            sqlx::query("UPDATE chat_sessions SET status = ?1, updated_at = ?2 WHERE id = ?3")
                .bind(TASK_FAILED)
                .bind(unix_seconds())
                .bind(&session_id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(OkResponse { ok: true })
    }
}

pub(crate) fn online(last_seen: u64, now: u64) -> bool {
    // Saturating subtraction keeps a future timestamp (clock skew) online.
    now.saturating_sub(last_seen) < OFFLINE_AFTER.as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::enqueue_command;
    use crate::history::{MAX_AUDIT, MAX_NOTIFICATIONS};
    use acp::{RegistryEntry, SessionSummary};
    use protocol::{AgentReportRequest, SessionReportRequest, NOTICE_PROBE, PROBE_READY};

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
            fd_bin: String::new(),
            fd_args: Vec::new(),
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
            os: "linux".to_string(),
            arch: "x86_64".to_string(),
            hostname: "devbox".to_string(),
            version: "0.1.15".to_string(),
            log_tail: String::new(),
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
        sqlx::query("UPDATE nodes SET last_seen = 0")
            .execute(&state.pool)
            .await
            .unwrap();
        let response = state.heartbeat(heartbeat("devbox"), "fp").await.unwrap();
        assert!(response.ok);
        let nodes = state.nodes().await.unwrap();
        assert_eq!(nodes[0].os, "linux");
        assert_eq!(nodes[0].arch, "x86_64");
        assert_eq!(nodes[0].hostname, "devbox");
        assert_eq!(nodes[0].version, "0.1.15");
    }

    #[tokio::test]
    async fn node_logs_paginate_and_reject_unknown_nodes() {
        let state = joined().await;
        let mut beat = heartbeat("devbox");
        beat.log_tail = "l1\nl2\nl3\nl4\nl5".to_string();
        state.heartbeat(beat, "fp").await.unwrap();

        let logs = state.node_logs("devbox", 0, 2).await.unwrap();
        assert_eq!(logs.lines, vec!["l4", "l5"]);
        assert_eq!(logs.total, 5);
        assert!(logs.has_more);

        let logs = state.node_logs("devbox", 4, 0).await.unwrap();
        assert_eq!(logs.lines, vec!["l1"]);
        assert_eq!(logs.limit, NODE_LOG_DEFAULT_LIMIT);
        assert!(!logs.has_more);

        let logs = state.node_logs("devbox", 0, 5000).await.unwrap();
        assert_eq!(logs.limit, NODE_LOG_MAX_LIMIT);
        assert_eq!(logs.lines.len(), 5);

        let error = state.node_logs("missing", 0, 0).await.unwrap_err();
        assert_eq!(error.to_string(), "node not found");
    }

    #[tokio::test]
    async fn node_activity_lists_commands_and_rejects_unknown_nodes() {
        let state = joined().await;
        sqlx::query(
            "INSERT INTO node_commands (node_name, kind, payload, status, result, created_at, updated_at) VALUES ('devbox', 'git_sync', '', '失败', 'fetch failed', 1, 2)",
        )
        .execute(&state.pool)
        .await
        .unwrap();
        let activity = state.node_activity("devbox").await.unwrap();
        assert_eq!(activity.node, "devbox");
        assert_eq!(activity.items.len(), 1);
        assert_eq!(activity.items[0].kind, "git_sync");
        assert_eq!(activity.items[0].status, "失败");
        assert_eq!(activity.items[0].result, "fetch failed");
        let route = crate::runtime::node_activity(
            axum::extract::State(state.clone()),
            axum::extract::Path("devbox".to_string()),
        )
        .await
        .unwrap();
        assert_eq!(route.0.items.len(), 1);
        let error = state.node_activity("missing").await.unwrap_err();
        assert_eq!(error.to_string(), "node not found");
    }

    /// A joined node plus one environment: the starting point for the command
    /// delivery tests below.
    pub(super) async fn joined_with_environment() -> RuntimeState {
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
                    fd_agent_session_id: None,
                    fd_work_dir: None,
                    fd_base_commit: None,
                    fd_work_branch: None,
                },
                CommandResult {
                    id: delivered.commands[0].id,
                    ok: true,
                    detail: "applied".to_string(),
                    fd_agent_session_id: None,
                    fd_work_dir: None,
                    fd_base_commit: None,
                    fd_work_branch: None,
                },
                CommandResult {
                    id: delivered.commands[1].id,
                    ok: false,
                    detail: "unknown".to_string(),
                    fd_agent_session_id: None,
                    fd_work_dir: None,
                    fd_base_commit: None,
                    fd_work_branch: None,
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
                fd_agent_session_id: None,
                fd_work_dir: None,
                fd_base_commit: None,
                fd_work_branch: None,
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
                    fd_agent_session_id: None,
                    fd_work_dir: None,
                    fd_base_commit: None,
                    fd_work_branch: None,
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
                    fd_agent_session_id: None,
                    fd_work_dir: None,
                    fd_base_commit: None,
                    fd_work_branch: None,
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
        let sessions = state.sessions(false).await.unwrap();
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
            record_audit(&mut tx, "o", "a", "页面", "成功", "detail")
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
            assert!(
                resolved.is_ok(),
                "offered agent {agent} failed: {resolved:?}"
            );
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
        assert!(state.sessions(false).await.unwrap().is_empty());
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
                project_id: String::new(),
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
        assert_eq!(payload["fd_skills"][0]["name"], "foundry");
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
            "会话不存在"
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
                fd_agent_session_id: Some("agent-s1".to_string()),
                fd_work_dir: None,
                fd_base_commit: None,
                fd_work_branch: None,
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
                            fd_chat_session_id: String::new(),
                            kind: "agent".to_string(),
                            body: "回复".to_string(),
                            tool_name: String::new(),
                            tool_detail: String::new(),
                        },
                        protocol::SessionEventInput {
                            fd_chat_session_id: String::new(),
                            kind: "tool".to_string(),
                            body: "读取文件".to_string(),
                            tool_name: "读取文件".to_string(),
                            tool_detail: "in_progress".to_string(),
                        },
                        protocol::SessionEventInput {
                            fd_chat_session_id: String::new(),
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
            "INSERT INTO projects (id, name, environments, defaults, created_at, updated_at) VALUES ('docs', 'Docs', '[\"主环境\"]', '{\"text\":\"docs 默认做法\"}', 1, 1)",
        )
        .execute(&state.pool)
        .await
        .unwrap();
        let created = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "看一下".to_string(),
                provider: "openrouter".to_string(),
                project_id: "docs".to_string(),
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
        assert!(
            !payload.contains("sk-secret"),
            "node_commands must not store plaintext credentials"
        );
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
        assert!(
            !resumed.contains("sk-secret"),
            "node_commands must not store plaintext credentials"
        );
        let resumed: serde_json::Value = serde_json::from_str(
            &crate::commands::decrypt_payload(&resumed, Some(&cipher)).unwrap(),
        )
        .unwrap();
        assert_eq!(resumed["fd_provider"]["credential"], "sk-secret");
        assert_eq!(resumed["fd_skills"][0]["name"], "review");
        assert_eq!(resumed["fd_model"], "m1");
        drop(connection);
        let options = state
            .session_options(preview::SessionInput::default())
            .await
            .unwrap();
        assert_eq!(options.projects.len(), 1);
        assert_eq!(options.projects[0].name, "Docs");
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

#[cfg(test)]
mod coverage_edges {
    use super::tests::{
        heartbeat, joined, joined_with_environment, ready_opencode, report, set_default_environment,
    };
    use super::*;
    use crate::commands::enqueue_command;

    #[tokio::test]
    async fn heartbeat_surfaces_a_payload_that_cannot_be_decrypted() {
        let state = joined().await;
        let mut connection = state.pool.acquire().await.unwrap();
        enqueue_command(
            &mut connection,
            "devbox",
            "自定义命令",
            "v1:sealed-without-cipher",
            None,
        )
        .await
        .unwrap();
        drop(connection);
        let error = state
            .heartbeat(heartbeat("devbox"), "fp")
            .await
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("credential cipher is not configured"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn legacy_start_detail_links_the_agent_session_id() {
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
                detail: "会话 新会话 已启动：agent-legacy".to_string(),
                fd_agent_session_id: None,
                fd_work_dir: None,
                fd_base_commit: None,
                fd_work_branch: None,
            }],
        )
        .await;
        let linked: String =
            sqlx::query_scalar("SELECT agent_session_id FROM chat_sessions WHERE id = ?1")
                .bind(&created.session.id)
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(linked, "agent-legacy");
    }

    #[tokio::test]
    async fn start_result_without_session_id_links_nothing() {
        let state = joined().await;
        let mut connection = state.pool.acquire().await.unwrap();
        enqueue_command(&mut connection, "devbox", COMMAND_START_SESSION, "{}", None)
            .await
            .unwrap();
        drop(connection);
        let delivered = state.heartbeat(heartbeat("devbox"), "fp").await.unwrap();
        report(
            &state,
            vec![CommandResult {
                id: delivered.commands[0].id,
                ok: true,
                detail: String::new(),
                fd_agent_session_id: Some("agent-x".to_string()),
                fd_work_dir: None,
                fd_base_commit: None,
                fd_work_branch: None,
            }],
        )
        .await;
        let statuses: Vec<String> = sqlx::query_scalar("SELECT status FROM node_commands")
            .fetch_all(&state.pool)
            .await
            .unwrap();
        assert_eq!(statuses, vec![COMMAND_DONE.to_string()]);
    }

    #[tokio::test]
    async fn failed_non_session_command_marks_its_running_session_failed() {
        let state = joined().await;
        sqlx::query(
            "INSERT INTO chat_sessions (id, title, environment, status, created_at, updated_at) VALUES ('s1', '会话', '准入环境', ?1, 1, 1)",
        )
        .bind(crate::status::TASK_RUNNING)
        .execute(&state.pool)
        .await
        .unwrap();
        let mut connection = state.pool.acquire().await.unwrap();
        enqueue_command(
            &mut connection,
            "devbox",
            "自定义命令",
            r#"{"session_id":"s1"}"#,
            None,
        )
        .await
        .unwrap();
        drop(connection);
        let delivered = state.heartbeat(heartbeat("devbox"), "fp").await.unwrap();
        report(
            &state,
            vec![CommandResult {
                id: delivered.commands[0].id,
                ok: false,
                detail: "命令失败".to_string(),
                fd_agent_session_id: None,
                fd_work_dir: None,
                fd_base_commit: None,
                fd_work_branch: None,
            }],
        )
        .await;
        let status: String = sqlx::query_scalar("SELECT status FROM chat_sessions WHERE id = 's1'")
            .fetch_one(&state.pool)
            .await
            .unwrap();
        assert_eq!(status, TASK_FAILED);
    }

    #[tokio::test]
    async fn events_can_name_their_chat_session_explicitly() {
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
        state
            .report_events(
                protocol::SessionEventReport {
                    node_name: "devbox".to_string(),
                    session_id: "agent-unknown".to_string(),
                    events: vec![protocol::SessionEventInput {
                        fd_chat_session_id: created.session.id.clone(),
                        kind: "agent".to_string(),
                        body: "直接指向会话".to_string(),
                        tool_name: String::new(),
                        tool_detail: String::new(),
                    }],
                },
                "fp",
            )
            .await
            .unwrap();
        let events = state.session_events(&created.session.id).await.unwrap();
        assert!(events.iter().any(|event| event.body == "直接指向会话"));
    }

    #[tokio::test]
    async fn importable_sessions_use_ids_as_titles_and_sort_newest_first() {
        let state = joined().await;
        sqlx::query("UPDATE nodes SET sessions = ?1 WHERE name = 'devbox'")
            .bind(
                serde_json::json!([
                    {"id":"old","title":"","cwd":"","fd_updated_at":100},
                    {"id":"tie-a","title":"A","cwd":"","fd_updated_at":200},
                    {"id":"tie-b","title":"B","cwd":"","fd_updated_at":200},
                    {"id":"new","title":"新","cwd":"","fd_updated_at":300}
                ])
                .to_string(),
            )
            .execute(&state.pool)
            .await
            .unwrap();
        let listed = state.importable_sessions().await.unwrap();
        let ids: Vec<&str> = listed.iter().map(|item| item.id.as_str()).collect();
        assert_eq!(ids, vec!["new", "tie-a", "tie-b", "old"]);
        let old = listed.iter().find(|item| item.id == "old").unwrap();
        assert_eq!(old.title, "old");
    }

    #[tokio::test]
    async fn import_session_reports_unknown_node_and_uses_id_as_title() {
        let state = joined().await;
        let missing = state
            .import_session(ImportSessionRequest {
                session_id: "s1".to_string(),
                node: "nope".to_string(),
            })
            .await
            .unwrap_err()
            .to_string();
        assert_eq!(missing, "节点 nope 不存在");
        sqlx::query("UPDATE nodes SET sessions = ?1 WHERE name = 'devbox'")
            .bind(
                serde_json::json!([{"id":"untitled","title":"","cwd":"/work/untitled"}])
                    .to_string(),
            )
            .execute(&state.pool)
            .await
            .unwrap();
        let imported = state
            .import_session(ImportSessionRequest {
                session_id: "untitled".to_string(),
                node: "devbox".to_string(),
            })
            .await
            .unwrap();
        assert_eq!(imported.title, "untitled");
        assert_eq!(imported.work_dir, "/work/untitled");
    }

    #[tokio::test]
    async fn start_payload_lists_only_granted_sensitive_mcp_resources() {
        let state = joined().await;
        ready_opencode(&state).await;
        sqlx::query(
            "INSERT INTO resources (environment, id, name, address, mcp, mode, fd_sensitive, fd_session_grants, fd_kind, fd_username, fd_credential_enc, fd_credential_hint) VALUES ('准入环境', 1, 'public-mcp', 'npx public', 1, '只读', 0, '', '', '', '', '')",
        )
        .execute(&state.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO resources (environment, id, name, address, mcp, mode, fd_sensitive, fd_session_grants, fd_kind, fd_username, fd_credential_enc, fd_credential_hint) VALUES ('准入环境', 2, 'sensitive-mcp', 'npx secret', 1, '只读', 1, '', '', '', '', '')",
        )
        .execute(&state.pool)
        .await
        .unwrap();
        let created = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "你好".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        let mut connection = state.pool.acquire().await.unwrap();
        let payload: String = sqlx::query_scalar(
            "SELECT payload FROM node_commands WHERE kind = ?1 ORDER BY id DESC LIMIT 1",
        )
        .bind(COMMAND_START_SESSION)
        .fetch_one(&mut *connection)
        .await
        .unwrap();
        let payload: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(payload["fd_mcp_servers"][0]["name"], "public-mcp");
        assert_eq!(payload["fd_mcp_servers"][0]["command"], "npx public");
        assert_eq!(payload["fd_mcp_servers"].as_array().unwrap().len(), 1);
        drop(connection);
        sqlx::query("UPDATE resources SET fd_session_grants = ?1 WHERE id = 2")
            .bind(&created.session.id)
            .execute(&state.pool)
            .await
            .unwrap();
        state
            .resume_session(SessionResumeRequest {
                session_id: created.session.id.clone(),
                fd_node: "devbox".to_string(),
                fd_agent: "opencode".to_string(),
                fd_message: String::new(),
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
        let resumed: serde_json::Value = serde_json::from_str(&resumed).unwrap();
        let names: Vec<&str> = resumed["fd_mcp_servers"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|server| server["name"].as_str())
            .collect();
        assert_eq!(names, vec!["public-mcp", "sensitive-mcp"]);
    }

    #[tokio::test]
    async fn resume_with_a_linked_session_carries_the_agent_session_id() {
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
        sqlx::query("UPDATE chat_sessions SET agent_session_id = 'agent-linked' WHERE id = ?1")
            .bind(&created.session.id)
            .execute(&state.pool)
            .await
            .unwrap();
        state
            .resume_session(SessionResumeRequest {
                session_id: created.session.id.clone(),
                fd_node: "devbox".to_string(),
                fd_agent: "opencode".to_string(),
                fd_message: "sk-secret-123".to_string(),
            })
            .await
            .unwrap();
        let mut connection = state.pool.acquire().await.unwrap();
        let payload: String = sqlx::query_scalar(
            "SELECT payload FROM node_commands WHERE kind = ?1 ORDER BY id DESC LIMIT 1",
        )
        .bind(COMMAND_RESUME_SESSION)
        .fetch_one(&mut *connection)
        .await
        .unwrap();
        let payload: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(payload["fd_agent_session_id"], "agent-linked");
        let detail: String = sqlx::query_scalar(
            "SELECT detail FROM audit WHERE action = 'session/resume' ORDER BY id DESC LIMIT 1",
        )
        .fetch_one(&mut *connection)
        .await
        .unwrap();
        assert!(detail.contains("消息长度=13"), "{detail}");
        assert!(!detail.contains("sk-secret-123"), "{detail}");
    }

    #[tokio::test]
    async fn malformed_session_command_payload_is_skipped_during_heartbeat() {
        let state = joined_with_environment().await;
        let mut connection = state.pool.acquire().await.unwrap();
        enqueue_command(
            &mut connection,
            "devbox",
            COMMAND_START_SESSION,
            "not-json",
            None,
        )
        .await
        .unwrap();
        drop(connection);
        let delivered = state.heartbeat(heartbeat("devbox"), "fp").await.unwrap();
        assert_eq!(delivered.commands.len(), 1);
        assert_eq!(delivered.commands[0].payload, "not-json");
    }

    #[tokio::test]
    async fn nodes_projection_reports_a_running_session() {
        let state = joined_with_environment().await;
        set_default_environment(&state, "准入环境").await;
        ready_opencode(&state).await;
        let created = state
            .create_session(SessionCreateRequest {
                title: "运行中".to_string(),
                node: "devbox".to_string(),
                agent: "opencode".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        sqlx::query("UPDATE chat_sessions SET status = ?1 WHERE id = ?2")
            .bind(crate::status::TASK_RUNNING)
            .bind(&created.session.id)
            .execute(&state.pool)
            .await
            .unwrap();
        let nodes = state.nodes().await.unwrap();
        let short: String = created.session.id.chars().take(4).collect();
        assert_eq!(nodes[0].current, format!("#{short} 运行中"));
    }

    #[tokio::test]
    async fn resume_uses_stored_node_and_agent_when_request_fields_are_empty() {
        let state = joined_with_environment().await;
        set_default_environment(&state, "准入环境").await;
        ready_opencode(&state).await;
        let created = state
            .create_session(SessionCreateRequest {
                title: "继续".to_string(),
                node: "devbox".to_string(),
                agent: "opencode".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        state
            .resume_session(SessionResumeRequest {
                session_id: created.session.id.clone(),
                fd_node: String::new(),
                fd_agent: String::new(),
                fd_message: "继续".to_string(),
            })
            .await
            .unwrap();
        let mut connection = state.pool.acquire().await.unwrap();
        let node: String = sqlx::query_scalar(
            "SELECT node_name FROM node_commands WHERE kind = ?1 ORDER BY id DESC LIMIT 1",
        )
        .bind(COMMAND_RESUME_SESSION)
        .fetch_one(&mut *connection)
        .await
        .unwrap();
        assert_eq!(node, "devbox");
        let payload: String = sqlx::query_scalar(
            "SELECT payload FROM node_commands WHERE kind = ?1 ORDER BY id DESC LIMIT 1",
        )
        .bind(COMMAND_RESUME_SESSION)
        .fetch_one(&mut *connection)
        .await
        .unwrap();
        let payload: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(payload["agent"], "opencode");
    }

    #[tokio::test]
    async fn git_task_prefills_branch_and_persists_locked_workspace() {
        let state = joined_with_environment().await;
        let cipher = crate::crypto::CredentialCipher::new(&[9u8; 32]).unwrap();
        let state = state.with_cipher(cipher.clone());
        ready_opencode(&state).await;
        set_default_environment(&state, "准入环境").await;
        let sealed = cipher.encrypt("git-secret").unwrap();
        sqlx::query(
            "INSERT INTO git_platforms (id, name, kind, base_url, credential_enc, credential_hint, clone_protocol, created_at, updated_at) VALUES ('gh', 'GitHub', 'github', 'https://github.com', ?1, 'ghp_…', 'https', 1, 1)",
        )
        .bind(&sealed)
        .execute(&state.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO projects (id, name, environments, git_platform_id, git_repo, base_branch, defaults, merge_strategy, created_at, updated_at) VALUES ('docs', 'Docs', '[\"准入环境\"]', 'gh', 'acme/docs', 'main', '{}', 'pr_manual', 1, 1)",
        )
        .execute(&state.pool)
        .await
        .unwrap();
        let created = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "改文档".to_string(),
                project_id: "docs".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(created.session.fd_work_branch.starts_with("fd/docs/"));
        assert_eq!(created.session.fd_node_id, "devbox");
        let stored: String =
            sqlx::query_scalar("SELECT payload FROM node_commands ORDER BY id DESC LIMIT 1")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert!(!stored.contains("git-secret"));
        let delivered = crate::commands::decrypt_payload(&stored, Some(&cipher)).unwrap();
        let payload: serde_json::Value = serde_json::from_str(&delivered).unwrap();
        assert_eq!(payload["fd_git_url"], "https://github.com/acme/docs.git");
        assert_eq!(payload["fd_git_token"], "git-secret");
        assert_eq!(payload["fd_git_kind"], "github");
        assert_eq!(payload["fd_base_branch"], "main");
        assert_eq!(payload["fd_project_id"], "docs");
        assert_eq!(payload["fd_project_slug"], "docs");

        let command_id: i64 =
            sqlx::query_scalar("SELECT id FROM node_commands ORDER BY id DESC LIMIT 1")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        let session_id = created.session.id.clone();
        state
            .report_commands(
                CommandResultRequest {
                    node_name: "devbox".to_string(),
                    results: vec![CommandResult {
                        id: command_id,
                        ok: true,
                        detail: "已启动".to_string(),
                        fd_agent_session_id: Some("agent-git".to_string()),
                        fd_work_dir: Some("/work/worktrees/docs/x".to_string()),
                        fd_base_commit: Some(
                            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string(),
                        ),
                        fd_work_branch: Some(created.session.fd_work_branch.clone()),
                    }],
                },
                "fp",
            )
            .await
            .unwrap();
        let after = crate::events::fetch_session(&state.pool, &session_id)
            .await
            .unwrap();
        assert_eq!(
            after.base_commit,
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        );
        assert_eq!(after.work_dir, "/work/worktrees/docs/x");
        assert_eq!(after.fd_node_id, "devbox");

        // A later result must not overwrite the locked base commit.
        state
            .resume_session(SessionResumeRequest {
                session_id: session_id.clone(),
                fd_node: "devbox".to_string(),
                fd_agent: "opencode".to_string(),
                fd_message: "继续".to_string(),
            })
            .await
            .unwrap();
        let resume_id: i64 = sqlx::query_scalar(
            "SELECT id FROM node_commands WHERE kind = 'resume_session' ORDER BY id DESC LIMIT 1",
        )
        .fetch_one(&state.pool)
        .await
        .unwrap();
        state
            .report_commands(
                CommandResultRequest {
                    node_name: "devbox".to_string(),
                    results: vec![CommandResult {
                        id: resume_id,
                        ok: true,
                        detail: "已恢复".to_string(),
                        fd_agent_session_id: Some("agent-git".to_string()),
                        fd_work_dir: Some("/work/worktrees/docs/x".to_string()),
                        fd_base_commit: Some(
                            "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string(),
                        ),
                        fd_work_branch: Some("fd/other".to_string()),
                    }],
                },
                "fp",
            )
            .await
            .unwrap();
        let resumed = crate::events::fetch_session(&state.pool, &session_id)
            .await
            .unwrap();
        assert_eq!(
            resumed.base_commit,
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        );
        assert_eq!(resumed.fd_work_branch, created.session.fd_work_branch);

        // A workdir event can fill the workspace before the turn finishes.
        state
            .report_events(
                protocol::SessionEventReport {
                    node_name: "devbox".to_string(),
                    session_id: "agent-git".to_string(),
                    events: vec![protocol::SessionEventInput {
                        kind: "tool".to_string(),
                        body: "工作区已准备".to_string(),
                        tool_name: "fd.workdir".to_string(),
                        tool_detail: serde_json::json!({
                            "work_dir": "/work/worktrees/docs/y",
                            "base_commit": "cccccccccccccccccccccccccccccccccccccccc",
                            "work_branch": "fd/docs/zzzz"
                        })
                        .to_string(),
                        fd_chat_session_id: String::new(),
                    }],
                },
                "fp",
            )
            .await
            .unwrap();
        let evented = crate::events::fetch_session(&state.pool, &session_id)
            .await
            .unwrap();
        assert_eq!(evented.work_dir, "/work/worktrees/docs/y");
        assert_eq!(
            evented.base_commit,
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
        );
    }

    async fn git_test_state() -> (RuntimeState, crate::crypto::CredentialCipher) {
        let state = joined_with_environment().await;
        let cipher = crate::crypto::CredentialCipher::new(&[11u8; 32]).unwrap();
        let state = state.with_cipher(cipher.clone());
        ready_opencode(&state).await;
        set_default_environment(&state, "准入环境").await;
        let sealed = cipher.encrypt("git-secret").unwrap();
        sqlx::query(
            "INSERT INTO git_platforms (id, name, kind, base_url, credential_enc, credential_hint, clone_protocol, created_at, updated_at) VALUES ('gh', 'GitHub', 'github', 'https://github.com', ?1, 'ghp_…', 'https', 1, 1)",
        )
        .bind(&sealed)
        .execute(&state.pool)
        .await
        .unwrap();
        for (id, name, repo) in [
            ("docs", "Docs", "acme/docs"),
            ("other", "Other", "acme/other"),
        ] {
            sqlx::query(
                "INSERT INTO projects (id, name, environments, git_platform_id, git_repo, base_branch, defaults, merge_strategy, created_at, updated_at) VALUES (?1, ?2, '[\"准入环境\"]', 'gh', ?3, 'main', '{}', 'pr_manual', 1, 1)",
            )
            .bind(id)
            .bind(name)
            .bind(repo)
            .execute(&state.pool)
            .await
            .unwrap();
        }
        (state, cipher)
    }

    #[tokio::test]
    async fn resume_sticks_to_original_node_and_rejects_offline_nodes() {
        let (state, _cipher) = git_test_state().await;
        let created = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "开始".to_string(),
                project_id: "docs".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        let hub_id = created.session.id.clone();
        state
            .resume_session(SessionResumeRequest {
                session_id: hub_id.clone(),
                fd_node: "other-node".to_string(),
                fd_agent: "not-an-agent".to_string(),
                fd_message: "继续".to_string(),
            })
            .await
            .unwrap();
        let (node, kind): (String, String) =
            sqlx::query_as("SELECT node_name, kind FROM node_commands ORDER BY id DESC LIMIT 1")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(node, "devbox");
        assert_eq!(kind, COMMAND_RESUME_SESSION);

        let before: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM session_events WHERE session_id = ?1")
                .bind(&hub_id)
                .fetch_one(&state.pool)
                .await
                .unwrap();
        let commands_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM node_commands")
            .fetch_one(&state.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE nodes SET last_seen = 1 WHERE name = 'devbox'")
            .execute(&state.pool)
            .await
            .unwrap();
        let error = state
            .resume_session(SessionResumeRequest {
                session_id: hub_id.clone(),
                fd_node: "devbox".to_string(),
                fd_agent: String::new(),
                fd_message: "离线继续".to_string(),
            })
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("devbox"));
        assert!(error.contains("换节点新建会话"));
        let after: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM session_events WHERE session_id = ?1")
                .bind(&hub_id)
                .fetch_one(&state.pool)
                .await
                .unwrap();
        let commands_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM node_commands")
            .fetch_one(&state.pool)
            .await
            .unwrap();
        assert_eq!(before, after);
        assert_eq!(commands_before, commands_after);
    }

    #[tokio::test]
    async fn handoff_creates_a_continuation_session_and_marks_the_old_one() {
        let (state, _cipher) = git_test_state().await;
        let old = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "旧任务".to_string(),
                project_id: "docs".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        sqlx::query("UPDATE chat_sessions SET status = '待验收', work_dir = '/work/docs/old', fd_work_branch = 'fd/docs/old', base_commit = 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' WHERE id = ?1")
            .bind(&old.session.id)
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO session_events (session_id, kind, body, created_at) VALUES (?1, 'user', '原问题', 1), (?1, 'agent', '原回答', 2)")
            .bind(&old.session.id)
            .execute(&state.pool)
            .await
            .unwrap();

        let created = state
            .handoff_session(
                &old.session.id,
                HandoffRequest {
                    project_id: "other".to_string(),
                    node: "devbox".to_string(),
                    environment: "准入环境".to_string(),
                    message: "接着做".to_string(),
                },
            )
            .await
            .unwrap();
        assert_eq!(created.session.project_id, "other");
        assert_eq!(created.session.fd_node_id, "devbox");
        assert_eq!(created.session.status, "在跑");
        assert!(created.session.title.contains("续自 #"));
        assert!(created.session.message.contains("原工作目录"));
        assert!(created.session.message.contains("原问题"));
        assert!(created.session.message.contains("接着做"));
        assert!(created.session.fd_work_branch.starts_with("fd/other/"));
        assert_eq!(created.event.kind, "user");
        let command: (String, String) =
            sqlx::query_as("SELECT node_name, kind FROM node_commands ORDER BY id DESC LIMIT 1")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(
            command,
            ("devbox".to_string(), COMMAND_START_SESSION.to_string())
        );
        let old_after = crate::events::fetch_session(&state.pool, &old.session.id)
            .await
            .unwrap();
        assert_eq!(old_after.fd_transfer_to, created.session.id);
        assert_eq!(old_after.status, "待验收");
        let old_events = state.session_events(&old.session.id).await.unwrap();
        assert!(old_events.iter().any(|e| e.tool_name == "fd.handoff"));

        // No-op handoff and invalid target combinations are rejected.
        let same = state
            .handoff_session(
                &created.session.id,
                HandoffRequest {
                    project_id: "other".to_string(),
                    node: "devbox".to_string(),
                    environment: "准入环境".to_string(),
                    message: String::new(),
                },
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(same.contains("无需新建交接会话"));
        sqlx::query("CREATE TABLE IF NOT EXISTS dummy_noop (x INTEGER)")
            .execute(&state.pool)
            .await
            .unwrap();
        let bad_env = state
            .handoff_session(
                &old.session.id,
                HandoffRequest {
                    project_id: "other".to_string(),
                    node: "devbox".to_string(),
                    environment: "别处".to_string(),
                    message: String::new(),
                },
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(bad_env.contains("环境列表"));
        sqlx::query("UPDATE projects SET archived = 1 WHERE id = 'other'")
            .execute(&state.pool)
            .await
            .unwrap();
        let archived = state
            .handoff_session(
                &old.session.id,
                HandoffRequest {
                    project_id: "other".to_string(),
                    node: "devbox".to_string(),
                    environment: "准入环境".to_string(),
                    message: String::new(),
                },
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(archived.contains("已归档"));
    }

    #[tokio::test]
    async fn sync_branch_enqueues_encrypted_git_command_and_records_result() {
        let (state, cipher) = git_test_state().await;
        let created = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "开始".to_string(),
                project_id: "docs".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        let hub_id = created.session.id.clone();
        sqlx::query("UPDATE chat_sessions SET status = '待验收', work_dir = '/work/docs/x', fd_work_branch = 'fd/docs/x' WHERE id = ?1")
            .bind(&hub_id)
            .execute(&state.pool)
            .await
            .unwrap();
        let first_id: i64 =
            sqlx::query_scalar("SELECT id FROM node_commands ORDER BY id DESC LIMIT 1")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        state
            .report_commands(
                CommandResultRequest {
                    node_name: "devbox".to_string(),
                    results: vec![CommandResult {
                        id: first_id,
                        ok: true,
                        detail: "started".to_string(),
                        fd_agent_session_id: Some("agent-1".to_string()),
                        fd_work_dir: None,
                        fd_base_commit: None,
                        fd_work_branch: None,
                    }],
                },
                "fp",
            )
            .await
            .unwrap();
        let synced = state.sync_session_branch(&hub_id).await.unwrap();
        assert_eq!(synced.status, "待验收");
        let (kind, stored): (String, String) =
            sqlx::query_as("SELECT kind, payload FROM node_commands ORDER BY id DESC LIMIT 1")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(kind, protocol::COMMAND_GIT_SYNC);
        assert!(!stored.contains("git-secret"));
        let decoded = crate::commands::decrypt_payload(&stored, Some(&cipher)).unwrap();
        let payload: serde_json::Value = serde_json::from_str(&decoded).unwrap();
        assert_eq!(payload["fd_git_token"], "git-secret");
        assert_eq!(payload["fd_work_dir"], "/work/docs/x");

        let sync_id: i64 =
            sqlx::query_scalar("SELECT id FROM node_commands ORDER BY id DESC LIMIT 1")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        state
            .report_commands(
                CommandResultRequest {
                    node_name: "devbox".to_string(),
                    results: vec![CommandResult {
                        id: sync_id,
                        ok: true,
                        detail: "已同步主分支 origin/main：aaaa -> bbbb".to_string(),
                        fd_agent_session_id: None,
                        fd_work_dir: None,
                        fd_base_commit: None,
                        fd_work_branch: None,
                    }],
                },
                "fp",
            )
            .await
            .unwrap();
        let events = state.session_events(&hub_id).await.unwrap();
        assert!(events
            .iter()
            .any(|e| e.tool_name == "fd.git" && e.kind == "tool"));
        assert_eq!(
            crate::events::fetch_session(&state.pool, &hub_id)
                .await
                .unwrap()
                .status,
            "待验收"
        );

        // A failed sync marks the session failed and writes an error event.
        state.sync_session_branch(&hub_id).await.unwrap();
        let fail_id: i64 =
            sqlx::query_scalar("SELECT id FROM node_commands ORDER BY id DESC LIMIT 1")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        state
            .report_commands(
                CommandResultRequest {
                    node_name: "devbox".to_string(),
                    results: vec![CommandResult {
                        id: fail_id,
                        ok: false,
                        detail: "rebase failed".to_string(),
                        fd_agent_session_id: None,
                        fd_work_dir: None,
                        fd_base_commit: None,
                        fd_work_branch: None,
                    }],
                },
                "fp",
            )
            .await
            .unwrap();
        assert_eq!(
            crate::events::fetch_session(&state.pool, &hub_id)
                .await
                .unwrap()
                .status,
            "失败"
        );
        let events = state.session_events(&hub_id).await.unwrap();
        assert!(events
            .iter()
            .any(|e| e.tool_name == "fd.git" && e.kind == "error"));

        // Running sessions and non-git sessions are rejected.
        let plain = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "闲聊".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(state.sync_session_branch(&plain.session.id).await.is_err());
        sqlx::query("UPDATE chat_sessions SET status = '在跑' WHERE id = ?1")
            .bind(&hub_id)
            .execute(&state.pool)
            .await
            .unwrap();
        assert!(state.sync_session_branch(&hub_id).await.is_err());
    }

    async fn merge_ready_session(state: &RuntimeState, project: &str, status: &str) -> String {
        let created = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "任务".to_string(),
                project_id: project.to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        let id = created.session.id;
        sqlx::query(
            "UPDATE chat_sessions SET status = ?1, work_dir = '/work/docs/sess', fd_work_branch = 'fd/docs/sess', base_commit = 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' WHERE id = ?2",
        )
        .bind(status)
        .bind(&id)
        .execute(&state.pool)
        .await
        .unwrap();
        id
    }

    async fn latest_command(state: &RuntimeState) -> (String, String) {
        sqlx::query_as("SELECT kind, payload FROM node_commands ORDER BY id DESC LIMIT 1")
            .fetch_one(&state.pool)
            .await
            .unwrap()
    }

    async fn queue_report(state: &RuntimeState, kind: &str, payload: &str, ok: bool, detail: &str) {
        let mut connection = state.pool.acquire().await.unwrap();
        enqueue_command(&mut connection, "devbox", kind, payload, None)
            .await
            .unwrap();
        drop(connection);
        let id: i64 = sqlx::query_scalar("SELECT id FROM node_commands ORDER BY id DESC LIMIT 1")
            .fetch_one(&state.pool)
            .await
            .unwrap();
        report(
            state,
            vec![CommandResult {
                id,
                ok,
                detail: detail.to_string(),
                fd_agent_session_id: None,
                fd_work_dir: None,
                fd_base_commit: None,
                fd_work_branch: None,
            }],
        )
        .await;
    }

    fn pr_payload(session_id: &str) -> String {
        serde_json::json!({
            "session_id": session_id,
            "title": "任务",
            "fd_project_id": "docs",
            "fd_work_dir": "/work/docs/sess",
            "fd_base_branch": "main",
            "fd_work_branch": "fd/docs/sess",
            "fd_git_url": "https://github.com/acme/docs.git",
            "fd_git_token": "git-secret",
            "fd_git_kind": "github",
            "fd_merge_strategy": "pr_manual",
            "fd_force_cleanup": false,
        })
        .to_string()
    }

    fn serve_sequence(
        responses: Vec<(&'static str, String)>,
    ) -> (String, std::sync::mpsc::Receiver<String>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buffer = [0u8; 8192];
                let read = stream.read(&mut buffer).unwrap_or(0);
                let request = String::from_utf8_lossy(&buffer[..read]).to_string();
                let _ = tx.send(request);
                let response = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
        (format!("http://{addr}"), rx)
    }

    async fn set_platform_base(state: &RuntimeState, platform: &str, base: &str) {
        sqlx::query("UPDATE git_platforms SET base_url = ?1 WHERE id = ?2")
            .bind(base)
            .bind(platform)
            .execute(&state.pool)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn merge_session_validates_inputs_and_enqueues_strategies() {
        let (state, cipher) = git_test_state().await;
        // A session without a project cannot merge.
        let plain = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "闲聊".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(state
            .merge_session(&plain.session.id, MergeRequest::default())
            .await
            .unwrap_err()
            .to_string()
            .contains("标记完成"));

        let id = merge_ready_session(&state, "docs", "待验收").await;
        assert!(state
            .merge_session(
                &id,
                MergeRequest {
                    strategy: Some("nope".to_string())
                }
            )
            .await
            .unwrap_err()
            .to_string()
            .contains("不支持的合入方式"));

        // Missing platform row leaves no git URL.
        sqlx::query("UPDATE projects SET git_platform_id = 'ghost' WHERE id = 'docs'")
            .execute(&state.pool)
            .await
            .unwrap();
        assert!(state
            .merge_session(&id, MergeRequest::default())
            .await
            .unwrap_err()
            .to_string()
            .contains("标记完成"));
        sqlx::query("UPDATE projects SET git_platform_id = 'gh' WHERE id = 'docs'")
            .execute(&state.pool)
            .await
            .unwrap();

        // Archived project, missing work tree and busy session are rejected.
        sqlx::query("UPDATE projects SET archived = 1 WHERE id = 'docs'")
            .execute(&state.pool)
            .await
            .unwrap();
        assert!(state
            .merge_session(&id, MergeRequest::default())
            .await
            .unwrap_err()
            .to_string()
            .contains("已归档"));
        sqlx::query("UPDATE projects SET archived = 0 WHERE id = 'docs'")
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE chat_sessions SET work_dir = '' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        assert!(state
            .merge_session(&id, MergeRequest::default())
            .await
            .unwrap_err()
            .to_string()
            .contains("尚未建立工作目录"));
        sqlx::query("UPDATE chat_sessions SET work_dir = '/work/docs/sess' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();

        for status in ["在跑", "等你决定"] {
            sqlx::query("UPDATE chat_sessions SET status = ?1 WHERE id = ?2")
                .bind(status)
                .bind(&id)
                .execute(&state.pool)
                .await
                .unwrap();
            assert!(state
                .merge_session(&id, MergeRequest::default())
                .await
                .unwrap_err()
                .to_string()
                .contains("正在执行"));
        }
        sqlx::query(
            "UPDATE chat_sessions SET status = '已完成', fd_pr_url = 'https://x/1' WHERE id = ?1",
        )
        .bind(&id)
        .execute(&state.pool)
        .await
        .unwrap();
        assert!(state
            .merge_session(&id, MergeRequest::default())
            .await
            .unwrap_err()
            .to_string()
            .contains("已合入完成"));
        sqlx::query("UPDATE chat_sessions SET status = '待验收', fd_pr_url = '', fd_merge_state = 'pushing' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        assert!(state
            .merge_session(&id, MergeRequest::default())
            .await
            .unwrap_err()
            .to_string()
            .contains("已有进行中"));
        sqlx::query("UPDATE chat_sessions SET fd_merge_state = '' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();

        // Offline node.
        sqlx::query("UPDATE nodes SET last_seen = 1 WHERE name = 'devbox'")
            .execute(&state.pool)
            .await
            .unwrap();
        assert!(state
            .merge_session(&id, MergeRequest::default())
            .await
            .unwrap_err()
            .to_string()
            .contains("离线"));
        sqlx::query("UPDATE nodes SET last_seen = ?1 WHERE name = 'devbox'")
            .bind(crate::auth::unix_seconds())
            .execute(&state.pool)
            .await
            .unwrap();

        // Project with a platform but no repository bound.
        sqlx::query("INSERT INTO projects (id, name, environments, git_platform_id, git_repo, base_branch, defaults, merge_strategy, created_at, updated_at) VALUES ('empty', 'Empty', '[\"准入环境\"]', 'gh', '', 'main', '{}', 'pr_manual', 1, 1)")
            .execute(&state.pool)
            .await
            .unwrap();
        let empty = merge_ready_session(&state, "empty", "待验收").await;
        assert!(state
            .merge_session(&empty, MergeRequest::default())
            .await
            .unwrap_err()
            .to_string()
            .contains("标记完成"));

        // Default strategy pr_manual enqueues a push.
        sqlx::query("UPDATE chat_sessions SET fd_node_id = '' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        let merged = state
            .merge_session(&id, MergeRequest::default())
            .await
            .unwrap();
        sqlx::query("UPDATE chat_sessions SET fd_node_id = 'devbox' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        assert_eq!(merged.fd_merge_state, "pushing");
        let (kind, stored) = latest_command(&state).await;
        assert_eq!(kind, protocol::COMMAND_GIT_PUSH_BRANCH);
        assert!(!stored.contains("git-secret"));
        let decoded = crate::commands::decrypt_payload(&stored, Some(&cipher)).unwrap();
        let payload: serde_json::Value = serde_json::from_str(&decoded).unwrap();
        assert_eq!(payload["fd_git_token"], "git-secret");
        assert_eq!(payload["fd_merge_strategy"], "pr_manual");
        assert_eq!(payload["fd_work_branch"], "fd/docs/sess");

        // local_merge overrides the project default.
        sqlx::query("UPDATE chat_sessions SET fd_merge_state = '' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        let local = state
            .merge_session(
                &id,
                MergeRequest {
                    strategy: Some("local_merge".to_string()),
                },
            )
            .await
            .unwrap();
        assert_eq!(local.fd_merge_state, "merging_local");
        let (kind, _) = latest_command(&state).await;
        assert_eq!(kind, protocol::COMMAND_GIT_LOCAL_MERGE);

        // pr_auto overrides the project default too.
        sqlx::query("UPDATE chat_sessions SET fd_merge_state = '' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        let auto = state
            .merge_session(
                &id,
                MergeRequest {
                    strategy: Some("pr_auto".to_string()),
                },
            )
            .await
            .unwrap();
        assert_eq!(auto.fd_merge_state, "pushing");
        let (kind, stored) = latest_command(&state).await;
        assert_eq!(kind, protocol::COMMAND_GIT_PUSH_BRANCH);
        let decoded = crate::commands::decrypt_payload(&stored, Some(&cipher)).unwrap();
        let payload: serde_json::Value = serde_json::from_str(&decoded).unwrap();
        assert_eq!(payload["fd_merge_strategy"], "pr_auto");

        // An empty project strategy falls back to pr_manual.
        sqlx::query("UPDATE chat_sessions SET fd_merge_state = '' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE projects SET merge_strategy = '' WHERE id = 'docs'")
            .execute(&state.pool)
            .await
            .unwrap();
        state
            .merge_session(&id, MergeRequest::default())
            .await
            .unwrap();
        let (kind, stored) = latest_command(&state).await;
        assert_eq!(kind, protocol::COMMAND_GIT_PUSH_BRANCH);
        let decoded = crate::commands::decrypt_payload(&stored, Some(&cipher)).unwrap();
        assert!(decoded.contains("\"fd_merge_strategy\":\"pr_manual\""));
    }

    #[tokio::test]
    async fn cleanup_worktree_endpoint_validates_and_enqueues() {
        let (state, cipher) = git_test_state().await;
        let plain = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "闲聊".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(state
            .cleanup_worktree(&plain.session.id, CleanupRequest::default())
            .await
            .unwrap_err()
            .to_string()
            .contains("不能清理工作目录"));

        let id = merge_ready_session(&state, "docs", "待验收").await;
        sqlx::query("UPDATE chat_sessions SET work_dir = '' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        assert!(state
            .cleanup_worktree(&id, CleanupRequest::default())
            .await
            .unwrap_err()
            .to_string()
            .contains("尚未建立工作目录"));
        sqlx::query("UPDATE chat_sessions SET work_dir = '/work/docs/sess', fd_merge_state = 'cleaning' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        assert!(state
            .cleanup_worktree(&id, CleanupRequest::default())
            .await
            .unwrap_err()
            .to_string()
            .contains("已有进行中"));
        sqlx::query("UPDATE chat_sessions SET fd_merge_state = '' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE chat_sessions SET status = '在跑' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        assert!(state
            .cleanup_worktree(&id, CleanupRequest::default())
            .await
            .unwrap_err()
            .to_string()
            .contains("正在执行"));
        sqlx::query("UPDATE chat_sessions SET status = '待验收' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE nodes SET last_seen = 1 WHERE name = 'devbox'")
            .execute(&state.pool)
            .await
            .unwrap();
        assert!(state
            .cleanup_worktree(&id, CleanupRequest::default())
            .await
            .unwrap_err()
            .to_string()
            .contains("离线"));
        sqlx::query("UPDATE nodes SET last_seen = ?1 WHERE name = 'devbox'")
            .bind(crate::auth::unix_seconds())
            .execute(&state.pool)
            .await
            .unwrap();

        let cleaned = state
            .cleanup_worktree(
                &id,
                CleanupRequest {
                    confirm_force: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(cleaned.fd_merge_state, "cleaning");
        let (kind, stored) = latest_command(&state).await;
        assert_eq!(kind, protocol::COMMAND_WORKTREE_CLEANUP);
        let decoded = crate::commands::decrypt_payload(&stored, Some(&cipher)).unwrap();
        let payload: serde_json::Value = serde_json::from_str(&decoded).unwrap();
        assert_eq!(payload["fd_force_cleanup"], true);
    }

    #[tokio::test]
    async fn git_command_results_advance_merge_and_cleanup_states() {
        let (state, cipher) = git_test_state().await;
        // Use a project without a platform so the post-report PR transition
        // performs no network call during this state-machine test.
        sqlx::query("INSERT INTO projects (id, name, environments, git_platform_id, git_repo, base_branch, defaults, merge_strategy, created_at, updated_at) VALUES ('nop', 'NoPlatform', '[\"准入环境\"]', '', '', 'main', '{}', 'pr_manual', 1, 1)")
            .execute(&state.pool)
            .await
            .unwrap();
        let id = merge_ready_session(&state, "nop", "待验收").await;

        queue_report(
            &state,
            protocol::COMMAND_GIT_PUSH_BRANCH,
            &pr_payload(&id),
            true,
            "已推送",
        )
        .await;
        let session = crate::events::fetch_session(&state.pool, &id)
            .await
            .unwrap();
        assert_eq!(session.fd_merge_state, "creating_pr");
        let events = state.session_events(&id).await.unwrap();
        assert!(events
            .iter()
            .any(|event| event.tool_name == "fd.merge" && event.kind == "tool"));

        queue_report(
            &state,
            protocol::COMMAND_GIT_PUSH_BRANCH,
            &pr_payload(&id),
            false,
            "rejected",
        )
        .await;
        let session = crate::events::fetch_session(&state.pool, &id)
            .await
            .unwrap();
        assert_eq!(session.status, "失败");
        assert_eq!(session.fd_merge_state, "");
        assert!(state
            .session_events(&id)
            .await
            .unwrap()
            .iter()
            .any(|event| event.tool_name == "fd.merge" && event.kind == "error"));

        sqlx::query("UPDATE chat_sessions SET status = '待验收' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        queue_report(
            &state,
            protocol::COMMAND_GIT_LOCAL_MERGE,
            &pr_payload(&id),
            true,
            "已本地合并 fd/docs/sess 到 main 并推送",
        )
        .await;
        let session = crate::events::fetch_session(&state.pool, &id)
            .await
            .unwrap();
        assert_eq!(session.status, "已完成");
        assert_eq!(session.fd_merge_state, "cleaning");
        let (kind, stored) = latest_command(&state).await;
        assert_eq!(kind, protocol::COMMAND_WORKTREE_CLEANUP);
        let decoded = crate::commands::decrypt_payload(&stored, Some(&cipher)).unwrap();
        let payload: serde_json::Value = serde_json::from_str(&decoded).unwrap();
        assert_eq!(payload["fd_force_cleanup"], false);
        assert!(state
            .session_events(&id)
            .await
            .unwrap()
            .iter()
            .any(|event| event.tool_name == "fd.merge" && event.kind == "tool"));

        queue_report(
            &state,
            protocol::COMMAND_WORKTREE_CLEANUP,
            &pr_payload(&id),
            true,
            "kept:存在未提交改动",
        )
        .await;
        let session = crate::events::fetch_session(&state.pool, &id)
            .await
            .unwrap();
        assert_eq!(session.status, "已完成");
        assert_eq!(session.fd_merge_state, "");
        assert!(state
            .session_events(&id)
            .await
            .unwrap()
            .iter()
            .any(|event| event.tool_name == "fd.worktree" && event.kind == "warn"));

        queue_report(
            &state,
            protocol::COMMAND_WORKTREE_CLEANUP,
            &pr_payload(&id),
            true,
            "removed:工作目录已清理",
        )
        .await;
        assert!(state
            .session_events(&id)
            .await
            .unwrap()
            .iter()
            .any(|event| event.tool_name == "fd.worktree" && event.kind == "tool"));

        queue_report(
            &state,
            protocol::COMMAND_WORKTREE_CLEANUP,
            &pr_payload(&id),
            false,
            "boom",
        )
        .await;
        assert!(state
            .session_events(&id)
            .await
            .unwrap()
            .iter()
            .any(|event| event.tool_name == "fd.worktree" && event.kind == "error"));

        sqlx::query("UPDATE chat_sessions SET status = '待验收' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        queue_report(
            &state,
            protocol::COMMAND_GIT_LOCAL_MERGE,
            &pr_payload(&id),
            false,
            "冲突 a.txt",
        )
        .await;
        let session = crate::events::fetch_session(&state.pool, &id)
            .await
            .unwrap();
        assert_eq!(session.status, "失败");
        assert_eq!(session.fd_merge_state, "");
        assert!(state
            .session_events(&id)
            .await
            .unwrap()
            .iter()
            .any(|event| event.tool_name == "fd.merge" && event.kind == "error"));
    }

    #[tokio::test]
    async fn process_git_transitions_creates_prs_and_polls_merges() {
        let (state, _cipher) = git_test_state().await;
        let id = merge_ready_session(&state, "docs", "待验收").await;
        sqlx::query("UPDATE chat_sessions SET fd_merge_state = 'creating_pr' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        let (base, requests) = serve_sequence(vec![
            (
                "201 Created",
                r#"{"html_url":"http://example.invalid/pull/7","number":7}"#.to_string(),
            ),
            (
                "200 OK",
                r#"{"merged":false,"state":"open","html_url":"http://example.invalid/pull/7"}"#
                    .to_string(),
            ),
        ]);
        set_platform_base(&state, "gh", &base).await;
        let processed = state.process_git_transitions_once().await.unwrap();
        assert_eq!(processed, 1);
        let session = crate::events::fetch_session(&state.pool, &id)
            .await
            .unwrap();
        assert_eq!(session.fd_pr_url, "http://example.invalid/pull/7");
        assert_eq!(session.fd_merge_state, "pr_open");
        assert!(state
            .session_events(&id)
            .await
            .unwrap()
            .iter()
            .any(|event| event.tool_name == "fd.merge"
                && event.kind == "tool"
                && event.tool_detail == "http://example.invalid/pull/7"));
        let first = requests.recv().unwrap();
        assert!(first.starts_with("POST "));
        assert!(first.contains("/api/v3/repos/acme/docs/pulls"));
        let polled = requests.recv().unwrap();
        assert!(polled.starts_with("GET "));
        assert!(polled.contains("/api/v3/repos/acme/docs/pulls/7"));
    }

    #[tokio::test]
    async fn process_git_transitions_auto_merges_and_handles_failures() {
        let (state, _cipher) = git_test_state().await;
        let id = merge_ready_session(&state, "docs", "待验收").await;
        sqlx::query("UPDATE projects SET merge_strategy = 'pr_auto' WHERE id = 'docs'")
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE chat_sessions SET fd_merge_state = 'creating_pr' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        let (base, _requests) = serve_sequence(vec![
            (
                "201 Created",
                r#"{"html_url":"http://example.invalid/pull/8","number":8}"#.to_string(),
            ),
            ("200 OK", r#"{"merged":false}"#.to_string()),
            (
                "200 OK",
                r#"{"merged":false,"state":"open","html_url":"http://example.invalid/pull/8"}"#
                    .to_string(),
            ),
        ]);
        set_platform_base(&state, "gh", &base).await;
        state.process_git_transitions_once().await.unwrap();
        let session = crate::events::fetch_session(&state.pool, &id)
            .await
            .unwrap();
        assert_eq!(session.status, "待验收");
        assert_eq!(session.fd_merge_state, "pr_open");
        assert!(state
            .session_events(&id)
            .await
            .unwrap()
            .iter()
            .any(|event| event.body.contains("自动合并")));

        // Merge API rejection marks the session failed but keeps polling.
        let (bad_base, _bad) = serve_sequence(vec![
            (
                "201 Created",
                r#"{"html_url":"http://example.invalid/pull/9","number":9}"#.to_string(),
            ),
            (
                "405 Method Not Allowed",
                r#"{"message":"not allowed"}"#.to_string(),
            ),
            (
                "200 OK",
                r#"{"merged":false,"state":"open","html_url":"http://example.invalid/pull/9"}"#
                    .to_string(),
            ),
        ]);
        set_platform_base(&state, "gh", &bad_base).await;
        sqlx::query("UPDATE chat_sessions SET status = '待验收', fd_pr_url = '', fd_merge_state = 'creating_pr' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        state.process_git_transitions_once().await.unwrap();
        let session = crate::events::fetch_session(&state.pool, &id)
            .await
            .unwrap();
        assert_eq!(session.status, "失败");
        assert_eq!(session.fd_merge_state, "pr_open");
        assert_eq!(session.fd_pr_url, "http://example.invalid/pull/9");
        let events = state.session_events(&id).await.unwrap();
        assert!(events
            .iter()
            .any(|event| event.kind == "error" && event.body.contains("自动合并失败")));
        assert!(!events.iter().any(|event| event.body.contains("git-secret")));
    }

    #[tokio::test]
    async fn process_git_transitions_polls_merged_closed_and_errors() {
        let (state, _cipher) = git_test_state().await;
        let id = merge_ready_session(&state, "docs", "待验收").await;
        sqlx::query("UPDATE chat_sessions SET fd_merge_state = 'pr_open', fd_pr_url = 'http://example.invalid/pull/7' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        let (base, requests) = serve_sequence(vec![(
            "200 OK",
            r#"{"merged":true,"state":"closed","html_url":"http://example.invalid/pull/7"}"#
                .to_string(),
        )]);
        set_platform_base(&state, "gh", &base).await;
        let processed = state.process_git_transitions_once().await.unwrap();
        assert_eq!(processed, 1);
        let session = crate::events::fetch_session(&state.pool, &id)
            .await
            .unwrap();
        assert_eq!(session.status, "已完成");
        assert_eq!(session.fd_merge_state, "cleaning");
        let poll = requests.recv().unwrap();
        assert!(poll.starts_with("GET "));
        let (kind, _) = latest_command(&state).await;
        assert_eq!(kind, protocol::COMMAND_WORKTREE_CLEANUP);
        assert!(state
            .session_events(&id)
            .await
            .unwrap()
            .iter()
            .any(|event| event.body.contains("正在清理工作目录")));

        // Closed without merge clears polling and writes a warning.
        sqlx::query("UPDATE chat_sessions SET status = '待验收', fd_merge_state = 'pr_open', fd_pr_url = 'http://example.invalid/pull/8' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        let (base, _requests) = serve_sequence(vec![(
            "200 OK",
            r#"{"merged":false,"state":"closed","html_url":"http://example.invalid/pull/8"}"#
                .to_string(),
        )]);
        set_platform_base(&state, "gh", &base).await;
        let processed = state.process_git_transitions_once().await.unwrap();
        assert_eq!(processed, 1);
        let session = crate::events::fetch_session(&state.pool, &id)
            .await
            .unwrap();
        assert_eq!(session.fd_merge_state, "");
        assert!(state
            .session_events(&id)
            .await
            .unwrap()
            .iter()
            .any(|event| event.kind == "warn" && event.body.contains("已关闭但未合并")));

        // Open PR and API errors keep polling.
        sqlx::query("UPDATE chat_sessions SET fd_merge_state = 'pr_open', fd_pr_url = 'http://example.invalid/pull/9' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        let (base, _requests) = serve_sequence(vec![(
            "200 OK",
            r#"{"merged":false,"state":"open","html_url":"http://example.invalid/pull/9"}"#
                .to_string(),
        )]);
        set_platform_base(&state, "gh", &base).await;
        assert_eq!(state.process_git_transitions_once().await.unwrap(), 0);
        let (base, _requests) = serve_sequence(vec![(
            "500 Internal Server Error",
            r#"{"message":"boom"}"#.to_string(),
        )]);
        set_platform_base(&state, "gh", &base).await;
        assert_eq!(state.process_git_transitions_once().await.unwrap(), 0);
        assert_eq!(
            crate::events::fetch_session(&state.pool, &id)
                .await
                .unwrap()
                .fd_merge_state,
            "pr_open"
        );

        // Unparseable URL and broken credentials are skipped, not failed.
        sqlx::query("UPDATE chat_sessions SET fd_pr_url = 'http://example.invalid/pull/not-a-number' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        assert_eq!(state.process_git_transitions_once().await.unwrap(), 0);
        sqlx::query(
            "UPDATE chat_sessions SET fd_pr_url = 'http://example.invalid/pull/10' WHERE id = ?1",
        )
        .bind(&id)
        .execute(&state.pool)
        .await
        .unwrap();
        sqlx::query("UPDATE git_platforms SET credential_enc = 'v1:garbage' WHERE id = 'gh'")
            .execute(&state.pool)
            .await
            .unwrap();
        assert_eq!(state.process_git_transitions_once().await.unwrap(), 0);
        assert_eq!(
            crate::events::fetch_session(&state.pool, &id)
                .await
                .unwrap()
                .fd_merge_state,
            "pr_open"
        );
    }

    #[tokio::test]
    async fn process_git_transitions_reports_pr_creation_failures_and_conflicts() {
        let (state, _cipher) = git_test_state().await;
        let id = merge_ready_session(&state, "docs", "待验收").await;
        sqlx::query("UPDATE chat_sessions SET fd_merge_state = 'creating_pr' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        let (base, _requests) = serve_sequence(vec![(
            "500 Internal Server Error",
            r#"{"message":"creation failed"}"#.to_string(),
        )]);
        set_platform_base(&state, "gh", &base).await;
        let processed = state.process_git_transitions_once().await.unwrap();
        assert_eq!(processed, 1);
        let session = crate::events::fetch_session(&state.pool, &id)
            .await
            .unwrap();
        assert_eq!(session.status, "失败");
        assert_eq!(session.fd_merge_state, "");
        assert!(state
            .session_events(&id)
            .await
            .unwrap()
            .iter()
            .any(|event| event.kind == "error" && event.body.contains("合入失败")));

        // A concurrent update leaving the row unclaimed is ignored.
        sqlx::query("UPDATE chat_sessions SET status = '待验收', fd_merge_state = 'creating_pr' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("CREATE TRIGGER block_pr_update BEFORE UPDATE OF fd_pr_url ON chat_sessions WHEN OLD.fd_pr_url = '' BEGIN SELECT RAISE(IGNORE); END")
            .execute(&state.pool)
            .await
            .unwrap();
        let (base, _requests) = serve_sequence(vec![(
            "201 Created",
            r#"{"html_url":"http://example.invalid/pull/11","number":11}"#.to_string(),
        )]);
        set_platform_base(&state, "gh", &base).await;
        let processed = state.process_git_transitions_once().await.unwrap();
        assert_eq!(processed, 0);
        sqlx::query("DROP TRIGGER block_pr_update")
            .execute(&state.pool)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn merge_and_cleanup_reject_unknown_nodes_and_unbound_projects() {
        let (state, _cipher) = git_test_state().await;
        let id = merge_ready_session(&state, "docs", "待验收").await;
        sqlx::query("UPDATE chat_sessions SET node = 'ghost', fd_node_id = 'ghost' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        assert!(state
            .merge_session(&id, MergeRequest::default())
            .await
            .unwrap_err()
            .to_string()
            .contains("节点 ghost 不存在"));
        assert!(state
            .cleanup_worktree(&id, CleanupRequest::default())
            .await
            .unwrap_err()
            .to_string()
            .contains("节点 ghost 不存在"));

        sqlx::query("UPDATE chat_sessions SET node = 'devbox', fd_node_id = 'devbox', project_id = 'ghost' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        assert!(state
            .cleanup_worktree(&id, CleanupRequest::default())
            .await
            .unwrap_err()
            .to_string()
            .contains("不能清理工作目录"));

        sqlx::query("INSERT INTO projects (id, name, environments, git_platform_id, git_repo, base_branch, defaults, merge_strategy, created_at, updated_at) VALUES ('empty', 'Empty', '[\"准入环境\"]', 'gh', '', 'main', '{}', 'pr_manual', 1, 1)")
            .execute(&state.pool)
            .await
            .unwrap();
        let empty = merge_ready_session(&state, "empty", "待验收").await;
        assert!(state
            .cleanup_worktree(&empty, CleanupRequest::default())
            .await
            .unwrap_err()
            .to_string()
            .contains("不能清理工作目录"));
    }

    #[tokio::test]
    async fn command_results_without_a_session_id_are_ignored() {
        let (state, _cipher) = git_test_state().await;
        for kind in [
            protocol::COMMAND_GIT_PUSH_BRANCH,
            protocol::COMMAND_GIT_LOCAL_MERGE,
            protocol::COMMAND_WORKTREE_CLEANUP,
        ] {
            queue_report(&state, kind, "{}", true, "ignored").await;
            queue_report(&state, kind, "{}", false, "ignored").await;
        }
    }

    #[tokio::test]
    async fn creating_pr_handles_empty_titles_and_broken_credentials() {
        let (state, _cipher) = git_test_state().await;
        let id = merge_ready_session(&state, "docs", "待验收").await;
        sqlx::query(
            "UPDATE chat_sessions SET title = '', fd_merge_state = 'creating_pr' WHERE id = ?1",
        )
        .bind(&id)
        .execute(&state.pool)
        .await
        .unwrap();
        let (base, _requests) = serve_sequence(vec![
            (
                "201 Created",
                r#"{"html_url":"http://example.invalid/pull/12","number":12}"#.to_string(),
            ),
            (
                "200 OK",
                r#"{"merged":false,"state":"open","html_url":"http://example.invalid/pull/12"}"#
                    .to_string(),
            ),
        ]);
        set_platform_base(&state, "gh", &base).await;
        assert_eq!(state.process_git_transitions_once().await.unwrap(), 1);

        sqlx::query(
            "UPDATE chat_sessions SET fd_merge_state = 'creating_pr', fd_pr_url = '' WHERE id = ?1",
        )
        .bind(&id)
        .execute(&state.pool)
        .await
        .unwrap();
        sqlx::query("UPDATE git_platforms SET credential_enc = 'v1:garbage' WHERE id = 'gh'")
            .execute(&state.pool)
            .await
            .unwrap();
        assert_eq!(state.process_git_transitions_once().await.unwrap(), 1);
        let session = crate::events::fetch_session(&state.pool, &id)
            .await
            .unwrap();
        assert_eq!(session.status, "失败");
        assert_eq!(session.fd_merge_state, "");
    }

    #[tokio::test]
    async fn poll_merged_uses_fallback_node_and_skips_cleanup_without_work_dir() {
        let (state, _cipher) = git_test_state().await;
        let id = merge_ready_session(&state, "docs", "待验收").await;
        sqlx::query("UPDATE chat_sessions SET fd_merge_state = 'pr_open', fd_pr_url = 'http://example.invalid/pull/7', fd_node_id = '', node = 'devbox', work_dir = '' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        let commands_before: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM node_commands WHERE kind = ?1")
                .bind(protocol::COMMAND_WORKTREE_CLEANUP)
                .fetch_one(&state.pool)
                .await
                .unwrap();
        let (base, _requests) = serve_sequence(vec![(
            "200 OK",
            r#"{"merged":true,"state":"closed","html_url":"http://example.invalid/pull/7"}"#
                .to_string(),
        )]);
        set_platform_base(&state, "gh", &base).await;
        assert_eq!(state.process_git_transitions_once().await.unwrap(), 1);
        let commands_after: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM node_commands WHERE kind = ?1")
                .bind(protocol::COMMAND_WORKTREE_CLEANUP)
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(commands_before, commands_after);
        let session = crate::events::fetch_session(&state.pool, &id)
            .await
            .unwrap();
        assert_eq!(session.status, "已完成");
        assert_eq!(session.fd_merge_state, "");
        assert!(state
            .session_events(&id)
            .await
            .unwrap()
            .iter()
            .any(|event| event.body.contains("无需清理工作目录")));
        // A merge with no work_dir must not block later cleanup forever.
        let merged_again = state
            .merge_session(&id, MergeRequest { strategy: None })
            .await
            .unwrap_err()
            .to_string();
        assert!(merged_again.contains("尚未建立工作目录"));
        assert!(!merged_again.contains("已有进行中的合入/清理操作"));

        sqlx::query("UPDATE chat_sessions SET status = '待验收', fd_merge_state = 'pr_open', fd_pr_url = 'http://example.invalid/pull/7', fd_node_id = '', node = 'devbox', work_dir = '/work/docs/sess' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        let (base, _requests) = serve_sequence(vec![(
            "200 OK",
            r#"{"merged":true,"state":"closed","html_url":"http://example.invalid/pull/7"}"#
                .to_string(),
        )]);
        set_platform_base(&state, "gh", &base).await;
        assert_eq!(state.process_git_transitions_once().await.unwrap(), 1);
        let (node, kind): (String, String) =
            sqlx::query_as("SELECT node_name, kind FROM node_commands ORDER BY id DESC LIMIT 1")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(node, "devbox");
        assert_eq!(kind, protocol::COMMAND_WORKTREE_CLEANUP);
    }
    #[tokio::test]
    async fn command_results_handle_pending_permissions_and_previous_failures() {
        let state = joined().await;
        ready_opencode(&state).await;
        let created = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "m".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        let id = created.session.id.clone();
        sqlx::query(
            "INSERT INTO permission_requests (request_id, node_name, session_id, title, tool_name, options, status, decision, created_at, updated_at) VALUES ('r1', 'devbox', ?1, 't', 'bash', '[]', '待批准', '', 1, 1)",
        )
        .bind(&id)
        .execute(&state.pool)
        .await
        .unwrap();
        let mut connection = state.pool.acquire().await.unwrap();
        enqueue_command(
            &mut connection,
            "devbox",
            protocol::COMMAND_START_SESSION,
            &serde_json::json!({ "session_id": id }).to_string(),
            None,
        )
        .await
        .unwrap();
        drop(connection);
        let command: i64 =
            sqlx::query_scalar("SELECT id FROM node_commands ORDER BY id DESC LIMIT 1")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        report(
            &state,
            vec![CommandResult {
                id: command,
                ok: true,
                detail: "ok".to_string(),
                fd_agent_session_id: None,
                fd_work_dir: None,
                fd_base_commit: None,
                fd_work_branch: None,
            }],
        )
        .await;
        let status: String = sqlx::query_scalar("SELECT status FROM chat_sessions WHERE id = ?1")
            .bind(&id)
            .fetch_one(&state.pool)
            .await
            .unwrap();
        assert_eq!(status, "等你决定");

        sqlx::query("DELETE FROM permission_requests WHERE session_id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE chat_sessions SET status = '失败' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        let mut connection = state.pool.acquire().await.unwrap();
        enqueue_command(
            &mut connection,
            "devbox",
            protocol::COMMAND_START_SESSION,
            &serde_json::json!({ "session_id": id }).to_string(),
            None,
        )
        .await
        .unwrap();
        drop(connection);
        let command: i64 =
            sqlx::query_scalar("SELECT id FROM node_commands ORDER BY id DESC LIMIT 1")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        report(
            &state,
            vec![CommandResult {
                id: command,
                ok: true,
                detail: "ok".to_string(),
                fd_agent_session_id: None,
                fd_work_dir: None,
                fd_base_commit: None,
                fd_work_branch: None,
            }],
        )
        .await;
        let status: String = sqlx::query_scalar("SELECT status FROM chat_sessions WHERE id = ?1")
            .bind(&id)
            .fetch_one(&state.pool)
            .await
            .unwrap();
        assert_eq!(status, "失败");
    }

    #[tokio::test]
    async fn command_reports_tolerate_git_transition_errors() {
        let (state, _cipher) = git_test_state().await;
        sqlx::query("DROP TABLE git_platforms")
            .execute(&state.pool)
            .await
            .unwrap();
        let response = state
            .report_commands(
                CommandResultRequest {
                    node_name: "devbox".to_string(),
                    results: Vec::new(),
                },
                "fp",
            )
            .await
            .unwrap();
        assert!(response.ok);
    }

    #[tokio::test]
    async fn reported_workdir_events_persist_workspace_metadata() {
        let state = joined().await;
        ready_opencode(&state).await;
        let created = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "m".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        let id = created.session.id;
        state
            .report_events(
                protocol::SessionEventReport {
                    node_name: "devbox".to_string(),
                    session_id: "unknown".to_string(),
                    events: vec![protocol::SessionEventInput {
                        kind: "tool".to_string(),
                        body: "工作区已准备".to_string(),
                        tool_name: "fd.workdir".to_string(),
                        tool_detail:
                            r#"{"work_dir":"/tmp/wd","base_commit":"abc123","work_branch":"fd/x"}"#
                                .to_string(),
                        fd_chat_session_id: id.clone(),
                    }],
                },
                "fp",
            )
            .await
            .unwrap();
        let session = crate::events::fetch_session(&state.pool, &id)
            .await
            .unwrap();
        assert_eq!(session.work_dir, "/tmp/wd");
        assert_eq!(session.base_commit, "abc123");
        assert_eq!(session.fd_work_branch, "fd/x");
    }

    #[tokio::test]
    async fn handoff_validates_targets_and_builds_context_fallbacks() {
        let (state, _cipher) = git_test_state().await;
        sqlx::query(
            "INSERT INTO nodes (fingerprint, name, last_seen, environment) VALUES ('fp2', 'other', ?1, '准入环境')",
        )
        .bind(crate::auth::unix_seconds())
        .execute(&state.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO providers (name, endpoint, default_model, models) VALUES ('openrouter', 'https://x', 'm1', '[\"m1\"]')",
        )
        .execute(&state.pool)
        .await
        .unwrap();
        let created = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "开始".to_string(),
                project_id: "docs".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        let old_id = created.session.id.clone();
        sqlx::query("UPDATE chat_sessions SET model_provider = 'openrouter', fd_node_id = '', fd_work_branch = '', work_dir = '', base_commit = '' WHERE id = ?1")
            .bind(&old_id)
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO session_events (session_id, kind, body, created_at) VALUES (?1, 'user', '旧问题', 1), (?1, 'agent', '旧回答', 2)",
        )
        .bind(&old_id)
        .execute(&state.pool)
        .await
        .unwrap();
        let handoff = state
            .handoff_session(
                &old_id,
                HandoffRequest {
                    project_id: String::new(),
                    node: "other".to_string(),
                    environment: String::new(),
                    message: String::new(),
                },
            )
            .await
            .unwrap();
        assert!(handoff.session.title.contains("续自"));
        assert_eq!(handoff.session.node, "other");

        let with_message = state
            .handoff_session(
                &old_id,
                HandoffRequest {
                    project_id: "docs".to_string(),
                    node: "other".to_string(),
                    environment: String::new(),
                    message: "继续处理".to_string(),
                },
            )
            .await
            .unwrap();
        assert_eq!(with_message.session.project_id, "docs");

        let empty_node = state
            .handoff_session(
                &old_id,
                HandoffRequest {
                    project_id: String::new(),
                    node: " ".to_string(),
                    environment: String::new(),
                    message: String::new(),
                },
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(empty_node.contains("目标节点不能为空"));

        let missing_node = state
            .handoff_session(
                &old_id,
                HandoffRequest {
                    project_id: String::new(),
                    node: "ghost".to_string(),
                    environment: String::new(),
                    message: String::new(),
                },
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(missing_node.contains("节点 ghost 不存在"));

        sqlx::query(
            "INSERT INTO nodes (fingerprint, name, last_seen, environment) VALUES ('fp3', 'sleepy', 1, '准入环境'), ('fp4', 'labnode', ?1, 'lab')",
        )
        .bind(crate::auth::unix_seconds())
        .execute(&state.pool)
        .await
        .unwrap();
        let offline = state
            .handoff_session(
                &old_id,
                HandoffRequest {
                    project_id: String::new(),
                    node: "sleepy".to_string(),
                    environment: String::new(),
                    message: String::new(),
                },
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(offline.contains("当前离线"));
        let wrong_env = state
            .handoff_session(
                &old_id,
                HandoffRequest {
                    project_id: String::new(),
                    node: "labnode".to_string(),
                    environment: "准入环境".to_string(),
                    message: String::new(),
                },
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(wrong_env.contains("不属于环境"));
    }

    #[tokio::test]
    async fn session_creation_and_resume_cover_defaults_missing_project_and_ssh_context() {
        let (state, _cipher) = git_test_state().await;
        sqlx::query("UPDATE projects SET defaults = '{\"agent\":\"opencode\"}' WHERE id = 'docs'")
            .execute(&state.pool)
            .await
            .unwrap();
        let created = state
            .create_session(SessionCreateRequest {
                project_id: "docs".to_string(),
                message: "m".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(created.session.agent, "opencode");
        let id = created.session.id.clone();
        sqlx::query("UPDATE chat_sessions SET project_id = 'ghost' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        state
            .resume_session(SessionResumeRequest {
                session_id: id.clone(),
                fd_node: String::new(),
                fd_agent: String::new(),
                fd_message: "继续".to_string(),
            })
            .await
            .unwrap();
        sqlx::query("UPDATE chat_sessions SET project_id = 'docs' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE git_platforms SET clone_protocol = 'ssh' WHERE id = 'gh'")
            .execute(&state.pool)
            .await
            .unwrap();
        state
            .resume_session(SessionResumeRequest {
                session_id: id,
                fd_node: String::new(),
                fd_agent: String::new(),
                fd_message: "再继续".to_string(),
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn sync_branch_rejects_missing_workdirs_nodes_and_platforms() {
        let (state, _cipher) = git_test_state().await;
        let created = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "m".to_string(),
                project_id: "docs".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        let id = created.session.id;
        sqlx::query("UPDATE chat_sessions SET status = '待验收' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        let error = state
            .sync_session_branch(&id)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("还没有工作目录"));
        sqlx::query("UPDATE chat_sessions SET work_dir = '/tmp/wd', fd_node_id = '' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        state.sync_session_branch(&id).await.unwrap();
        sqlx::query("UPDATE chat_sessions SET fd_node_id = 'ghost' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        let error = state
            .sync_session_branch(&id)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("节点 ghost 不存在"));
        sqlx::query("UPDATE chat_sessions SET fd_node_id = 'devbox' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE nodes SET last_seen = 1 WHERE name = 'devbox'")
            .execute(&state.pool)
            .await
            .unwrap();
        let error = state
            .sync_session_branch(&id)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("当前离线"));
        sqlx::query("UPDATE nodes SET last_seen = ?1 WHERE name = 'devbox'")
            .bind(crate::auth::unix_seconds())
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE projects SET git_repo = '' WHERE id = 'docs'")
            .execute(&state.pool)
            .await
            .unwrap();
        let error = state
            .sync_session_branch(&id)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("不能同步主分支"));
        sqlx::query("UPDATE projects SET git_repo = 'acme/docs', git_platform_id = 'missing' WHERE id = 'docs'")
            .execute(&state.pool)
            .await
            .unwrap();
        let error = state
            .sync_session_branch(&id)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("不能同步主分支"));
    }

    #[tokio::test]
    async fn merge_rejects_deleted_project_rows() {
        let (state, _cipher) = git_test_state().await;
        let id = merge_ready_session(&state, "docs", "待验收").await;
        sqlx::query("UPDATE chat_sessions SET project_id = 'ghost' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        let error = state
            .merge_session(&id, MergeRequest::default())
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("项目不存在，不能合入"));
    }

    #[tokio::test]
    async fn resume_falls_back_to_node_column_and_reports_missing_nodes() {
        let (state, _cipher) = git_test_state().await;
        let created = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "m".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        let id = created.session.id;
        sqlx::query("UPDATE chat_sessions SET fd_node_id = '' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        state
            .resume_session(SessionResumeRequest {
                session_id: id.clone(),
                fd_node: String::new(),
                fd_agent: String::new(),
                fd_message: "继续".to_string(),
            })
            .await
            .unwrap();
        sqlx::query("UPDATE chat_sessions SET node = 'ghost', fd_node_id = 'ghost' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        let error = state
            .resume_session(SessionResumeRequest {
                session_id: id,
                fd_node: String::new(),
                fd_agent: String::new(),
                fd_message: "继续".to_string(),
            })
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("节点 ghost 不存在"));
    }

    #[tokio::test]
    async fn plan_report_falls_back_to_agent_id_and_fills_direct_completion() {
        let state = joined().await;
        ready_opencode(&state).await;
        let created = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "m".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        let id = created.session.id;
        sqlx::query("UPDATE chat_sessions SET agent_session_id = 'agent-x' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        state
            .report_plan(
                protocol::PlanReportRequest {
                    node_name: "devbox".to_string(),
                    session_id: "agent-x".to_string(),
                    fd_chat_session_id: String::new(),
                    entries: vec![protocol::PlanReportEntry {
                        content: "直接完成".to_string(),
                        status: "completed".to_string(),
                        priority: String::new(),
                    }],
                },
                "fp",
            )
            .await
            .unwrap();
        let steps = state.session_steps(&id).await.unwrap();
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].status, "completed");
        assert!(steps[0].started_at.is_some());
    }

    #[tokio::test]
    async fn handoff_without_prior_events_skips_conversation_summary() {
        let (state, _cipher) = git_test_state().await;
        sqlx::query(
            "INSERT INTO nodes (fingerprint, name, last_seen, environment) VALUES ('fp9', 'other', ?1, '准入环境')",
        )
        .bind(crate::auth::unix_seconds())
        .execute(&state.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO chat_sessions (id, title, environment, status, node, created_at, updated_at) VALUES ('quiet', '安静会话', '准入环境', '待验收', 'devbox', 1, 1)",
        )
        .execute(&state.pool)
        .await
        .unwrap();
        let handoff = state
            .handoff_session(
                "quiet",
                HandoffRequest {
                    project_id: String::new(),
                    node: "other".to_string(),
                    environment: String::new(),
                    message: String::new(),
                },
            )
            .await
            .unwrap();
        assert!(handoff.session.title.contains("续自"));
    }

    #[tokio::test]
    async fn git_sync_result_without_session_id_is_ignored_and_workdir_bad_json_is_skipped() {
        let state = joined().await;
        ready_opencode(&state).await;
        let created = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "m".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        let id = created.session.id;
        let mut connection = state.pool.acquire().await.unwrap();
        enqueue_command(
            &mut connection,
            "devbox",
            protocol::COMMAND_GIT_SYNC,
            &serde_json::json!({ "session_id": id }).to_string(),
            None,
        )
        .await
        .unwrap();
        drop(connection);
        let delivered = state.heartbeat(heartbeat("devbox"), "fp").await.unwrap();
        let sync_id = delivered
            .commands
            .iter()
            .find(|command| command.kind == protocol::COMMAND_GIT_SYNC)
            .unwrap()
            .id;
        report(
            &state,
            vec![CommandResult {
                id: sync_id,
                ok: false,
                detail: "同步失败".to_string(),
                fd_agent_session_id: None,
                fd_work_dir: None,
                fd_base_commit: None,
                fd_work_branch: None,
            }],
        )
        .await;
        let mut connection = state.pool.acquire().await.unwrap();
        enqueue_command(
            &mut connection,
            "devbox",
            protocol::COMMAND_GIT_SYNC,
            "{}",
            None,
        )
        .await
        .unwrap();
        drop(connection);
        let delivered = state.heartbeat(heartbeat("devbox"), "fp").await.unwrap();
        let empty_id = delivered
            .commands
            .iter()
            .find(|command| command.kind == protocol::COMMAND_GIT_SYNC)
            .unwrap()
            .id;
        report(
            &state,
            vec![CommandResult {
                id: empty_id,
                ok: true,
                detail: "无会话".to_string(),
                fd_agent_session_id: None,
                fd_work_dir: None,
                fd_base_commit: None,
                fd_work_branch: None,
            }],
        )
        .await;
        state
            .report_events(
                protocol::SessionEventReport {
                    node_name: "devbox".to_string(),
                    session_id: "unknown".to_string(),
                    events: vec![protocol::SessionEventInput {
                        kind: "tool".to_string(),
                        body: "坏元数据".to_string(),
                        tool_name: "fd.workdir".to_string(),
                        tool_detail: "not-json".to_string(),
                        fd_chat_session_id: id,
                    }],
                },
                "fp",
            )
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn mark_session_done_validates_and_completes() {
        let (state, _cipher) = git_test_state().await;
        assert!(state.mark_session_done("missing").await.is_err());
        let created = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "m".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        let id = created.session.id;
        sqlx::query("UPDATE chat_sessions SET status = '在跑' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        let error = state.mark_session_done(&id).await.unwrap_err().to_string();
        assert!(error.contains("正在执行"));
        sqlx::query("UPDATE chat_sessions SET status = '等你决定' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        let error = state.mark_session_done(&id).await.unwrap_err().to_string();
        assert!(error.contains("权限请求"));
        sqlx::query("UPDATE chat_sessions SET status = '待验收', fd_switch_state = '切换模型' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        let error = state.mark_session_done(&id).await.unwrap_err().to_string();
        assert!(error.contains("正在切换模型"), "{error}");
        sqlx::query("UPDATE chat_sessions SET fd_switch_state = '' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE chat_sessions SET status = '待验收' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        let done = state.mark_session_done(&id).await.unwrap();
        assert_eq!(done.status, "已完成");
    }

    #[tokio::test]
    async fn switch_model_validates_needs_provider_and_reports_events() {
        let state = joined_with_environment().await;
        ready_opencode(&state).await;
        set_default_environment(&state, "准入环境").await;
        sqlx::query(
            "INSERT INTO providers (name, endpoint, default_model, models, credential_hint) VALUES ('openrouter', 'https://example.invalid', 'm1', '[\"m1\",\"m2\"]', '')",
        )
        .execute(&state.pool)
        .await
        .unwrap();
        let created = state
            .create_session(SessionCreateRequest {
                title: "换模型".to_string(),
                node: "devbox".to_string(),
                agent: "opencode".to_string(),
                provider: "openrouter".to_string(),
                model: "m1".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        let session_id = created.session.id.clone();
        let running = state
            .switch_model(
                &session_id,
                SwitchModelRequest {
                    model: "m2".to_string(),
                    provider: String::new(),
                },
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(running.contains("正在运行"), "{running}");
        sqlx::query("UPDATE chat_sessions SET status = '待验收' WHERE id = ?1")
            .bind(&session_id)
            .execute(&state.pool)
            .await
            .unwrap();
        let missing_provider = state
            .switch_model(
                &session_id,
                SwitchModelRequest {
                    model: "m2".to_string(),
                    provider: "nope".to_string(),
                },
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(
            missing_provider.contains("提供商 nope"),
            "{missing_provider}"
        );
        state
            .switch_model(
                &session_id,
                SwitchModelRequest {
                    model: String::new(),
                    provider: "openrouter".to_string(),
                },
            )
            .await
            .unwrap();
        let (state_value, model): (String, String) =
            sqlx::query_as("SELECT fd_switch_state, model FROM chat_sessions WHERE id = ?1")
                .bind(&session_id)
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(state_value, "切换模型");
        assert_eq!(model, "m1");
        let blocked_resume = state
            .resume_session(SessionResumeRequest {
                session_id: session_id.clone(),
                fd_node: "devbox".to_string(),
                fd_agent: "opencode".to_string(),
                fd_message: "继续".to_string(),
            })
            .await
            .unwrap_err()
            .to_string();
        assert!(blocked_resume.contains("正在切换模型"), "{blocked_resume}");
        let busy = state
            .switch_model(
                &session_id,
                SwitchModelRequest {
                    model: "m2".to_string(),
                    provider: String::new(),
                },
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(busy.contains("正在切换模型"), "{busy}");
        let (command_id, kind): (i64, String) =
            sqlx::query_as("SELECT id, kind FROM node_commands ORDER BY id DESC LIMIT 1")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(kind, protocol::COMMAND_SWITCH_MODEL);
        state
            .report_commands(
                CommandResultRequest {
                    node_name: "devbox".to_string(),
                    results: vec![CommandResult {
                        id: command_id,
                        ok: true,
                        detail: "模型已切换（重启恢复）：m1".to_string(),
                        fd_agent_session_id: Some("agent-s1".to_string()),
                        fd_work_dir: None,
                        fd_base_commit: None,
                        fd_work_branch: None,
                    }],
                },
                "fp",
            )
            .await
            .unwrap();
        let (switch_state, model): (String, String) =
            sqlx::query_as("SELECT fd_switch_state, model FROM chat_sessions WHERE id = ?1")
                .bind(&session_id)
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(switch_state, "");
        assert_eq!(model, "m1");
        let events: Vec<(String, String)> = sqlx::query_as(
            "SELECT kind, body FROM session_events WHERE session_id = ?1 ORDER BY id",
        )
        .bind(&session_id)
        .fetch_all(&state.pool)
        .await
        .unwrap();
        assert!(events
            .iter()
            .any(|(kind, body)| kind == "tool" && body.contains("已切换模型：openrouter / m1")));
        // A failed switch marks the session failed and records the error.
        sqlx::query("UPDATE chat_sessions SET status = '待验收' WHERE id = ?1")
            .bind(&session_id)
            .execute(&state.pool)
            .await
            .unwrap();
        state
            .switch_model(
                &session_id,
                SwitchModelRequest {
                    model: "m2".to_string(),
                    provider: "openrouter".to_string(),
                },
            )
            .await
            .unwrap();
        let failed_command: (i64, String) =
            sqlx::query_as("SELECT id, kind FROM node_commands ORDER BY id DESC LIMIT 1")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(failed_command.1, protocol::COMMAND_SWITCH_MODEL);
        state
            .report_commands(
                CommandResultRequest {
                    node_name: "devbox".to_string(),
                    results: vec![CommandResult {
                        id: failed_command.0,
                        ok: false,
                        detail: "agent rejected the model switch".to_string(),
                        fd_agent_session_id: None,
                        fd_work_dir: None,
                        fd_base_commit: None,
                        fd_work_branch: None,
                    }],
                },
                "fp",
            )
            .await
            .unwrap();
        let (status, switch_state): (String, String) =
            sqlx::query_as("SELECT status, fd_switch_state FROM chat_sessions WHERE id = ?1")
                .bind(&session_id)
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(status, "失败");
        assert_eq!(switch_state, "");
        let error: String = sqlx::query_scalar(
            "SELECT body FROM session_events WHERE session_id = ?1 AND kind = 'error' ORDER BY id DESC LIMIT 1",
        )
        .bind(&session_id)
        .fetch_one(&state.pool)
        .await
        .unwrap();
        assert_eq!(error, "agent rejected the model switch");
    }

    #[tokio::test]
    async fn switch_model_without_provider_reports_plain_model_and_requires_one() {
        let state = joined_with_environment().await;
        ready_opencode(&state).await;
        set_default_environment(&state, "准入环境").await;
        let created = state
            .create_session(SessionCreateRequest {
                title: "无提供商换模型".to_string(),
                node: "devbox".to_string(),
                agent: "opencode".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        let session_id = created.session.id.clone();
        sqlx::query("UPDATE chat_sessions SET status = '待验收' WHERE id = ?1")
            .bind(&session_id)
            .execute(&state.pool)
            .await
            .unwrap();
        let missing_model = state
            .switch_model(
                &session_id,
                SwitchModelRequest {
                    model: String::new(),
                    provider: String::new(),
                },
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(missing_model.contains("请选择模型"), "{missing_model}");
        state
            .switch_model(
                &session_id,
                SwitchModelRequest {
                    model: "m3".to_string(),
                    provider: String::new(),
                },
            )
            .await
            .unwrap();
        let (command_id, _): (i64, String) =
            sqlx::query_as("SELECT id, kind FROM node_commands ORDER BY id DESC LIMIT 1")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        state
            .report_commands(
                CommandResultRequest {
                    node_name: "devbox".to_string(),
                    results: vec![CommandResult {
                        id: command_id,
                        ok: true,
                        detail: "模型已切换：m3".to_string(),
                        fd_agent_session_id: Some("agent-s3".to_string()),
                        fd_work_dir: None,
                        fd_base_commit: None,
                        fd_work_branch: None,
                    }],
                },
                "fp",
            )
            .await
            .unwrap();
        let body: String = sqlx::query_scalar(
            "SELECT body FROM session_events WHERE session_id = ?1 AND kind = 'tool' ORDER BY id DESC LIMIT 1",
        )
        .bind(&session_id)
        .fetch_one(&state.pool)
        .await
        .unwrap();
        assert_eq!(body, "已切换模型：m3");
        // A malformed report with no session id is ignored rather than touching
        // an unrelated row.
        for kind in [
            protocol::COMMAND_SWITCH_MODEL,
            protocol::COMMAND_SWITCH_AGENT,
        ] {
            let inserted = sqlx::query(
                "INSERT INTO node_commands (node_name, kind, payload, status, created_at, updated_at) VALUES ('devbox', ?1, '{}', '待下发', 1, 1)",
            )
            .bind(kind)
            .execute(&state.pool)
            .await
            .unwrap();
            state
                .report_commands(
                    CommandResultRequest {
                        node_name: "devbox".to_string(),
                        results: vec![CommandResult {
                            id: inserted.last_insert_rowid(),
                            ok: true,
                            detail: "ignored".to_string(),
                            fd_agent_session_id: None,
                            fd_work_dir: None,
                            fd_base_commit: None,
                            fd_work_branch: None,
                        }],
                    },
                    "fp",
                )
                .await
                .unwrap();
        }
    }

    #[tokio::test]
    async fn switch_agent_builds_summary_resets_steps_and_requires_available_agent() {
        let state = joined_with_environment().await;
        sqlx::query(
            "INSERT INTO providers (name, endpoint, default_model, models, credential_hint) VALUES ('openrouter', 'https://example.invalid', 'm1', '[\"m1\"]', '')",
        )
        .execute(&state.pool)
        .await
        .unwrap();
        state
            .report_agents(
                protocol::AgentReportRequest {
                    node_name: "devbox".to_string(),
                    agents: vec![
                        AgentProbe {
                            id: "opencode".to_string(),
                            name: "OpenCode".to_string(),
                            status: protocol::PROBE_READY.to_string(),
                            fd_node: "devbox".to_string(),
                            fd_reason: None,
                        },
                        AgentProbe {
                            id: "amp".to_string(),
                            name: "Amp".to_string(),
                            status: protocol::PROBE_READY.to_string(),
                            fd_node: "devbox".to_string(),
                            fd_reason: None,
                        },
                    ],
                },
                "fp",
            )
            .await
            .unwrap();
        set_default_environment(&state, "准入环境").await;
        let created = state
            .create_session(SessionCreateRequest {
                title: "换 agent".to_string(),
                node: "devbox".to_string(),
                agent: "opencode".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        let session_id = created.session.id.clone();
        let running = state
            .switch_agent(
                &session_id,
                SwitchAgentRequest {
                    agent: "amp".to_string(),
                    message: String::new(),
                },
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(running.contains("正在运行"), "{running}");
        sqlx::query("UPDATE chat_sessions SET status = '待验收' WHERE id = ?1")
            .bind(&session_id)
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO session_steps (session_id, seq, title, status) VALUES (?1, 1, 'step', 'completed')")
            .bind(&session_id)
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE chat_sessions SET fd_flow = 'flow', fd_step_current = 'step', fd_step_done = 1, fd_step_total = 1 WHERE id = ?1")
            .bind(&session_id)
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO permission_requests (request_id, node_name, session_id, title, status, created_at, updated_at) VALUES ('r1', 'devbox', ?1, '写文件', '待批准', 1, 1)",
        )
        .bind(&session_id)
        .execute(&state.pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO session_events (session_id, kind, body, created_at) VALUES (?1, 'agent', '第一答', 1)")
            .bind(&session_id)
            .execute(&state.pool)
            .await
            .unwrap();
        let unknown_agent = state
            .switch_agent(
                &session_id,
                SwitchAgentRequest {
                    agent: "missing".to_string(),
                    message: String::new(),
                },
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(
            unknown_agent.contains("没有可用的 missing"),
            "{unknown_agent}"
        );
        let empty_agent = state
            .switch_agent(
                &session_id,
                SwitchAgentRequest {
                    agent: String::new(),
                    message: String::new(),
                },
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(empty_agent.contains("请选择 agent"), "{empty_agent}");
        state
            .switch_agent(
                &session_id,
                SwitchAgentRequest {
                    agent: "amp".to_string(),
                    message: "继续".to_string(),
                },
            )
            .await
            .unwrap();
        let (agent, switch_state): (String, String) =
            sqlx::query_as("SELECT agent, fd_switch_state FROM chat_sessions WHERE id = ?1")
                .bind(&session_id)
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(agent, "opencode");
        assert_eq!(switch_state, "切换 agent");
        let permission_status: String =
            sqlx::query_scalar("SELECT status FROM permission_requests WHERE request_id = 'r1'")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(permission_status, "已过期");
        let (command_id, kind, payload): (i64, String, String) =
            sqlx::query_as("SELECT id, kind, payload FROM node_commands ORDER BY id DESC LIMIT 1")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(kind, protocol::COMMAND_SWITCH_AGENT);
        let payload: serde_json::Value = serde_json::from_str(&payload).unwrap();
        assert_eq!(payload["agent"], "amp");
        let context = payload["fd_message"].as_str().unwrap();
        assert!(context.contains("同节点切换 agent"), "{context}");
        assert!(context.contains("第一答"), "{context}");
        assert!(context.contains("继续"), "{context}");
        state
            .report_commands(
                CommandResultRequest {
                    node_name: "devbox".to_string(),
                    results: vec![CommandResult {
                        id: command_id,
                        ok: true,
                        detail: "已切换 agent：amp".to_string(),
                        fd_agent_session_id: Some("agent-new".to_string()),
                        fd_work_dir: Some("/tmp/w".to_string()),
                        fd_base_commit: None,
                        fd_work_branch: None,
                    }],
                },
                "fp",
            )
            .await
            .unwrap();
        let (agent, agent_session, switch_state, flow, current, done, total, status): (
            String,
            String,
            String,
            String,
            String,
            i64,
            i64,
            String,
        ) = sqlx::query_as(
            "SELECT agent, agent_session_id, fd_switch_state, fd_flow, fd_step_current, fd_step_done, fd_step_total, status FROM chat_sessions WHERE id = ?1",
        )
        .bind(&session_id)
        .fetch_one(&state.pool)
        .await
        .unwrap();
        assert_eq!(agent, "amp");
        assert_eq!(agent_session, "agent-new");
        assert_eq!(switch_state, "");
        assert_eq!(flow, "");
        assert_eq!(current, "");
        assert_eq!((done, total), (0, 0));
        assert_eq!(status, "待验收");
        let steps: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM session_steps WHERE session_id = ?1")
                .bind(&session_id)
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(steps, 0);
        let tool: String = sqlx::query_scalar(
            "SELECT body FROM session_events WHERE session_id = ?1 AND kind = 'tool' ORDER BY id DESC LIMIT 1",
        )
        .bind(&session_id)
        .fetch_one(&state.pool)
        .await
        .unwrap();
        assert!(tool.contains("已切换 agent：amp"), "{tool}");
        // A failed switch marks the session failed and leaves the error visible.
        state
            .switch_agent(
                &session_id,
                SwitchAgentRequest {
                    agent: "opencode".to_string(),
                    message: String::new(),
                },
            )
            .await
            .unwrap();
        let (failed_id, _): (i64, String) =
            sqlx::query_as("SELECT id, kind FROM node_commands ORDER BY id DESC LIMIT 1")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        state
            .report_commands(
                CommandResultRequest {
                    node_name: "devbox".to_string(),
                    results: vec![CommandResult {
                        id: failed_id,
                        ok: false,
                        detail: "switch agent failed: boom".to_string(),
                        fd_agent_session_id: None,
                        fd_work_dir: None,
                        fd_base_commit: None,
                        fd_work_branch: None,
                    }],
                },
                "fp",
            )
            .await
            .unwrap();
        let (status, switch_state): (String, String) =
            sqlx::query_as("SELECT status, fd_switch_state FROM chat_sessions WHERE id = ?1")
                .bind(&session_id)
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(status, "失败");
        assert_eq!(switch_state, "");
        let error: String = sqlx::query_scalar(
            "SELECT body FROM session_events WHERE session_id = ?1 AND kind = 'error' ORDER BY id DESC LIMIT 1",
        )
        .bind(&session_id)
        .fetch_one(&state.pool)
        .await
        .unwrap();
        assert_eq!(error, "switch agent failed: boom");
        assert_eq!(
            state
                .switch_agent(
                    "nope",
                    SwitchAgentRequest {
                        agent: "amp".to_string(),
                        message: String::new(),
                    },
                )
                .await
                .err()
                .map(|error| error.to_string()),
            Some("会话不存在".to_string())
        );
    }
}

#[cfg(test)]
mod issue_sync_tests {
    use super::tests::{
        heartbeat, joined_with_environment, ready_opencode, set_default_environment,
    };
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    fn serve_once(status: &str, body: &str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let status = status.to_string();
        let body = body.to_string();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 8192];
            let _ = stream.read(&mut buffer);
            let response = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
        });
        format!("http://{addr}")
    }

    async fn issue_state() -> (RuntimeState, String) {
        let state = joined_with_environment().await;
        let cipher = crate::crypto::CredentialCipher::new(&[11u8; 32]).unwrap();
        let state = state.with_cipher(cipher.clone());
        ready_opencode(&state).await;
        set_default_environment(&state, "准入环境").await;
        let sealed = cipher.encrypt("git-token").unwrap();
        sqlx::query(
            "INSERT INTO git_platforms (id, name, kind, base_url, credential_enc, credential_hint, clone_protocol, created_at, updated_at) VALUES ('gh', 'GitHub', 'github', ?1, ?2, 'ghp_…', 'https', 1, 1)",
        )
        .bind("https://github.com")
        .bind(&sealed)
        .execute(&state.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO projects (id, name, environments, git_platform_id, git_repo, base_branch, defaults, merge_strategy, created_at, updated_at) VALUES ('docs', 'Docs', '[\"准入环境\"]', 'gh', 'acme/docs', 'main', '{}', 'pr_manual', 1, 1)",
        )
        .execute(&state.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO projects (id, name, environments, defaults, created_at, updated_at) VALUES ('plain', 'Plain', '[\"准入环境\"]', '{}', 1, 1)",
        )
        .execute(&state.pool)
        .await
        .unwrap();
        (state, "docs".to_string())
    }

    #[tokio::test]
    async fn list_project_issues_validates_binding_and_replaces_snapshot() {
        let (state, project_id) = issue_state().await;
        let error = state
            .list_project_issues("plain")
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("未绑定 Git 平台与仓库"));
        assert!(state.list_project_issues("missing").await.is_err());

        let base = serve_once(
            "200 OK",
            r#"[{"number":7,"title":"修复登录","body":"详情","state":"open","labels":[{"name":"bug"}],"html_url":"https://github.com/acme/docs/issues/7"},{"number":8,"title":"PR","html_url":"u","pull_request":{}}]"#,
        );
        sqlx::query("UPDATE git_platforms SET base_url = ?1 WHERE id = 'gh'")
            .bind(&base)
            .execute(&state.pool)
            .await
            .unwrap();
        let issues = state.list_project_issues(&project_id).await.unwrap();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].number, 7);
        let stored: (i64, String, String, String) = sqlx::query_as(
            "SELECT number, title, labels, url FROM project_issues WHERE project_id = ?1",
        )
        .bind(&project_id)
        .fetch_one(&state.pool)
        .await
        .unwrap();
        assert_eq!(stored.0, 7);
        assert_eq!(stored.1, "修复登录");
        assert_eq!(stored.2, "[\"bug\"]");
        assert_eq!(stored.3, "https://github.com/acme/docs/issues/7");

        let failing = serve_once("401 Unauthorized", "denied");
        sqlx::query("UPDATE git_platforms SET base_url = ?1 WHERE id = 'gh'")
            .bind(&failing)
            .execute(&state.pool)
            .await
            .unwrap();
        assert!(state.list_project_issues(&project_id).await.is_err());
        let still: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM project_issues")
            .fetch_one(&state.pool)
            .await
            .unwrap();
        assert_eq!(still, 1);

        let empty = serve_once("200 OK", "[]");
        sqlx::query("UPDATE git_platforms SET base_url = ?1 WHERE id = 'gh'")
            .bind(&empty)
            .execute(&state.pool)
            .await
            .unwrap();
        assert!(state
            .list_project_issues(&project_id)
            .await
            .unwrap()
            .is_empty());
        let cleared: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM project_issues")
            .fetch_one(&state.pool)
            .await
            .unwrap();
        assert_eq!(cleared, 0);

        let huge = serve_once(
            "200 OK",
            r#"[{"number":18446744073709551615,"title":"big","html_url":"u"}]"#,
        );
        sqlx::query("UPDATE git_platforms SET base_url = ?1 WHERE id = 'gh'")
            .bind(&huge)
            .execute(&state.pool)
            .await
            .unwrap();
        assert!(state
            .list_project_issues(&project_id)
            .await
            .unwrap_err()
            .to_string()
            .contains("超出范围"));
    }

    #[tokio::test]
    async fn create_session_from_issue_injects_context_and_metadata() {
        let (state, project_id) = issue_state().await;
        sqlx::query(
            "INSERT INTO project_issues (project_id, number, title, body, state, labels, url, synced_at) VALUES (?1, 7, '修复登录问题', '用户无法登录', 'open', '[]', 'https://github.com/acme/docs/issues/7', 1)",
        )
        .bind(&project_id)
        .execute(&state.pool)
        .await
        .unwrap();
        let created = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                project_id: project_id.clone(),
                issue_number: 7,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(created.session.title, "#7 修复登录问题");
        assert_eq!(
            created.session.message,
            "处理 issue #7: 修复登录问题\nhttps://github.com/acme/docs/issues/7\n\n用户无法登录"
        );
        assert_eq!(created.session.fd_issue_number, 7);
        assert_eq!(
            created.session.fd_issue_url,
            "https://github.com/acme/docs/issues/7"
        );
        assert_eq!(created.session.fd_issue_title, "修复登录问题");
        assert_eq!(created.event.body, created.session.message);

        sqlx::query(
            "INSERT INTO project_issues (project_id, number, title, body, state, labels, url, synced_at) VALUES (?1, 9, '只补消息', '', 'open', '[]', 'https://github.com/acme/docs/issues/9', 1)",
        )
        .bind(&project_id)
        .execute(&state.pool)
        .await
        .unwrap();
        let second = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                project_id: project_id.clone(),
                issue_number: 9,
                title: "自定义标题".to_string(),
                message: "也看看测试".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(second.session.title, "自定义标题");
        assert_eq!(
            second.session.message,
            "处理 issue #9: 只补消息\nhttps://github.com/acme/docs/issues/9\n\n也看看测试"
        );

        let long_title = "很长".repeat(40);
        sqlx::query(
            "INSERT INTO project_issues (project_id, number, title, body, state, labels, url, synced_at) VALUES (?1, 10, ?2, '', 'open', '[]', 'https://github.com/acme/docs/issues/10', 1)",
        )
        .bind(&project_id)
        .bind(&long_title)
        .execute(&state.pool)
        .await
        .unwrap();
        let third = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                project_id: project_id.clone(),
                issue_number: 10,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(third.session.title.chars().count(), 60);
        assert!(third.session.title.starts_with("#10 "));

        assert!(state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                issue_number: 7,
                ..Default::default()
            })
            .await
            .unwrap_err()
            .to_string()
            .contains("需要先选择项目"));
        assert!(state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                project_id: project_id.clone(),
                issue_number: 404,
                ..Default::default()
            })
            .await
            .unwrap_err()
            .to_string()
            .contains("issue 不存在或尚未同步"));
        assert!(state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                project_id,
                issue_number: u64::MAX,
                ..Default::default()
            })
            .await
            .unwrap_err()
            .to_string()
            .contains("issue 不存在或尚未同步"));

        let plain = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "普通会话".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(plain.session.fd_issue_number, 0);
        assert_eq!(plain.session.fd_issue_url, "");
        assert_eq!(plain.session.fd_issue_title, "");
        assert_eq!(plain.session.title, "普通会话");
    }

    #[tokio::test]
    async fn session_archive_restore_and_delete_flow_is_guarded_and_cleans_up() {
        let root = crate::db::temp_dir("hub-session-delete");
        let state = joined_with_environment()
            .await
            .with_attachments_dir(root.clone());
        set_default_environment(&state, "准入环境").await;
        ready_opencode(&state).await;
        let created = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "待归档".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        let id = created.session.id.clone();

        // A running session cannot be archived.
        let running = state.archive_session(&id).await.unwrap_err().to_string();
        assert!(running.contains("正在执行"), "{running}");
        sqlx::query("UPDATE chat_sessions SET status = '待验收' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();

        // Pending permissions also block archiving.
        sqlx::query("INSERT INTO permission_requests (request_id, node_name, session_id, title, tool_name, options, status, created_at, updated_at) VALUES ('r1', 'devbox', ?1, '写文件', 'bash', '[]', '待批准', 1, 1)")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        let pending = state.archive_session(&id).await.unwrap_err().to_string();
        assert!(pending.contains("待处理权限"), "{pending}");
        sqlx::query("DELETE FROM permission_requests WHERE session_id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();

        // In-flight merge/switch state also blocks archiving.
        sqlx::query("UPDATE chat_sessions SET fd_merge_state = 'pushing' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        let merge = state.archive_session(&id).await.unwrap_err().to_string();
        assert!(merge.contains("进行中的操作"), "{merge}");
        sqlx::query("UPDATE chat_sessions SET fd_merge_state = '' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();

        let archived = state.archive_session(&id).await.unwrap();
        assert!(archived.archived);
        assert!(state.sessions(false).await.unwrap().is_empty());
        assert_eq!(state.sessions(true).await.unwrap().len(), 1);
        let again = state.archive_session(&id).await.unwrap_err().to_string();
        assert!(again.contains("已归档"), "{again}");

        let restored = state.restore_session(&id).await.unwrap();
        assert!(!restored.archived);
        assert_eq!(state.sessions(false).await.unwrap().len(), 1);
        // Restoring an active session is a no-op.
        assert!(!state.restore_session(&id).await.unwrap().archived);

        // Deleting an unarchived session is refused.
        let unarchived = state.delete_session(&id).await.unwrap_err().to_string();
        assert!(unarchived.contains("请先归档"), "{unarchived}");

        // Archive again, then attach rows/files and delete.
        state.archive_session(&id).await.unwrap();
        let attachment = crate::attachments::store_upload(
            &state.pool,
            &root,
            &id,
            "note.txt",
            "text/plain",
            b"hello",
        )
        .await
        .unwrap();
        sqlx::query("INSERT INTO session_events (session_id, kind, body, created_at) VALUES (?1, 'user', 'hi', 1)")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO session_steps (session_id, seq, title, status) VALUES (?1, 1, 'step', 'completed')")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO notifications (kind, title, meta, task_id) VALUES ('系统', 't', 'm', ?1)",
        )
        .bind(&id)
        .execute(&state.pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO resources (environment, id, name, address, mcp, mode, fd_sensitive, fd_session_grants, fd_kind, fd_username, fd_credential_enc, fd_credential_hint) VALUES ('准入环境', 1, 'r', 'a', 0, '只读', 0, ?1, '', '', '', '')")
            .bind(format!("other,{id}"))
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE chat_sessions SET work_dir = '/work/ws/sess' WHERE id = ?1")
            .bind(&id)
            .execute(&state.pool)
            .await
            .unwrap();

        state.delete_session(&id).await.unwrap();
        assert!(crate::events::fetch_session(&state.pool, &id)
            .await
            .is_err());
        assert!(!root.join(&attachment.id).exists());
        for table in ["session_events", "session_steps", "notifications"] {
            let column = if table == "notifications" {
                "task_id"
            } else {
                "session_id"
            };
            let count: i64 =
                sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table} WHERE {column} = ?1"))
                    .bind(&id)
                    .fetch_one(&state.pool)
                    .await
                    .unwrap();
            assert_eq!(count, 0, "{table}");
        }
        let grants: String =
            sqlx::query_scalar("SELECT fd_session_grants FROM resources WHERE id = 1")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(grants, "other");
        let (kind, stored): (String, String) =
            sqlx::query_as("SELECT kind, payload FROM node_commands ORDER BY id DESC LIMIT 1")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(kind, protocol::COMMAND_SESSION_CLEANUP);
        let payload: serde_json::Value =
            serde_json::from_str(&crate::commands::decrypt_payload(&stored, None).unwrap())
                .unwrap();
        assert_eq!(payload["fd_force_cleanup"], true);
        assert_eq!(payload["fd_work_dir"], "/work/ws/sess");

        // Deleting a session whose node row is gone still succeeds without cleanup.
        let second = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "无节点".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        sqlx::query("UPDATE chat_sessions SET status = '待验收', node = 'ghost', fd_node_id = 'ghost', work_dir = '/work/x' WHERE id = ?1")
            .bind(&second.session.id)
            .execute(&state.pool)
            .await
            .unwrap();
        state.archive_session(&second.session.id).await.unwrap();
        let before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM node_commands")
            .fetch_one(&state.pool)
            .await
            .unwrap();
        state.delete_session(&second.session.id).await.unwrap();
        let after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM node_commands")
            .fetch_one(&state.pool)
            .await
            .unwrap();
        assert_eq!(before, after);
        let ghost_detail: String = sqlx::query_scalar(
            "SELECT detail FROM audit WHERE object = ?1 AND action = '会话删除' ORDER BY id DESC LIMIT 1",
        )
        .bind(&second.session.id)
        .fetch_one(&state.pool)
        .await
        .unwrap();
        assert!(ghost_detail.contains("节点 ghost 不存在"), "{ghost_detail}");

        // A session with no node association deletes cleanly without cleanup.
        let third = state
            .create_session(SessionCreateRequest {
                agent: "opencode".to_string(),
                message: "无节点关联".to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        sqlx::query("UPDATE chat_sessions SET status = '待验收', node = '', fd_node_id = '', work_dir = '' WHERE id = ?1")
            .bind(&third.session.id)
            .execute(&state.pool)
            .await
            .unwrap();
        state.archive_session(&third.session.id).await.unwrap();
        state.delete_session(&third.session.id).await.unwrap();
        let plain_detail: String = sqlx::query_scalar(
            "SELECT detail FROM audit WHERE object = ?1 AND action = '会话删除' ORDER BY id DESC LIMIT 1",
        )
        .bind(&third.session.id)
        .fetch_one(&state.pool)
        .await
        .unwrap();
        assert_eq!(plain_detail, "已删除会话");
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn session_cleanup_command_result_is_accepted_without_a_session_row() {
        let state = joined_with_environment().await;
        let mut connection = state.pool.acquire().await.unwrap();
        enqueue_command(
            &mut connection,
            "devbox",
            protocol::COMMAND_SESSION_CLEANUP,
            r#"{"session_id":"gone"}"#,
            None,
        )
        .await
        .unwrap();
        drop(connection);
        let id: i64 = sqlx::query_scalar("SELECT id FROM node_commands ORDER BY id DESC LIMIT 1")
            .fetch_one(&state.pool)
            .await
            .unwrap();
        state
            .report_commands(
                CommandResultRequest {
                    node_name: "devbox".to_string(),
                    results: vec![CommandResult {
                        id,
                        ok: true,
                        detail: "removed:工作目录已清理".to_string(),
                        fd_agent_session_id: None,
                        fd_work_dir: None,
                        fd_base_commit: None,
                        fd_work_branch: None,
                    }],
                },
                "fp",
            )
            .await
            .unwrap();
        let status: String = sqlx::query_scalar(
            "SELECT status FROM node_commands WHERE kind = ?1 ORDER BY id DESC LIMIT 1",
        )
        .bind(protocol::COMMAND_SESSION_CLEANUP)
        .fetch_one(&state.pool)
        .await
        .unwrap();
        assert_eq!(status, crate::status::COMMAND_DONE);
    }

    #[tokio::test]
    async fn session_attachments_are_bound_and_delivered_with_commands() {
        let root = crate::db::temp_dir("hub-attachment-sessions");
        let state = joined_with_environment()
            .await
            .with_attachments_dir(root.clone());
        set_default_environment(&state, "准入环境").await;
        ready_opencode(&state).await;
        let first = crate::attachments::store_upload(
            &state.pool,
            &root,
            "",
            "note.txt",
            "text/plain",
            b"hello",
        )
        .await
        .unwrap();
        let created = state
            .create_session_with_attachments(
                SessionCreateRequest {
                    agent: "opencode".to_string(),
                    message: "看看附件".to_string(),
                    ..Default::default()
                },
                vec![first.id.clone()],
            )
            .await
            .unwrap();
        assert_eq!(created.event.tool_name, "fd.attachments");
        assert!(created.event.tool_detail.contains("note.txt"));
        let delivered = state.heartbeat(heartbeat("devbox"), "fp").await.unwrap();
        let start = delivered
            .commands
            .iter()
            .find(|command| command.kind == COMMAND_START_SESSION)
            .unwrap();
        let payload: serde_json::Value = serde_json::from_str(&start.payload).unwrap();
        assert_eq!(payload["fd_attachments"][0]["name"], "note.txt");
        assert_eq!(payload["fd_attachments"][0]["data_base64"], "aGVsbG8=");

        let second = crate::attachments::store_upload(
            &state.pool,
            &root,
            "",
            "resume.txt",
            "text/plain",
            b"again",
        )
        .await
        .unwrap();
        state
            .resume_session_with_attachments(
                SessionResumeRequest {
                    session_id: created.session.id.clone(),
                    fd_node: "devbox".to_string(),
                    fd_agent: "opencode".to_string(),
                    fd_message: String::new(),
                },
                vec![second.id],
            )
            .await
            .unwrap();
        let delivered = state.heartbeat(heartbeat("devbox"), "fp").await.unwrap();
        let resumed = delivered
            .commands
            .iter()
            .find(|command| command.kind == COMMAND_RESUME_SESSION)
            .unwrap();
        let payload: serde_json::Value = serde_json::from_str(&resumed.payload).unwrap();
        assert_eq!(payload["fd_attachments"][0]["name"], "resume.txt");
        let events = state.session_events(&created.session.id).await.unwrap();
        let last = events.last().unwrap();
        assert_eq!(last.body, "（已发送附件）");
        assert_eq!(last.tool_name, "fd.attachments");
        let _ = std::fs::remove_dir_all(root);
    }
}
