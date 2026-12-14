use std::fmt;
use std::path::{Path, PathBuf};

use protocol::vocabulary::{
    ExecutionState, ProjectStatus, TaskState, EXECUTION_STATE_FAILED, PROJECT_STATUS_ACTIVE,
    PROJECT_STATUS_ARCHIVED, TASK_STATE_DONE, TASK_STATE_FAILED,
};
use rusqlite::OptionalExtension;
use rusqlite::Row;

/// Audit kind recorded once when a pre-v0.10 database finishes migrating.
const SCHEMA_MIGRATED_KIND: &str = "schema_migrated";

/// Latest `PRAGMA user_version` written by `Storage::migrate`. The migrate
/// chain bumps 2 → 3 → 4 → 5, so an opened database always lands here.
const SCHEMA_VERSION: i32 = 5;

/// Canonical device status values shared by all producers.
pub const DEVICE_STATUS_ONLINE: &str = "online";
pub const DEVICE_STATUS_OFFLINE: &str = "offline";

const DEVICE_COLUMNS: &str =
    "node_id, fingerprint, display_name, status, last_heartbeat, meta_json, created_at";

/// Columns parsed out of the shipped `agent_scan` DDL. The SELECT projection
/// and INSERT column list derive from this constant so a drift is caught by
/// SQLite rather than silently binding the wrong value.
const AGENT_SCAN_COLUMNS: &str =
    "scan_id, node_id, agent_id, state, capabilities_json, note, detected_bin, is_custom, scanned_at";

fn map_device(row: &Row<'_>) -> Result<Device, rusqlite::Error> {
    Ok(Device {
        node_id: row.get(0)?,
        fingerprint: row.get(1)?,
        display_name: row.get(2)?,
        status: row.get(3)?,
        last_heartbeat: row.get(4)?,
        meta_json: row.get(5)?,
        created_at: row.get(6)?,
    })
}

/// Columns parsed out of [`DEVICE_COLUMNS`]. The SELECT projection and INSERT
/// column list derive from this constant; other statements keep their own
/// explicit lists where their semantics differ.
fn device_column_names() -> Vec<&'static str> {
    DEVICE_COLUMNS.split(',').map(str::trim).collect()
}

/// `?1, ?2, …` placeholders in [`DEVICE_COLUMNS`] order.
fn device_placeholders() -> Vec<String> {
    (1..=device_column_names().len())
        .map(|index| format!("?{index}"))
        .collect()
}

/// `INSERT … ON CONFLICT` for [`Storage::upsert_device`]. The insert list comes
/// from [`DEVICE_COLUMNS`]; the conflict clause updates mutable device columns
/// except the `node_id` key and the immutable `created_at` timestamp. Bind order
/// is exactly [`DEVICE_COLUMNS`] order.
fn upsert_device_sql() -> String {
    let updates = device_column_names()
        .into_iter()
        .filter(|column| *column != "node_id" && *column != "created_at")
        .map(|column| format!("{column} = excluded.{column}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "INSERT INTO device ({DEVICE_COLUMNS}) VALUES ({}) ON CONFLICT(node_id) DO UPDATE SET {updates}",
        device_placeholders().join(", ")
    )
}

#[derive(Debug)]
pub enum StorageError {
    Open(rusqlite::Error),
    Query(rusqlite::Error),
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open(source) => write!(f, "failed to open storage: {source}"),
            Self::Query(source) => write!(f, "storage query failed: {source}"),
        }
    }
}

impl std::error::Error for StorageError {}

/// Build a readable business-rule error without adding a new `StorageError`
/// variant (which would force unrelated consumers to change). The reason is
/// preserved in the underlying rusqlite error and surfaces in `Display`.
pub fn invalid(reason: impl Into<String>) -> StorageError {
    StorageError::Query(rusqlite::Error::InvalidParameterName(reason.into()))
}

impl StorageError {
    /// True when this error is a business-rule rejection built by [`invalid`]
    /// (as opposed to a genuine storage failure). HTTP handlers map business
    /// rejections to 400 so the documented remote-form behavior holds.
    pub fn is_invalid(&self) -> bool {
        self.invalid_reason().is_some()
    }

    /// Reason text of a business-rule rejection, if this error is one.
    pub fn invalid_reason(&self) -> Option<&str> {
        match self {
            StorageError::Query(rusqlite::Error::InvalidParameterName(reason)) => {
                Some(reason.as_str())
            }
            _ => None,
        }
    }
}

/// The single execution-state validation rule shared by insert and update
/// paths: the wire state must be known, and a failed execution must carry
/// a readable reason. (F7)
fn validate_execution_state(state: &str, reason: &Option<String>) -> Result<(), StorageError> {
    if ExecutionState::from_wire(state).is_none() {
        return Err(invalid(format!("invalid execution state {state}")));
    }
    if state == EXECUTION_STATE_FAILED && reason.is_none() {
        return Err(invalid("failed execution requires a reason".to_owned()));
    }
    Ok(())
}

/// Map a legacy `task.state` value onto the session-state vocabulary.
/// `Idle` (and empty, for rows written before states existed) becomes SQL
/// NULL (a conversation); `todo` becomes `pending`; every other known
/// legacy state must already be a valid `TaskState` wire value. An unknown
/// value fails the migration loudly instead of silently discarding the
/// task's real state. (4b #15)
fn legacy_task_state(old: &str) -> Result<Option<String>, StorageError> {
    let normalized = old.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "" | "idle" => Ok(None),
        "todo" => Ok(Some(
            protocol::vocabulary::TASK_STATE_PENDING.to_owned(),
        )),
        _ => match TaskState::from_wire(&normalized) {
            Some(state) => Ok(Some(state.as_str().to_owned())),
            None => Err(invalid(format!(
                "unknown legacy task state '{old}': cannot migrate without guessing its session state"
            ))),
        },
    }
}

fn map_agent_scan(row: &Row<'_>) -> Result<AgentScan, rusqlite::Error> {
    Ok(AgentScan {
        scan_id: row.get(0)?,
        node_id: row.get(1)?,
        agent_id: row.get(2)?,
        state: row.get(3)?,
        capabilities_json: row.get(4)?,
        note: row.get(5)?,
        detected_bin: row.get(6)?,
        is_custom: row.get(7)?,
        scanned_at: row.get(8)?,
    })
}

fn agent_scan_column_names() -> Vec<&'static str> {
    AGENT_SCAN_COLUMNS.split(',').map(str::trim).collect()
}

fn agent_scan_placeholders() -> Vec<String> {
    (1..=agent_scan_column_names().len())
        .map(|index| format!("?{index}"))
        .collect()
}

fn upsert_agent_scan_sql() -> String {
    let updates = agent_scan_column_names()
        .into_iter()
        .filter(|column| *column != "scan_id")
        .map(|column| format!("{column} = excluded.{column}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "INSERT INTO agent_scan ({AGENT_SCAN_COLUMNS}) VALUES ({}) ON CONFLICT(scan_id) DO UPDATE SET {updates}",
        agent_scan_placeholders().join(", ")
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentScan {
    pub scan_id: String,
    pub node_id: String,
    pub agent_id: String,
    pub state: String,
    pub capabilities_json: String,
    pub note: Option<String>,
    pub detected_bin: Option<String>,
    pub is_custom: bool,
    pub scanned_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub node_id: String,
    pub fingerprint: String,
    /// User-editable label; empty means "not renamed yet" and the UI falls
    /// back to `node_id`. Never affects identity, heartbeat or scan ownership.
    pub display_name: String,
    pub status: String,
    pub last_heartbeat: Option<i64>,
    pub meta_json: String,
    pub created_at: i64,
}

/// A Hub-owned session index row. The ACP process itself stays on the node;
/// the Hub only keeps the identity, ownership and lifecycle fields needed to
/// answer the session API and to map node reports back to the right device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub session_id: String,
    pub node_id: String,
    pub agent_id: String,
    pub origin: String,
    pub title: Option<String>,
    pub cwd: String,
    /// `None` is a plain conversation; task states are lowercase protocol
    /// values such as `pending`, `running`, `review`, `done`.
    pub state: Option<String>,
    pub created_at: i64,
    /// Highest `event.event_seq` appended for this session. Redundant by
    /// design: it lets the API answer "where do I resume" without a MAX query.
    pub last_seq: i64,
    /// Owning project. `None` means the session has not been filed into a
    /// project yet (the home-page draft area).
    pub project_id: Option<String>,
    /// Initial user prompt carried into the session schema.
    pub prompt: Option<String>,
    /// Machine-checkable acceptance criteria (JSON text).
    pub done_when_criteria: Option<String>,
    /// Human-readable acceptance description.
    pub done_when_description: Option<String>,
    /// Set when only a description (no machine criteria) was supplied.
    pub needs_human_acceptance: bool,
    /// Reason for a failed task state.
    pub failure_reason: Option<String>,
    /// JSON array of allowed node ids.
    pub allowed_node_ids_json: Option<String>,
    /// JSON array of allowed agent ids.
    pub allowed_agent_ids_json: Option<String>,
    /// Environment profile selected at session creation. A dedicated column
    /// (not a marker inside `allowed_agent_ids_json`): legacy marker rows are
    /// backfilled into this column on every open, and resolution reads this
    /// column only.
    pub profile_id: Option<String>,
    /// Most recent execution id, if the session has been dispatched.
    pub current_execution_id: Option<String>,
    /// Last task-attribute update timestamp.
    pub updated_at: Option<i64>,
}

/// Outcome of [`Storage::delete_env_profile_if_unreferenced`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileDeleteOutcome {
    Deleted,
    NotFound,
    InUse,
}

/// One node task-state report plus its audit event, applied atomically by
/// [`Storage::apply_task_state_report`]. `expected_state` is the session
/// state the reporter observed; a mismatch changes nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskStateReport {
    pub session_id: String,
    pub expected_state: String,
    pub execution_id: String,
    pub state: String,
    pub reason: Option<String>,
    pub output_json: Option<String>,
    pub finished_at: Option<i64>,
    pub kind: String,
    pub payload_json: String,
}

/// Fields supplied by a node report. `event_seq` is assigned by SQLite, not
/// by the reporter, so two sessions can never collide on a global sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEvent {
    pub session_id: String,
    pub node_id: String,
    pub kind: String,
    pub payload_json: String,
    pub fd_started_at: Option<i64>,
    pub fd_finished_at: Option<i64>,
}

/// One append-only row from the `event` table. `event_seq` is the monotonic
/// cursor accepted by [`Storage::events_after`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionEvent {
    pub event_seq: i64,
    pub session_id: String,
    pub node_id: String,
    pub kind: String,
    pub payload_json: String,
    pub fd_started_at: Option<i64>,
    pub fd_finished_at: Option<i64>,
}

const SESSION_COLUMNS: &str =
    "session_id, node_id, agent_id, origin, title, cwd, state, created_at, last_seq, \
     project_id, prompt, done_when_criteria, done_when_description, needs_human_acceptance, \
     failure_reason, allowed_node_ids_json, allowed_agent_ids_json, profile_id, \
     current_execution_id, updated_at";
const EVENT_COLUMNS: &str =
    "event_seq, session_id, node_id, kind, payload_json, fd_started_at, fd_finished_at";

fn map_session(row: &Row<'_>) -> Result<Session, rusqlite::Error> {
    Ok(Session {
        session_id: row.get(0)?,
        node_id: row.get(1)?,
        agent_id: row.get(2)?,
        origin: row.get(3)?,
        title: row.get(4)?,
        cwd: row.get(5)?,
        state: row.get(6)?,
        created_at: row.get(7)?,
        last_seq: row.get(8)?,
        project_id: row.get(9)?,
        prompt: row.get(10)?,
        done_when_criteria: row.get(11)?,
        done_when_description: row.get(12)?,
        needs_human_acceptance: row.get(13)?,
        failure_reason: row.get(14)?,
        allowed_node_ids_json: row.get(15)?,
        allowed_agent_ids_json: row.get(16)?,
        profile_id: row.get(17)?,
        current_execution_id: row.get(18)?,
        updated_at: row.get(19)?,
    })
}

fn map_event(row: &Row<'_>) -> Result<SessionEvent, rusqlite::Error> {
    Ok(SessionEvent {
        event_seq: row.get(0)?,
        session_id: row.get(1)?,
        node_id: row.get(2)?,
        kind: row.get(3)?,
        payload_json: row.get(4)?,
        fd_started_at: row.get(5)?,
        fd_finished_at: row.get(6)?,
    })
}

/// A one-time token used only for a device's first admission. Only the SHA-256
/// hash is stored; the raw token is shown to the operator once and never
/// persisted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinToken {
    pub token_id: String,
    pub token_hash: String,
    pub created_at: i64,
    pub used_at: Option<i64>,
}

/// A project is the primary axis of Foundry. `has_code` decides whether the
/// code area is shown; `status` is active until archived. Archiving never
/// deletes the row, so historical tasks and executions stay readable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub project_id: String,
    pub name: String,
    pub has_code: bool,
    pub status: String,
    pub created_at: i64,
    pub archived_at: Option<i64>,
}

/// One fixed `(project, device)` workspace binding. Ownership is checked by
/// the storage layer because there are no foreign keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub binding_id: String,
    pub project_id: String,
    pub node_id: String,
    pub cwd: String,
    pub created_at: i64,
}

/// The pre-v0.10 task table exists only during the one-time migration. Its
/// rows are projected into the session table and this type is never part of
/// the runtime storage API.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LegacyTaskRow {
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

/// One attempt of a task on a device. `Session : Execution = 1:N`; keeping
/// the `project_id` on the execution makes the ownership check independent
/// of a JOIN and explicit in the API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Execution {
    pub execution_id: String,
    pub task_id: String,
    pub project_id: String,
    pub node_id: String,
    pub agent_id: String,
    pub state: String,
    pub reason: Option<String>,
    pub output_json: Option<String>,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
}

/// A reusable credential. Only the secret *file name* and its fingerprint are
/// stored; plaintext never enters the database (or any API response).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credential {
    pub credential_id: String,
    pub name: String,
    pub kind: String,
    pub username: Option<String>,
    pub secret_ref: String,
    pub fingerprint: String,
    pub created_at: i64,
}

/// A model provider in the resource library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceProvider {
    pub provider_id: String,
    pub name: String,
    pub kind: String,
    pub base_url: String,
    pub credential_id: Option<String>,
    pub default_model: Option<String>,
}

/// An MCP server entry. `command`/`args_json` apply to stdio, `url` to http.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceMcp {
    pub mcp_id: String,
    pub name: String,
    pub transport: String,
    pub command: Option<String>,
    pub args_json: Option<String>,
    pub url: Option<String>,
    pub credential_id: Option<String>,
    pub env_json: Option<String>,
}

/// A reusable skill. File contents live in the content area or are built-in;
/// this row only carries the manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceSkill {
    pub skill_id: String,
    pub name: String,
    pub description: String,
    pub files_json: String,
    pub builtin: bool,
    pub credential_id: Option<String>,
}

/// A reusable configuration snippet for a given agent kind (`*` = generic).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceConfig {
    pub config_id: String,
    pub agent_kind: String,
    pub format: String,
    pub body: String,
    pub credential_id: Option<String>,
}

/// A project-level environment declaration, materialised into a session
/// worktree by the node when a session selects it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvProfile {
    pub profile_id: String,
    pub project_id: String,
    pub name: String,
    pub agent_id: String,
    pub provider_id: Option<String>,
    pub config_id: Option<String>,
    pub pre_actions_json: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Join row between an environment profile and an MCP server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvProfileMcp {
    pub profile_id: String,
    pub mcp_id: String,
}

/// Join row between an environment profile and a skill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvProfileSkill {
    pub profile_id: String,
    pub skill_id: String,
}

/// The single bare repository owned by a `has_code = 1` project. Hub is the
/// only writer; `storage_path` stays empty until the Hub creates the bare
/// repository and records its absolute path (subtask 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRepo {
    pub repo_id: String,
    pub project_id: String,
    pub storage_path: String,
    pub default_branch: String,
    pub created_at: i64,
}

impl ProjectRepo {
    /// Literal default branch name for every Foundry bare repository.
    pub fn default_branch_name() -> &'static str {
        "main"
    }
}

/// One upstream remote bound to a project's bare repository. `policy`
/// selects pull-only, push-only, or push-after-pull; at most one remote per
/// repository may be the push default and one the pull default (partial
/// unique indexes enforce this at the storage layer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoRemote {
    pub remote_id: String,
    pub repo_id: String,
    pub name: String,
    pub url: String,
    pub policy: String,
    pub is_push_default: bool,
    pub is_pull_default: bool,
    pub last_fetched_sha: Option<String>,
    pub divergence: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// A credential in a repository's shared pool. Only the secret *file name*
/// and its fingerprint are stored; plaintext lives in a `0600` file under
/// `<data_dir>/secrets/git/` and never enters the database or any frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoCredential {
    pub credential_id: String,
    pub repo_id: String,
    pub kind: String,
    pub username: Option<String>,
    pub secret_ref: String,
    pub fingerprint: String,
    pub created_at: i64,
}

/// Join row between a remote and one pooled credential it may use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteCredential {
    pub remote_id: String,
    pub credential_id: String,
}

/// The task branch `fd/<project_id>/<session_id>` and its head tracking.
/// `base_sha` is fixed at dispatch time; `head_sha` advances on retries
/// while the previous head stays reachable in the bare repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskBranch {
    pub session_id: String,
    pub project_id: String,
    pub branch_name: String,
    pub base_sha: String,
    pub head_sha: Option<String>,
    pub pushed_at: Option<i64>,
}

/// One durable outward git action. The idempotency key
/// `<kind>:<execution_id>:<head_sha>` is unique, so a retried enqueue of
/// the same action returns the existing row instead of duplicating it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitOutbox {
    pub outbox_id: String,
    pub kind: String,
    pub project_id: String,
    pub session_id: Option<String>,
    pub execution_id: Option<String>,
    pub payload_json: String,
    pub idempotency_key: String,
    pub state: String,
    pub attempts: i64,
    pub last_error: Option<String>,
    pub next_attempt_at: Option<i64>,
}

const PROJECT_COLUMNS: &str = "project_id, name, has_code, status, created_at, archived_at";
const PROJECT_REPO_COLUMNS: &str = "repo_id, project_id, storage_path, default_branch, created_at";
const REPO_REMOTE_COLUMNS: &str =
    "remote_id, repo_id, name, url, policy, is_push_default, is_pull_default, \
     last_fetched_sha, divergence, created_at, updated_at";
const REPO_CREDENTIAL_COLUMNS: &str =
    "credential_id, repo_id, kind, username, secret_ref, fingerprint, created_at";
const REMOTE_CREDENTIAL_COLUMNS: &str = "remote_id, credential_id";
const TASK_BRANCH_COLUMNS: &str =
    "session_id, project_id, branch_name, base_sha, head_sha, pushed_at";
const GIT_OUTBOX_COLUMNS: &str =
    "outbox_id, kind, project_id, session_id, execution_id, payload_json, \
     idempotency_key, state, attempts, last_error, next_attempt_at";
const JOIN_TOKEN_COLUMNS: &str = "token_id, token_hash, created_at, used_at";
const BINDING_COLUMNS: &str = "binding_id, project_id, node_id, cwd, created_at";
const LEGACY_TASK_COLUMNS: &str =
    "task_id, project_id, title, prompt, done_when_criteria, done_when_description, \
     allowed_node_ids_json, allowed_agent_ids_json, needs_human_acceptance, state, \
     failure_reason, created_at, updated_at";
const EXECUTION_COLUMNS: &str =
    "execution_id, task_id, project_id, node_id, agent_id, state, reason, output_json, \
     created_at, started_at, finished_at";
const CREDENTIAL_COLUMNS: &str =
    "credential_id, name, kind, username, secret_ref, fingerprint, created_at";
const RESOURCE_PROVIDER_COLUMNS: &str =
    "provider_id, name, kind, base_url, credential_id, default_model";
const RESOURCE_MCP_COLUMNS: &str =
    "mcp_id, name, transport, command, args_json, url, credential_id, env_json";
const RESOURCE_SKILL_COLUMNS: &str =
    "skill_id, name, description, files_json, builtin, credential_id";
const RESOURCE_CONFIG_COLUMNS: &str = "config_id, agent_kind, format, body, credential_id";
const ENV_PROFILE_COLUMNS: &str =
    "profile_id, project_id, name, agent_id, provider_id, config_id, pre_actions_json, \
     created_at, updated_at";
const ENV_PROFILE_MCP_COLUMNS: &str = "profile_id, mcp_id";
const ENV_PROFILE_SKILL_COLUMNS: &str = "profile_id, skill_id";

/// Parameterize one resource row so the INSERT values are never string-built
/// (F6). `column_count` drives the `?1, ?2, ...` placeholders; the caller
/// supplies one `rusqlite::types::Value` per column, in column order.
fn insert_sql(table: &str, columns: &str, column_count: usize) -> String {
    let placeholders = (1..=column_count)
        .map(|index| format!("?{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("INSERT INTO {table} ({columns}) VALUES ({placeholders})")
}

fn execute_insert(
    conn: &rusqlite::Connection,
    table: &str,
    columns: &str,
    column_count: usize,
    values: &[rusqlite::types::Value],
) -> Result<(), StorageError> {
    let sql = insert_sql(table, columns, column_count);
    conn.execute(&sql, rusqlite::params_from_iter(values.iter()))?;
    Ok(())
}

fn execute_insert_tx(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
    columns: &str,
    column_count: usize,
    values: &[rusqlite::types::Value],
) -> Result<(), StorageError> {
    let sql = insert_sql(table, columns, column_count);
    tx.execute(&sql, rusqlite::params_from_iter(values.iter()))?;
    Ok(())
}

/// Delete one resource row by its primary key (F6 single-resource path).
fn delete_by_pk(
    conn: &rusqlite::Connection,
    table: &str,
    pk_column: &str,
    pk_value: &str,
) -> Result<bool, StorageError> {
    let sql = format!("DELETE FROM {table} WHERE {pk_column} = ?1");
    let changed = conn.execute(&sql, rusqlite::params![pk_value])?;
    Ok(changed > 0)
}

fn delete_by_pk_tx(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
    pk_column: &str,
    pk_value: &str,
) -> Result<bool, StorageError> {
    let sql = format!("DELETE FROM {table} WHERE {pk_column} = ?1");
    let changed = tx.execute(&sql, rusqlite::params![pk_value])?;
    Ok(changed > 0)
}

/// Delete one link row keyed by its two-column natural key (the env-profile
/// link tables have no surrogate primary key to delete by).
fn delete_link(
    conn: &rusqlite::Connection,
    table: &str,
    first_column: &str,
    first_value: &str,
    second_column: &str,
    second_value: &str,
) -> Result<bool, StorageError> {
    let sql = format!("DELETE FROM {table} WHERE {first_column} = ?1 AND {second_column} = ?2");
    let changed = conn.execute(&sql, rusqlite::params![first_value, second_value])?;
    Ok(changed > 0)
}

fn map_project(row: &Row<'_>) -> Result<Project, rusqlite::Error> {
    Ok(Project {
        project_id: row.get(0)?,
        name: row.get(1)?,
        has_code: row.get::<_, i64>(2)? != 0,
        status: row.get(3)?,
        created_at: row.get(4)?,
        archived_at: row.get(5)?,
    })
}

fn map_binding(row: &Row<'_>) -> Result<Binding, rusqlite::Error> {
    Ok(Binding {
        binding_id: row.get(0)?,
        project_id: row.get(1)?,
        node_id: row.get(2)?,
        cwd: row.get(3)?,
        created_at: row.get(4)?,
    })
}

fn map_legacy_task_row(row: &Row<'_>) -> Result<LegacyTaskRow, rusqlite::Error> {
    Ok(LegacyTaskRow {
        task_id: row.get(0)?,
        project_id: row.get(1)?,
        title: row.get(2)?,
        prompt: row.get(3)?,
        done_when_criteria: row.get(4)?,
        done_when_description: row.get(5)?,
        allowed_node_ids_json: row.get(6)?,
        allowed_agent_ids_json: row.get(7)?,
        needs_human_acceptance: row.get(8)?,
        state: row.get(9)?,
        failure_reason: row.get(10)?,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
    })
}

fn map_execution(row: &Row<'_>) -> Result<Execution, rusqlite::Error> {
    Ok(Execution {
        execution_id: row.get(0)?,
        task_id: row.get(1)?,
        project_id: row.get(2)?,
        node_id: row.get(3)?,
        agent_id: row.get(4)?,
        state: row.get(5)?,
        reason: row.get(6)?,
        output_json: row.get(7)?,
        created_at: row.get(8)?,
        started_at: row.get(9)?,
        finished_at: row.get(10)?,
    })
}

fn map_credential(row: &Row<'_>) -> Result<Credential, rusqlite::Error> {
    Ok(Credential {
        credential_id: row.get(0)?,
        name: row.get(1)?,
        kind: row.get(2)?,
        username: row.get(3)?,
        secret_ref: row.get(4)?,
        fingerprint: row.get(5)?,
        created_at: row.get(6)?,
    })
}

fn map_resource_provider(row: &Row<'_>) -> Result<ResourceProvider, rusqlite::Error> {
    Ok(ResourceProvider {
        provider_id: row.get(0)?,
        name: row.get(1)?,
        kind: row.get(2)?,
        base_url: row.get(3)?,
        credential_id: row.get(4)?,
        default_model: row.get(5)?,
    })
}

fn map_resource_mcp(row: &Row<'_>) -> Result<ResourceMcp, rusqlite::Error> {
    Ok(ResourceMcp {
        mcp_id: row.get(0)?,
        name: row.get(1)?,
        transport: row.get(2)?,
        command: row.get(3)?,
        args_json: row.get(4)?,
        url: row.get(5)?,
        credential_id: row.get(6)?,
        env_json: row.get(7)?,
    })
}

fn map_resource_skill(row: &Row<'_>) -> Result<ResourceSkill, rusqlite::Error> {
    Ok(ResourceSkill {
        skill_id: row.get(0)?,
        name: row.get(1)?,
        description: row.get(2)?,
        files_json: row.get(3)?,
        builtin: row.get(4)?,
        credential_id: row.get(5)?,
    })
}

fn map_resource_config(row: &Row<'_>) -> Result<ResourceConfig, rusqlite::Error> {
    Ok(ResourceConfig {
        config_id: row.get(0)?,
        agent_kind: row.get(1)?,
        format: row.get(2)?,
        body: row.get(3)?,
        credential_id: row.get(4)?,
    })
}

fn map_env_profile(row: &Row<'_>) -> Result<EnvProfile, rusqlite::Error> {
    Ok(EnvProfile {
        profile_id: row.get(0)?,
        project_id: row.get(1)?,
        name: row.get(2)?,
        agent_id: row.get(3)?,
        provider_id: row.get(4)?,
        config_id: row.get(5)?,
        pre_actions_json: row.get(6)?,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}

fn map_env_profile_mcp(row: &Row<'_>) -> Result<EnvProfileMcp, rusqlite::Error> {
    Ok(EnvProfileMcp {
        profile_id: row.get(0)?,
        mcp_id: row.get(1)?,
    })
}

fn map_env_profile_skill(row: &Row<'_>) -> Result<EnvProfileSkill, rusqlite::Error> {
    Ok(EnvProfileSkill {
        profile_id: row.get(0)?,
        skill_id: row.get(1)?,
    })
}

fn map_project_repo(row: &Row<'_>) -> Result<ProjectRepo, rusqlite::Error> {
    Ok(ProjectRepo {
        repo_id: row.get(0)?,
        project_id: row.get(1)?,
        storage_path: row.get(2)?,
        default_branch: row.get(3)?,
        created_at: row.get(4)?,
    })
}

fn map_repo_remote(row: &Row<'_>) -> Result<RepoRemote, rusqlite::Error> {
    Ok(RepoRemote {
        remote_id: row.get(0)?,
        repo_id: row.get(1)?,
        name: row.get(2)?,
        url: row.get(3)?,
        policy: row.get(4)?,
        is_push_default: row.get::<_, i64>(5)? != 0,
        is_pull_default: row.get::<_, i64>(6)? != 0,
        last_fetched_sha: row.get(7)?,
        divergence: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

fn map_repo_credential(row: &Row<'_>) -> Result<RepoCredential, rusqlite::Error> {
    Ok(RepoCredential {
        credential_id: row.get(0)?,
        repo_id: row.get(1)?,
        kind: row.get(2)?,
        username: row.get(3)?,
        secret_ref: row.get(4)?,
        fingerprint: row.get(5)?,
        created_at: row.get(6)?,
    })
}

fn map_task_branch(row: &Row<'_>) -> Result<TaskBranch, rusqlite::Error> {
    Ok(TaskBranch {
        session_id: row.get(0)?,
        project_id: row.get(1)?,
        branch_name: row.get(2)?,
        base_sha: row.get(3)?,
        head_sha: row.get(4)?,
        pushed_at: row.get(5)?,
    })
}

fn map_remote_credential(row: &Row<'_>) -> Result<RemoteCredential, rusqlite::Error> {
    Ok(RemoteCredential {
        remote_id: row.get(0)?,
        credential_id: row.get(1)?,
    })
}

fn validate_remote_fields(remote: &RepoRemote) -> Result<(), StorageError> {
    if remote.name.trim().is_empty() {
        return Err(invalid("remote name must not be empty".to_owned()));
    }
    validate_remote_url(&remote.url)?;
    validate_remote_policy(&remote.policy)
}

/// Remote URL acceptance: an `http(s)://` / `ssh://` / `git://` URL with a
/// non-empty host, or the scp-like `user@host:path` shape used by SSH
/// remotes. Local paths and every other shape are refused at the storage
/// boundary so a stored URL can never become a local-filesystem transfer.
pub(crate) fn validate_remote_url(url: &str) -> Result<(), StorageError> {
    let url = url.trim();
    if url.is_empty() {
        return Err(invalid("remote url must not be empty".to_owned()));
    }
    if url.contains(char::is_whitespace) || url.contains('\n') || url.contains('\r') {
        return Err(invalid(format!("invalid remote url {url}")));
    }
    if let Some(rest) = strip_scheme(url) {
        if rest.split('/').next().is_some_and(|host| !host.is_empty()) && rest.contains('/') {
            return Ok(());
        }
        return Err(invalid(format!("invalid remote url {url}")));
    }
    let Some((user_host, path)) = url.split_once(':') else {
        return Err(invalid(format!("invalid remote url {url}")));
    };
    let valid_scp_like = path.contains('/')
        && user_host.split_once('@').is_some_and(|(user, host)| {
            !user.is_empty() && !host.is_empty() && !host.contains('/')
        });
    if valid_scp_like {
        Ok(())
    } else {
        Err(invalid(format!("invalid remote url {url}")))
    }
}

/// Public alias of [`validate_remote_url`] for the hub HTTP boundary.
pub fn validate_remote_url_pub(url: &str) -> Result<(), StorageError> {
    validate_remote_url(url)
}

fn strip_scheme(url: &str) -> Option<&str> {
    ["https://", "http://", "ssh://", "git://"]
        .into_iter()
        .find_map(|scheme| url.strip_prefix(scheme))
}

/// Remote policies accepted by this layer. Single source for the Rust
/// vocabulary: the hub constants read these values, and the `CHECK` in
/// `create_core_tables` repeats them in SQL. A unit test asserts the two
/// agree, so a value added here without the matching DDL edit fails the
/// suite instead of being rejected at write time in production.
pub const REMOTE_POLICIES: [&str; 3] = ["pull", "push", "push_pull"];

/// Credential kinds accepted by this layer; see [`REMOTE_POLICIES`] for how
/// the DDL `CHECK` is kept in step.
pub const CREDENTIAL_KINDS: [&str; 3] = ["basic", "token", "ssh_key"];

fn validate_remote_policy(policy: &str) -> Result<(), StorageError> {
    if REMOTE_POLICIES.contains(&policy) {
        Ok(())
    } else {
        Err(invalid(format!("invalid remote policy {policy}")))
    }
}

fn validate_credential_fields(credential: &RepoCredential) -> Result<(), StorageError> {
    if !CREDENTIAL_KINDS.contains(&credential.kind.as_str()) {
        return Err(invalid(format!(
            "invalid credential kind {}",
            credential.kind
        )));
    }
    if credential.secret_ref.trim().is_empty() {
        return Err(invalid(
            "credential secret_ref must not be empty".to_owned(),
        ));
    }
    if credential.fingerprint.trim().is_empty() {
        return Err(invalid(
            "credential fingerprint must not be empty".to_owned(),
        ));
    }
    Ok(())
}

fn validate_outbox_fields(entry: &GitOutbox) -> Result<(), StorageError> {
    if entry.kind.trim().is_empty() {
        return Err(invalid("git outbox kind must not be empty".to_owned()));
    }
    if entry.idempotency_key.trim().is_empty() {
        return Err(invalid(
            "git outbox idempotency_key must not be empty".to_owned(),
        ));
    }
    if entry.payload_json.trim().is_empty() {
        return Err(invalid(
            "git outbox payload_json must not be empty".to_owned(),
        ));
    }
    Ok(())
}

fn map_git_outbox(row: &Row<'_>) -> Result<GitOutbox, rusqlite::Error> {
    Ok(GitOutbox {
        outbox_id: row.get(0)?,
        kind: row.get(1)?,
        project_id: row.get(2)?,
        session_id: row.get(3)?,
        execution_id: row.get(4)?,
        payload_json: row.get(5)?,
        idempotency_key: row.get(6)?,
        state: row.get(7)?,
        attempts: row.get(8)?,
        last_error: row.get(9)?,
        next_attempt_at: row.get(10)?,
    })
}

// ---- Migration helpers ---------------------------------------------------

fn table_exists(conn: &rusqlite::Connection, table: &str) -> Result<bool, StorageError> {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
        rusqlite::params![table],
        |_| Ok(()),
    )
    .optional()
    .map(|found| found.is_some())
    .map_err(StorageError::Query)
}

fn table_columns(conn: &rusqlite::Connection, table: &str) -> Result<Vec<String>, StorageError> {
    // `table` is always a compile-time literal from migrate(); PRAGMA does
    // not accept bind parameters, so interpolate after validating the name.
    if !table
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        return Err(invalid(format!("invalid table name: {table}")));
    }
    let pragma = format!("PRAGMA table_info({table})");
    let mut stmt = conn.prepare(&pragma).map_err(StorageError::Query)?;
    let columns = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(StorageError::Query)?;
    columns
        .collect::<Result<Vec<_>, _>>()
        .map_err(StorageError::Query)
}

fn ensure_columns(
    conn: &rusqlite::Connection,
    table: &str,
    columns: &[(&str, &str)],
) -> Result<(), StorageError> {
    let existing = table_columns(conn, table)?;
    for (name, ddl) in columns {
        if !existing.iter().any(|column| column == name) {
            let statement = format!("ALTER TABLE {table} ADD COLUMN {name} {ddl}");
            conn.execute(&statement, []).map_err(StorageError::Query)?;
        }
    }
    Ok(())
}

/// A session's `state` became nullable in schema version 3. SQLite cannot
/// alter a column constraint in place, so rebuild the table with the exact
/// same column set and copy every row. `session_new` is a fresh name for this
/// call; using `CREATE TABLE IF NOT EXISTS` here would hide a partially
/// migrated database and skip the data copy, so this function always fails
/// when the scratch table already exists.
fn migrate_session_state_nullable(tx: &rusqlite::Transaction<'_>) -> Result<(), StorageError> {
    if table_exists(tx, "session_new")? {
        return Err(invalid(
            "session state migration failed: session_new already exists",
        ));
    }
    tx.execute_batch(
        "CREATE TABLE session_new (
            session_id TEXT PRIMARY KEY,
            node_id TEXT NOT NULL,
            agent_id TEXT NOT NULL,
            origin TEXT NOT NULL,
            title TEXT,
            cwd TEXT NOT NULL,
            state TEXT,
            created_at INTEGER NOT NULL,
            last_seq INTEGER NOT NULL,
            project_id TEXT,
            prompt TEXT,
            done_when_criteria TEXT,
            done_when_description TEXT,
            needs_human_acceptance INTEGER NOT NULL DEFAULT 0,
            failure_reason TEXT,
            allowed_node_ids_json TEXT,
            allowed_agent_ids_json TEXT,
            profile_id TEXT,
            current_execution_id TEXT,
            updated_at INTEGER
         );
         INSERT INTO session_new (
            session_id, node_id, agent_id, origin, title, cwd, state, created_at, last_seq,
            project_id, prompt, done_when_criteria, done_when_description,
            needs_human_acceptance, failure_reason, allowed_node_ids_json,
            allowed_agent_ids_json, profile_id, current_execution_id, updated_at
         )
         SELECT
            session_id, node_id, agent_id, origin, title, cwd,
            CASE WHEN UPPER(state) = 'IDLE' THEN NULL ELSE state END,
            created_at, last_seq,
            project_id, prompt, done_when_criteria, done_when_description,
            needs_human_acceptance, failure_reason, allowed_node_ids_json,
            allowed_agent_ids_json, NULL, current_execution_id, updated_at
         FROM session;
         DROP TABLE session;
         ALTER TABLE session_new RENAME TO session;",
    )
    .map_err(StorageError::Query)?;
    Ok(())
}

fn session_record_exists(
    conn: &rusqlite::Connection,
    session_id: &str,
) -> Result<bool, StorageError> {
    conn.query_row(
        "SELECT 1 FROM session WHERE session_id = ?1",
        rusqlite::params![session_id],
        |_| Ok(()),
    )
    .optional()
    .map(|found| found.is_some())
    .map_err(StorageError::Query)
}

fn migrate_task_rows(conn: &rusqlite::Connection) -> Result<(), StorageError> {
    let sql = format!("SELECT {LEGACY_TASK_COLUMNS} FROM task ORDER BY task_id");
    let mut stmt = conn.prepare(&sql).map_err(StorageError::Query)?;
    let tasks: Vec<LegacyTaskRow> = stmt
        .query_map([], map_legacy_task_row)
        .map_err(StorageError::Query)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(StorageError::Query)?;
    drop(stmt);

    for task in tasks {
        let mut session_id = task.task_id.clone();
        while session_record_exists(conn, &session_id)? {
            session_id = format!("task-{session_id}");
        }
        let state = legacy_task_state(&task.state)?;
        conn.execute(
            "INSERT INTO session (session_id, node_id, agent_id, origin, title, cwd, state, \
                                  created_at, last_seq, project_id, prompt, done_when_criteria, \
                                  done_when_description, needs_human_acceptance, failure_reason, \
                                  allowed_node_ids_json, allowed_agent_ids_json, profile_id, \
                                  current_execution_id, updated_at)
             VALUES (?1, '', '', 'task', ?2, '', ?13, ?3, 0, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, NULL, NULL, ?12)",
            rusqlite::params![
                session_id,
                task.title,
                task.created_at,
                task.project_id,
                task.prompt,
                task.done_when_criteria,
                task.done_when_description,
                task.needs_human_acceptance,
                task.failure_reason,
                task.allowed_node_ids_json,
                task.allowed_agent_ids_json,
                task.updated_at,
                state,
            ],
        )
        .map_err(StorageError::Query)?;
        conn.execute(
            "UPDATE execution SET task_id = ?2 WHERE task_id = ?1",
            rusqlite::params![task.task_id, session_id],
        )
        .map_err(StorageError::Query)?;
    }
    Ok(())
}

fn migrate_project_shapes(conn: &rusqlite::Connection) -> Result<(), StorageError> {
    if !table_columns(conn, "project")?
        .iter()
        .any(|column| column == "shape")
    {
        return Ok(());
    }
    // Legacy `shape` values carry the pre-v0.10 workspace layout; only the
    // value-bearing mapping below may survive, everything else stops the
    // migration with a readable reason instead of silent data loss.
    let legacy: Vec<(String, String)> = {
        let mut stmt = conn
            .prepare("SELECT project_id, shape FROM project")
            .map_err(StorageError::Query)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })
            .map_err(StorageError::Query)?;
        let mut collected = Vec::new();
        for row in rows {
            let (project_id, shape) = row.map_err(StorageError::Query)?;
            match shape {
                Some(value) => collected.push((project_id, value)),
                None => {
                    return Err(invalid(format!(
                        "project {project_id} has an empty legacy shape;                          confirm whether it contains code before migrating"
                    )))
                }
            }
        }
        collected
    };
    for (project_id, shape) in &legacy {
        let has_code = match shape.as_str() {
            "center" => 1_i64,
            "mirror" | "isolated" => 0_i64,
            other => {
                return Err(invalid(format!(
                    "project {project_id} has unknown legacy shape `{other}`;                      confirm whether it contains code before migrating"
                )))
            }
        };
        conn.execute(
            "UPDATE project SET has_code = ?1 WHERE project_id = ?2",
            rusqlite::params![has_code, project_id],
        )
        .map_err(StorageError::Query)?;
    }
    conn.execute("ALTER TABLE project DROP COLUMN shape", [])
        .map_err(StorageError::Query)?;
    Ok(())
}

fn insert_migration_audit(
    conn: &rusqlite::Connection,
    had_task_table: bool,
) -> Result<(), StorageError> {
    let payload =
        format!("{{\"kind\":\"{SCHEMA_MIGRATED_KIND}\",\"legacy_task_table\":{had_task_table}}}");
    conn.execute(
        "INSERT INTO event (session_id, node_id, kind, payload_json) VALUES ('hub-schema-migration', 'hub', ?2, ?1)",
        rusqlite::params![payload, SCHEMA_MIGRATED_KIND],
    )
    .map_err(StorageError::Query)?;
    Ok(())
}

/// Result of trying to redeem a join token. All three states are returned as
/// `Ok` — the caller decides what to reveal to the peer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsumeOutcome {
    Consumed,
    AlreadyUsed,
    NotFound,
}

pub struct Storage {
    conn: rusqlite::Connection,
    path: PathBuf,
}

impl Storage {
    /// Expose the underlying connection for in-process fault injection in
    /// cross-crate tests. Production code must not use this to bypass
    /// `Storage`'s typed query helpers.
    #[doc(hidden)]
    pub fn storage_conn(&self) -> &rusqlite::Connection {
        &self.conn
    }

    /// Database file path recorded at [`Storage::open`]. The Hub derives its
    /// git data root from its parent directory, keeping one source of truth.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Create every table of the current schema inside the migration transaction.
/// Kept out of `migrate` so the version orchestration stays readable.
fn create_core_tables(tx: &rusqlite::Transaction<'_>) -> Result<(), StorageError> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS device (
                node_id TEXT PRIMARY KEY,
                fingerprint TEXT NOT NULL,
                display_name TEXT NOT NULL DEFAULT '',
                status TEXT NOT NULL,
                last_heartbeat INTEGER,
                meta_json TEXT NOT NULL,
                created_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS agent_scan (
                scan_id TEXT PRIMARY KEY,
                node_id TEXT NOT NULL,
                agent_id TEXT NOT NULL,
                state TEXT NOT NULL,
                capabilities_json TEXT NOT NULL,
                note TEXT,
                detected_bin TEXT,
                is_custom INTEGER NOT NULL,
                scanned_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS session (
                session_id TEXT PRIMARY KEY,
                node_id TEXT NOT NULL,
                agent_id TEXT NOT NULL,
                origin TEXT NOT NULL,
                title TEXT,
                cwd TEXT NOT NULL,
                state TEXT,
                created_at INTEGER NOT NULL,
                last_seq INTEGER NOT NULL,
                project_id TEXT,
                prompt TEXT,
                done_when_criteria TEXT,
                done_when_description TEXT,
                needs_human_acceptance INTEGER NOT NULL DEFAULT 0,
                failure_reason TEXT,
                allowed_node_ids_json TEXT,
                allowed_agent_ids_json TEXT,
                profile_id TEXT,
                current_execution_id TEXT,
                updated_at INTEGER
              );
             CREATE TABLE IF NOT EXISTS event (
                event_seq INTEGER PRIMARY KEY AUTOINCREMENT,
                session_id TEXT NOT NULL,
                node_id TEXT NOT NULL,
                kind TEXT NOT NULL,
                payload_json TEXT NOT NULL,
                fd_started_at INTEGER,
                fd_finished_at INTEGER
             );
             CREATE TABLE IF NOT EXISTS join_token (
                token_id TEXT PRIMARY KEY,
                token_hash TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                used_at INTEGER
             );
             -- Stage 1: project / binding / session / execution. No foreign
             -- keys; ownership is checked explicitly by the storage methods.
             CREATE TABLE IF NOT EXISTS project (
                project_id TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 status TEXT NOT NULL,
                 created_at INTEGER NOT NULL,
                 archived_at INTEGER,
                 has_code INTEGER NOT NULL DEFAULT 0
              );
             CREATE TABLE IF NOT EXISTS binding (
                binding_id TEXT PRIMARY KEY,
                project_id TEXT NOT NULL,
                node_id TEXT NOT NULL,
                cwd TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                UNIQUE(project_id, node_id)
             );
             CREATE TABLE IF NOT EXISTS execution (
                execution_id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL,
                project_id TEXT NOT NULL,
                node_id TEXT NOT NULL,
                agent_id TEXT NOT NULL,
                state TEXT NOT NULL,
                reason TEXT,
                output_json TEXT,
                 created_at INTEGER NOT NULL,
                 started_at INTEGER,
                 finished_at INTEGER
              );
              CREATE TABLE IF NOT EXISTS credential (
                 credential_id TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 username TEXT,
                 secret_ref TEXT NOT NULL,
                 fingerprint TEXT NOT NULL,
                 created_at INTEGER NOT NULL
              );
              CREATE TABLE IF NOT EXISTS resource_provider (
                 provider_id TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 base_url TEXT NOT NULL,
                 credential_id TEXT,
                 default_model TEXT
              );
              CREATE TABLE IF NOT EXISTS resource_mcp (
                 mcp_id TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 transport TEXT NOT NULL,
                 command TEXT,
                 args_json TEXT,
                 url TEXT,
                 credential_id TEXT,
                 env_json TEXT
              );
              CREATE TABLE IF NOT EXISTS resource_skill (
                 skill_id TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 description TEXT NOT NULL,
                 files_json TEXT NOT NULL,
                 builtin INTEGER NOT NULL,
                 credential_id TEXT
              );
              CREATE TABLE IF NOT EXISTS resource_config (
                 config_id TEXT PRIMARY KEY,
                 agent_kind TEXT NOT NULL,
                 format TEXT NOT NULL,
                 body TEXT NOT NULL,
                 credential_id TEXT
              );
              CREATE TABLE IF NOT EXISTS env_profile (
                 profile_id TEXT PRIMARY KEY,
                 project_id TEXT NOT NULL,
                 name TEXT NOT NULL,
                 agent_id TEXT NOT NULL,
                 provider_id TEXT,
                 config_id TEXT,
                 pre_actions_json TEXT,
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL
              );
              CREATE TABLE IF NOT EXISTS env_profile_mcp (
                 profile_id TEXT NOT NULL,
                 mcp_id TEXT NOT NULL,
                 PRIMARY KEY (profile_id, mcp_id)
              );
              CREATE TABLE IF NOT EXISTS env_profile_skill (
                 profile_id TEXT NOT NULL,
                 skill_id TEXT NOT NULL,
                 PRIMARY KEY (profile_id, skill_id)
              );
              CREATE TABLE IF NOT EXISTS project_repo (
                 repo_id TEXT PRIMARY KEY,
                 project_id TEXT NOT NULL UNIQUE,
                 storage_path TEXT NOT NULL DEFAULT '',
                 default_branch TEXT NOT NULL DEFAULT 'main',
                 created_at INTEGER NOT NULL
              );
              CREATE TABLE IF NOT EXISTS repo_remote (
                 remote_id TEXT PRIMARY KEY,
                 repo_id TEXT NOT NULL,
                 name TEXT NOT NULL,
                 url TEXT NOT NULL,
                 policy TEXT NOT NULL CHECK (policy IN ('pull', 'push', 'push_pull')),
                 is_push_default INTEGER NOT NULL DEFAULT 0,
                 is_pull_default INTEGER NOT NULL DEFAULT 0,
                 last_fetched_sha TEXT,
                 divergence TEXT,
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL,
                 UNIQUE (repo_id, name)
              );
              CREATE TABLE IF NOT EXISTS repo_credential (
                 credential_id TEXT PRIMARY KEY,
                 repo_id TEXT NOT NULL,
                 kind TEXT NOT NULL CHECK (kind IN ('basic', 'token', 'ssh_key')),
                 username TEXT,
                 secret_ref TEXT NOT NULL,
                 fingerprint TEXT NOT NULL,
                 created_at INTEGER NOT NULL
              );
              CREATE TABLE IF NOT EXISTS remote_credential (
                 remote_id TEXT NOT NULL,
                 credential_id TEXT NOT NULL,
                 PRIMARY KEY (remote_id, credential_id)
              );
              CREATE TABLE IF NOT EXISTS task_branch (
                 session_id TEXT PRIMARY KEY,
                 project_id TEXT NOT NULL,
                 branch_name TEXT NOT NULL,
                 base_sha TEXT NOT NULL,
                 head_sha TEXT,
                 pushed_at INTEGER
              );
              CREATE TABLE IF NOT EXISTS git_outbox (
                 outbox_id TEXT PRIMARY KEY,
                 kind TEXT NOT NULL,
                 project_id TEXT NOT NULL,
                 session_id TEXT,
                 execution_id TEXT,
                 payload_json TEXT NOT NULL,
                 idempotency_key TEXT NOT NULL UNIQUE,
                 state TEXT NOT NULL,
                 attempts INTEGER NOT NULL DEFAULT 0,
                 last_error TEXT,
                 next_attempt_at INTEGER
              );
              CREATE UNIQUE INDEX IF NOT EXISTS repo_remote_one_push_default
                  ON repo_remote (repo_id) WHERE is_push_default = 1;
              CREATE UNIQUE INDEX IF NOT EXISTS repo_remote_one_pull_default
                  ON repo_remote (repo_id) WHERE is_pull_default = 1;",
    )
    .map_err(StorageError::Query)?;
    Ok(())
}

impl Storage {
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        let conn = rusqlite::Connection::open(path).map_err(StorageError::Open)?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000;")?;
        let storage = Self {
            conn,
            path: path.to_path_buf(),
        };
        storage.migrate()?;
        Ok(storage)
    }

    fn migrate(&self) -> Result<(), StorageError> {
        let user_version: i32 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(StorageError::Query)?;
        // Detect the pre-migration task table *before* the DDL below creates
        // the migration copy. A fresh database has no task rows to migrate.
        let had_task_table = table_exists(&self.conn, "task")?;

        // One transaction for the whole upgrade: schema, data, version. A
        // readable failure rolls everything back instead of leaving a
        // half-migrated database behind.
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(StorageError::Query)?;
        create_core_tables(&tx)?;

        // `CREATE TABLE IF NOT EXISTS` never alters an existing table. Add
        // every new column idempotently so v0.10 databases upgrade in place.
        ensure_columns(
            &tx,
            "session",
            &[
                ("project_id", "TEXT"),
                ("prompt", "TEXT"),
                ("done_when_criteria", "TEXT"),
                ("done_when_description", "TEXT"),
                ("needs_human_acceptance", "INTEGER NOT NULL DEFAULT 0"),
                ("failure_reason", "TEXT"),
                ("allowed_node_ids_json", "TEXT"),
                ("allowed_agent_ids_json", "TEXT"),
                ("profile_id", "TEXT"),
                ("current_execution_id", "TEXT"),
                ("updated_at", "INTEGER"),
            ],
        )?;
        ensure_columns(
            &tx,
            "project",
            &[("has_code", "INTEGER NOT NULL DEFAULT 0")],
        )?;
        // v0.10 resource rows gained an optional credential reference so all
        // four resource kinds can project the same fingerprint-only view.
        ensure_columns(&tx, "resource_skill", &[("credential_id", "TEXT")])?;
        ensure_columns(&tx, "resource_config", &[("credential_id", "TEXT")])?;

        // Databases created by v0.3.0 have a `device` table without
        // `display_name`. Inspecting `table_info` makes this idempotent too.
        let columns = table_columns(&tx, "device")?;
        if !columns.iter().any(|column| column == "display_name") {
            tx.execute(
                "ALTER TABLE device ADD COLUMN display_name TEXT NOT NULL DEFAULT ''",
                [],
            )
            .map_err(StorageError::Query)?;
        }

        if user_version < 2 {
            if user_version == 0 && had_task_table {
                migrate_task_rows(&tx)?;
                insert_migration_audit(&tx, had_task_table)?;
                tx.execute("DROP TABLE task", [])
                    .map_err(StorageError::Query)?;
            }
            migrate_project_shapes(&tx)?;
            tx.pragma_update(None, "user_version", 2)
                .map_err(StorageError::Query)?;
        }
        if user_version < 3 {
            migrate_session_state_nullable(&tx)?;
            tx.pragma_update(None, "user_version", 3)
                .map_err(StorageError::Query)?;
        }
        if user_version < SCHEMA_VERSION {
            // v4→v5: code projects that predated project_repo get their
            // single record now (idempotent NOT EXISTS guard; the bare
            // repository itself is created by the Hub on next need).
            tx.execute(
                "INSERT INTO project_repo (repo_id, project_id, storage_path,                  default_branch, created_at)                  SELECT p.project_id, p.project_id, '', 'main', p.created_at                  FROM project p                  WHERE p.has_code = 1                    AND NOT EXISTS (SELECT 1 FROM project_repo r                                    WHERE r.project_id = p.project_id)",
                [],
            )
            .map_err(StorageError::Query)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)
                .map_err(StorageError::Query)?;
        }
        // Backfill the dedicated profile column from legacy marker rows for
        // every upgrade generation (including the state-nullable rebuild,
        // whose profile_id starts NULL). `json_valid` guards malformed JSON
        // so a bad legacy row cannot abort the whole migration. The marker
        // itself stays in `allowed_agent_ids_json` until a session rewrite;
        // resolution no longer depends on it.
        tx.execute(
            "UPDATE session SET profile_id = json_extract(allowed_agent_ids_json, '$.fd_profile_id') \
             WHERE profile_id IS NULL AND allowed_agent_ids_json IS NOT NULL \
               AND json_valid(allowed_agent_ids_json) \
               AND json_extract(allowed_agent_ids_json, '$.fd_profile_id') IS NOT NULL",
            [],
        )
        .map_err(StorageError::Query)?;
        tx.commit().map_err(StorageError::Query)?;
        Ok(())
    }

    pub fn upsert_device(&self, device: &Device) -> Result<(), StorageError> {
        self.conn.execute(
            &upsert_device_sql(),
            rusqlite::params![
                device.node_id,
                device.fingerprint,
                device.display_name,
                device.status,
                device.last_heartbeat,
                device.meta_json,
                device.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn get_device(&self, node_id: &str) -> Result<Option<Device>, StorageError> {
        let sql = format!("SELECT {DEVICE_COLUMNS} FROM device WHERE node_id = ?1");
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params![node_id])?;
        let row = rows.next()?;
        match row {
            Some(row) => map_device(row).map(Some).map_err(StorageError::Query),
            None => Ok(None),
        }
    }

    pub fn list_devices(&self) -> Result<Vec<Device>, StorageError> {
        let sql = format!("SELECT {DEVICE_COLUMNS} FROM device ORDER BY node_id");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], map_device)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::Query)
    }

    pub fn mark_offline(&self, node_id: &str) -> Result<(), StorageError> {
        self.conn.execute(
            "UPDATE device SET status = ?2 WHERE node_id = ?1",
            rusqlite::params![node_id, DEVICE_STATUS_OFFLINE],
        )?;
        Ok(())
    }

    /// Set the user-editable display name. `false` means no device matched;
    /// identity, fingerprint and heartbeat ownership are never touched.
    pub fn rename_device(&self, node_id: &str, display_name: &str) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "UPDATE device SET display_name = ?2 WHERE node_id = ?1",
            rusqlite::params![node_id, display_name],
        )?;
        Ok(changed > 0)
    }

    pub fn upsert_agent_scan(&self, scan: &AgentScan) -> Result<(), StorageError> {
        self.conn.execute(
            &upsert_agent_scan_sql(),
            rusqlite::params![
                scan.scan_id,
                scan.node_id,
                scan.agent_id,
                scan.state,
                scan.capabilities_json,
                scan.note,
                scan.detected_bin,
                scan.is_custom,
                scan.scanned_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_agent_scans(&self) -> Result<Vec<AgentScan>, StorageError> {
        let sql = format!("SELECT {AGENT_SCAN_COLUMNS} FROM agent_scan ORDER BY node_id, agent_id");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], map_agent_scan)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::Query)
    }

    /// Insert a new Hub-owned session. A duplicate `session_id` is a query
    /// error from SQLite rather than a silent overwrite: the id is generated
    /// by the Hub and must never be aliased to another session.
    pub fn create_session(&self, session: &Session) -> Result<(), StorageError> {
        execute_insert(
            &self.conn,
            "session",
            SESSION_COLUMNS,
            20,
            &[
                session.session_id.clone().into(),
                session.node_id.clone().into(),
                session.agent_id.clone().into(),
                session.origin.clone().into(),
                session.title.clone().into(),
                session.cwd.clone().into(),
                session.state.clone().into(),
                session.created_at.into(),
                session.last_seq.into(),
                session.project_id.clone().into(),
                session.prompt.clone().into(),
                session.done_when_criteria.clone().into(),
                session.done_when_description.clone().into(),
                session.needs_human_acceptance.into(),
                session.failure_reason.clone().into(),
                session.allowed_node_ids_json.clone().into(),
                session.allowed_agent_ids_json.clone().into(),
                session.profile_id.clone().into(),
                session.current_execution_id.clone().into(),
                session.updated_at.into(),
            ],
        )
    }

    /// Remove a session row. Returns `false` when the id was already absent;
    /// the Hub uses this to roll back a session whose node command could not
    /// be queued.
    pub fn delete_session(&self, session_id: &str) -> Result<bool, StorageError> {
        delete_by_pk(&self.conn, "session", "session_id", session_id)
    }

    pub fn get_session(&self, session_id: &str) -> Result<Option<Session>, StorageError> {
        let sql = format!("SELECT {SESSION_COLUMNS} FROM session WHERE session_id = ?1");
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params![session_id])?;
        let row = rows.next()?;
        match row {
            Some(row) => map_session(row).map(Some).map_err(StorageError::Query),
            None => Ok(None),
        }
    }

    pub fn list_sessions(&self) -> Result<Vec<Session>, StorageError> {
        let sql = format!("SELECT {SESSION_COLUMNS} FROM session ORDER BY created_at, session_id");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], map_session)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::Query)
    }

    /// Rewrite a full session row (all mutable columns). The row must
    /// already exist; `false` means the session was unknown. Production
    /// callers use the narrower transitions below; this exists for tests
    /// and fixture seeding that reshape a row wholesale.
    pub fn update_session(&self, session: &Session) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "UPDATE session SET node_id = ?2, agent_id = ?3, origin = ?4, title = ?5,
             cwd = ?6, state = ?7, created_at = ?8, last_seq = ?9, project_id = ?10,
             prompt = ?11, done_when_criteria = ?12, done_when_description = ?13,
             needs_human_acceptance = ?14, failure_reason = ?15,
             allowed_node_ids_json = ?16, allowed_agent_ids_json = ?17,
             profile_id = ?18, current_execution_id = ?19, updated_at = ?20
             WHERE session_id = ?1",
            rusqlite::params![
                session.session_id,
                session.node_id,
                session.agent_id,
                session.origin,
                session.title,
                session.cwd,
                session.state,
                session.created_at,
                session.last_seq,
                session.project_id,
                session.prompt,
                session.done_when_criteria,
                session.done_when_description,
                session.needs_human_acceptance,
                session.failure_reason,
                session.allowed_node_ids_json,
                session.allowed_agent_ids_json,
                session.profile_id,
                session.current_execution_id,
                session.updated_at,
            ],
        )?;
        Ok(changed > 0)
    }

    /// Apply a state transition reported by a node. `false` means the session
    /// was unknown or already in a terminal state; the caller must not invent
    /// a session row from a report, and a terminal session never regresses.
    pub fn update_session_state(
        &self,
        session_id: &str,
        state: &str,
    ) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "UPDATE session SET state = ?2 WHERE session_id = ?1 \
             AND state IS NOT ?3 AND state IS NOT ?4",
            rusqlite::params![session_id, state, TASK_STATE_DONE, TASK_STATE_FAILED],
        )?;
        Ok(changed > 0)
    }

    /// Requeue a failed session for a Hub-initiated retry. This is the one
    /// sanctioned exit from a terminal state: only `failed` sessions move,
    /// and only to `queued`, so a node report can never use it to regress a
    /// `done` task. `false` means the session was missing or not failed.
    pub fn requeue_failed_session(&self, session_id: &str) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "UPDATE session SET state = ?2 WHERE session_id = ?1 AND state = ?3",
            rusqlite::params![
                session_id,
                protocol::vocabulary::TASK_STATE_QUEUED,
                TASK_STATE_FAILED
            ],
        )?;
        Ok(changed > 0)
    }

    /// Promote a conversation into a task. The three task attributes, the
    /// dispatch prompt and the pending state are written in one statement,
    /// guarded by `state IS NULL` so an already-promoted task can never be
    /// silently re-promoted. `false` means no conversation matched (missing
    /// or already a task); callers distinguish the two with a follow-up read.
    pub fn promote_session(
        &self,
        session_id: &str,
        prompt: &str,
        done_when_criteria: &str,
        done_when_description: &str,
        needs_human_acceptance: bool,
        now: i64,
    ) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "UPDATE session SET prompt = ?2, done_when_criteria = ?3, \
             done_when_description = ?4, needs_human_acceptance = ?5, state = ?6, \
             updated_at = ?7 \
             WHERE session_id = ?1 AND state IS NULL",
            rusqlite::params![
                session_id,
                prompt,
                done_when_criteria,
                done_when_description,
                needs_human_acceptance,
                protocol::vocabulary::TASK_STATE_PENDING,
                now,
            ],
        )?;
        Ok(changed > 0)
    }

    /// Return a session to a plain conversation. Task attributes are cleared
    /// and `state` becomes SQL NULL. `false` means the session does not exist.
    pub fn demote_session(&self, session_id: &str, now: i64) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "UPDATE session SET done_when_criteria = NULL, done_when_description = NULL, \
             needs_human_acceptance = 0, failure_reason = NULL, current_execution_id = NULL, \
             state = NULL, updated_at = ?2 WHERE session_id = ?1",
            rusqlite::params![session_id, now],
        )?;
        Ok(changed > 0)
    }

    /// List session-backed tasks in the given protocol states. This is the
    /// authoritative candidate source for scheduling: plain conversations
    /// have SQL NULL state and are never returned.
    pub fn list_sessions_by_state(&self, states: &[&str]) -> Result<Vec<Session>, StorageError> {
        if states.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = vec!["?"; states.len()].join(", ");
        let sql = format!(
            "SELECT {SESSION_COLUMNS} FROM session WHERE state IS NOT NULL AND state IN ({placeholders}) \
             ORDER BY created_at, session_id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(states.iter()), map_session)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::Query)
    }

    /// Append one event and advance the session's resume cursor in the same
    /// call. SQLite assigns `event_seq` monotonically; returning it lets the
    /// caller hand the exact cursor to the reporting node / HTTP client.
    pub fn append_event(&self, event: &NewEvent) -> Result<i64, StorageError> {
        self.conn.execute(
            "INSERT INTO event (session_id, node_id, kind, payload_json, fd_started_at, fd_finished_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![
                event.session_id,
                event.node_id,
                event.kind,
                event.payload_json,
                event.fd_started_at,
                event.fd_finished_at,
            ],
        )?;
        let event_seq = self.conn.last_insert_rowid();
        // `last_seq` is a cache of the highest stored event_seq. The insert
        // above is the only writer, so a plain assignment is already maximal;
        // no separate read is needed (and a missing row is not fatal here —
        // the ingress layer validates session ownership before calling).
        self.conn.execute(
            "UPDATE session SET last_seq = ?2 WHERE session_id = ?1 AND last_seq < ?2",
            rusqlite::params![event.session_id, event_seq],
        )?;
        Ok(event_seq)
    }

    /// Events strictly after `after`, in ascending sequence order. `after = 0`
    /// means from the beginning; a gap-free tail is returned when the caller
    /// resumes from a previously observed cursor.
    pub fn events_after(
        &self,
        session_id: &str,
        after: i64,
    ) -> Result<Vec<SessionEvent>, StorageError> {
        let sql = format!(
            "SELECT {EVENT_COLUMNS} FROM event WHERE session_id = ?1 AND event_seq > ?2 ORDER BY event_seq"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params![session_id, after], map_event)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::Query)
    }

    pub fn insert_join_token(&self, token: &JoinToken) -> Result<(), StorageError> {
        execute_insert(
            &self.conn,
            "join_token",
            JOIN_TOKEN_COLUMNS,
            4,
            &[
                token.token_id.clone().into(),
                token.token_hash.clone().into(),
                token.created_at.into(),
                token.used_at.into(),
            ],
        )
    }

    pub fn list_join_tokens(&self) -> Result<Vec<JoinToken>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT token_id, token_hash, created_at, used_at
             FROM join_token ORDER BY created_at ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(JoinToken {
                token_id: row.get(0)?,
                token_hash: row.get(1)?,
                created_at: row.get(2)?,
                used_at: row.get(3)?,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::Query)
    }

    pub fn delete_join_token(&self, token_id: &str) -> Result<bool, StorageError> {
        delete_by_pk(&self.conn, "join_token", "token_id", token_id)
    }

    /// Atomically redeem an unused token by hash. A single conditional UPDATE
    /// prevents two concurrent consumers from both succeeding. When the
    /// UPDATE changes no row, a follow-up existence check distinguishes an
    /// already-used token from one that never existed.
    pub fn consume_join_token(
        &self,
        token_hash: &str,
        now: i64,
    ) -> Result<ConsumeOutcome, StorageError> {
        let changed = self.conn.execute(
            "UPDATE join_token SET used_at = ?2
             WHERE token_hash = ?1 AND used_at IS NULL",
            rusqlite::params![token_hash, now],
        )?;
        if changed > 0 {
            return Ok(ConsumeOutcome::Consumed);
        }
        let exists = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM join_token WHERE token_hash = ?1)",
            rusqlite::params![token_hash],
            |row| row.get(0),
        );
        classify_join_token_existence(exists)
    }

    // ---- Stage 1: project / binding / task / execution -----------------------

    fn project_exists(&self, project_id: &str) -> Result<bool, StorageError> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM project WHERE project_id = ?1)",
                rusqlite::params![project_id],
                |row| row.get::<_, bool>(0),
            )
            .map_err(StorageError::Query)
    }

    fn load_project(&self, project_id: &str) -> Result<Project, StorageError> {
        let sql = format!("SELECT {PROJECT_COLUMNS} FROM project WHERE project_id = ?1");
        self.conn
            .query_row(&sql, rusqlite::params![project_id], map_project)
            .map_err(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => {
                    invalid(format!("project {project_id} does not exist"))
                }
                other => StorageError::Query(other),
            })
    }

    /// Insert a project. Status is validated against the protocol constants so
    /// no other layer can persist a typo; `has_code` is a plain boolean.
    pub fn insert_project(&self, project: &Project) -> Result<(), StorageError> {
        if ProjectStatus::from_wire(&project.status).is_none() {
            return Err(invalid(format!(
                "invalid project status {}",
                project.status
            )));
        }
        if project.status == PROJECT_STATUS_ARCHIVED && project.archived_at.is_none() {
            return Err(invalid("archived project requires archived_at".to_owned()));
        }
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(StorageError::Query)?;
        execute_insert(
            &tx,
            "project",
            PROJECT_COLUMNS,
            6,
            &[
                project.project_id.clone().into(),
                project.name.clone().into(),
                i64::from(project.has_code).into(),
                project.status.clone().into(),
                project.created_at.into(),
                project.archived_at.into(),
            ],
        )?;
        // Code projects get their single bare-repository record in the same
        // transaction: either both rows land or neither does. The Hub
        // records the on-disk path after `git init --bare` succeeds
        // (subtask 2); until then storage_path stays empty.
        if project.has_code {
            execute_insert(
                &tx,
                "project_repo",
                PROJECT_REPO_COLUMNS,
                5,
                &[
                    project.project_id.clone().into(),
                    project.project_id.clone().into(),
                    String::new().into(),
                    ProjectRepo::default_branch_name().to_owned().into(),
                    project.created_at.into(),
                ],
            )?;
        }
        tx.commit().map_err(StorageError::Query)
    }

    pub fn get_project(&self, project_id: &str) -> Result<Option<Project>, StorageError> {
        let sql = format!("SELECT {PROJECT_COLUMNS} FROM project WHERE project_id = ?1");
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query_map(rusqlite::params![project_id], map_project)?;
        rows.next().transpose().map_err(StorageError::Query)
    }

    pub fn list_projects(&self) -> Result<Vec<Project>, StorageError> {
        let sql = format!("SELECT {PROJECT_COLUMNS} FROM project ORDER BY created_at, project_id");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], map_project)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::Query)
    }

    /// Archive, never delete. Historical tasks and executions stay readable.
    /// Returns `false` when the project was already archived.
    pub fn archive_project(&self, project_id: &str, now: i64) -> Result<bool, StorageError> {
        self.load_project(project_id)?;
        let changed = archive_project_stmt(&self.conn, project_id, PROJECT_STATUS_ARCHIVED, now)?;
        Ok(changed > 0)
    }

    /// Restore an archived project to active and clear `archived_at`.
    /// Returns `false` when the project is not currently archived.
    pub fn restore_project(&self, project_id: &str, now: i64) -> Result<bool, StorageError> {
        self.load_project(project_id)?;
        let changed = restore_project_stmt(&self.conn, project_id, now)?;
        Ok(changed > 0)
    }

    /// Insert a `(project, device)` binding. The project must exist.
    pub fn insert_binding(&self, binding: &Binding) -> Result<(), StorageError> {
        if !self.project_exists(&binding.project_id)? {
            return Err(invalid(format!(
                "project {} does not exist; cannot bind device {}",
                binding.project_id, binding.node_id
            )));
        }
        execute_insert(
            &self.conn,
            "binding",
            BINDING_COLUMNS,
            5,
            &[
                binding.binding_id.clone().into(),
                binding.project_id.clone().into(),
                binding.node_id.clone().into(),
                binding.cwd.clone().into(),
                binding.created_at.into(),
            ],
        )
    }

    pub fn get_binding(
        &self,
        project_id: &str,
        node_id: &str,
    ) -> Result<Option<Binding>, StorageError> {
        let sql =
            format!("SELECT {BINDING_COLUMNS} FROM binding WHERE project_id = ?1 AND node_id = ?2");
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params![project_id, node_id])?;
        match rows.next()? {
            Some(row) => map_binding(row).map(Some).map_err(StorageError::Query),
            None => Ok(None),
        }
    }

    pub fn list_bindings(&self, project_id: &str) -> Result<Vec<Binding>, StorageError> {
        let sql =
            format!("SELECT {BINDING_COLUMNS} FROM binding WHERE project_id = ?1 ORDER BY node_id");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params![project_id], map_binding)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::Query)
    }

    /// Remove a device binding. Unlike a project, a binding is configuration
    /// and can be re-created; no task or execution row is touched.
    pub fn delete_binding(&self, binding_id: &str) -> Result<bool, StorageError> {
        delete_by_pk(&self.conn, "binding", "binding_id", binding_id)
    }

    /// Create an execution for a task. Both the task and its owning project
    /// must exist and agree; a binding for `(project, node)` must also exist.
    pub fn insert_execution(&self, execution: &Execution) -> Result<(), StorageError> {
        let task = self
            .get_session(&execution.task_id)?
            .filter(|session| session.state.is_some())
            .ok_or_else(|| invalid(format!("task {} does not exist", execution.task_id)))?;
        let Some(task_project_id) = task.project_id.as_deref() else {
            return Err(invalid(format!(
                "task {} has no project",
                execution.task_id
            )));
        };
        if task_project_id != execution.project_id {
            return Err(invalid(format!(
                "task {} belongs to project {}, not {}",
                execution.task_id, task_project_id, execution.project_id
            )));
        }
        let binding = self.get_binding(&execution.project_id, &execution.node_id)?;
        if binding.is_none() {
            return Err(invalid(format!(
                "node {} has no binding in project {}",
                execution.node_id, execution.project_id
            )));
        }
        validate_execution_state(&execution.state, &execution.reason)?;
        execute_insert(
            &self.conn,
            "execution",
            EXECUTION_COLUMNS,
            11,
            &[
                execution.execution_id.clone().into(),
                execution.task_id.clone().into(),
                execution.project_id.clone().into(),
                execution.node_id.clone().into(),
                execution.agent_id.clone().into(),
                execution.state.clone().into(),
                execution.reason.clone().into(),
                execution.output_json.clone().into(),
                execution.created_at.into(),
                execution.started_at.into(),
                execution.finished_at.into(),
            ],
        )
    }

    pub fn get_execution(
        &self,
        task_id: &str,
        execution_id: &str,
    ) -> Result<Option<Execution>, StorageError> {
        let sql = format!(
            "SELECT {EXECUTION_COLUMNS} FROM execution WHERE task_id = ?1 AND execution_id = ?2"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params![task_id, execution_id])?;
        match rows.next()? {
            Some(row) => map_execution(row).map(Some).map_err(StorageError::Query),
            None => Ok(None),
        }
    }

    pub fn list_executions(&self, task_id: &str) -> Result<Vec<Execution>, StorageError> {
        let sql = format!(
            "SELECT {EXECUTION_COLUMNS} FROM execution WHERE task_id = ?1 ORDER BY created_at, execution_id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params![task_id], map_execution)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::Query)
    }

    pub fn update_execution_state(
        &self,
        execution_id: &str,
        state: &str,
        reason: Option<String>,
        output_json: Option<String>,
        finished_at: Option<i64>,
    ) -> Result<bool, StorageError> {
        validate_execution_state(state, &reason)?;
        let changed = self.conn.execute(
            "UPDATE execution SET state = ?2, reason = ?3, output_json = ?4, finished_at = ?5
             WHERE execution_id = ?1",
            rusqlite::params![execution_id, state, reason, output_json, finished_at],
        )?;
        Ok(changed > 0)
    }

    /// Apply one node task-state report atomically: execution row, session
    /// state and an audit event commit together or not at all. A report
    /// whose expected current session state no longer matches (duplicate or
    /// out-of-order delivery after a terminal state) changes nothing and
    /// returns `false`, so the caller can reject it instead of silently
    /// regressing the session. A session already in a terminal state
    /// (done/failed) never regresses or advances to a different state,
    /// even when the expected state matches the terminal one.
    pub fn apply_task_state_report(&self, report: &TaskStateReport) -> Result<bool, StorageError> {
        validate_execution_state(&report.state, &report.reason)?;
        let tx = self.conn.unchecked_transaction()?;
        // `failure_reason` is the session-level projection the task API and
        // UI read, while `execution.reason` stays the per-attempt truth. A
        // failed report writes the reason into both rows in the same
        // transaction; any non-failed report clears a stale reason left by
        // an earlier failed attempt so the projection cannot contradict the
        // current state.
        let failure_reason = if report.state == TASK_STATE_FAILED {
            report.reason.as_deref()
        } else {
            None
        };
        let changed = tx.execute(
            "UPDATE session SET state = ?2, failure_reason = ?6 WHERE session_id = ?1 AND state = ?3 \
             AND NOT ((state IS ?4 OR state IS ?5) AND ?2 IS NOT state)",
            rusqlite::params![
                report.session_id,
                report.state,
                report.expected_state,
                TASK_STATE_DONE,
                TASK_STATE_FAILED,
                failure_reason
            ],
        )?;
        if changed == 0 {
            return Ok(false);
        }
        let changed = tx.execute(
            "UPDATE execution SET state = ?2, reason = ?3, output_json = ?4, finished_at = ?5
             WHERE execution_id = ?1",
            rusqlite::params![
                report.execution_id,
                report.state,
                report.reason,
                report.output_json,
                report.finished_at
            ],
        )?;
        if changed == 0 {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO event (session_id, node_id, kind, payload_json) VALUES (?1, 'hub', ?2, ?3)",
            rusqlite::params![report.session_id, report.kind, report.payload_json],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn delete_execution(&self, execution_id: &str) -> Result<bool, StorageError> {
        delete_by_pk(&self.conn, "execution", "execution_id", execution_id)
    }

    // ---- Resource library and environment profiles -------------------------

    /// Store a credential's file name and fingerprint. The plaintext secret
    /// is never passed to this layer — it lives in `<data_dir>/secrets/`.
    pub fn insert_credential(&self, credential: &Credential) -> Result<(), StorageError> {
        execute_insert(
            &self.conn,
            "credential",
            CREDENTIAL_COLUMNS,
            7,
            &[
                credential.credential_id.clone().into(),
                credential.name.clone().into(),
                credential.kind.clone().into(),
                credential.username.clone().into(),
                credential.secret_ref.clone().into(),
                credential.fingerprint.clone().into(),
                credential.created_at.into(),
            ],
        )
    }

    pub fn get_credential(&self, credential_id: &str) -> Result<Option<Credential>, StorageError> {
        let sql = format!("SELECT {CREDENTIAL_COLUMNS} FROM credential WHERE credential_id = ?1");
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params![credential_id])?;
        match rows.next()? {
            Some(row) => map_credential(row).map(Some).map_err(StorageError::Query),
            None => Ok(None),
        }
    }

    pub fn delete_credential(&self, credential_id: &str) -> Result<bool, StorageError> {
        delete_by_pk(&self.conn, "credential", "credential_id", credential_id)
    }

    /// Update a credential's mutable fields (name, kind, username, secret
    /// reference and fingerprint). `false` means the credential was unknown.
    /// The id and creation timestamp are immutable.
    pub fn update_credential(&self, credential: &Credential) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "UPDATE credential SET name = ?2, kind = ?3, username = ?4, secret_ref = ?5, \
             fingerprint = ?6 WHERE credential_id = ?1",
            rusqlite::params![
                credential.credential_id,
                credential.name,
                credential.kind,
                credential.username,
                credential.secret_ref,
                credential.fingerprint,
            ],
        )?;
        Ok(changed > 0)
    }

    pub fn insert_provider(&self, provider: &ResourceProvider) -> Result<(), StorageError> {
        execute_insert(
            &self.conn,
            "resource_provider",
            RESOURCE_PROVIDER_COLUMNS,
            6,
            &[
                provider.provider_id.clone().into(),
                provider.name.clone().into(),
                provider.kind.clone().into(),
                provider.base_url.clone().into(),
                provider.credential_id.clone().into(),
                provider.default_model.clone().into(),
            ],
        )
    }

    pub fn list_providers(&self) -> Result<Vec<ResourceProvider>, StorageError> {
        let sql = format!(
            "SELECT {RESOURCE_PROVIDER_COLUMNS} FROM resource_provider ORDER BY provider_id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], map_resource_provider)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::Query)
    }

    pub fn delete_provider(&self, provider_id: &str) -> Result<bool, StorageError> {
        delete_by_pk(&self.conn, "resource_provider", "provider_id", provider_id)
    }

    /// Update the mutable fields of a provider. `false` means the provider
    /// was unknown.
    pub fn update_provider(&self, provider: &ResourceProvider) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "UPDATE resource_provider SET name = ?2, kind = ?3, base_url = ?4, \
             credential_id = ?5, default_model = ?6 WHERE provider_id = ?1",
            rusqlite::params![
                provider.provider_id,
                provider.name,
                provider.kind,
                provider.base_url,
                provider.credential_id,
                provider.default_model,
            ],
        )?;
        Ok(changed > 0)
    }

    pub fn insert_mcp(&self, mcp: &ResourceMcp) -> Result<(), StorageError> {
        execute_insert(
            &self.conn,
            "resource_mcp",
            RESOURCE_MCP_COLUMNS,
            8,
            &[
                mcp.mcp_id.clone().into(),
                mcp.name.clone().into(),
                mcp.transport.clone().into(),
                mcp.command.clone().into(),
                mcp.args_json.clone().into(),
                mcp.url.clone().into(),
                mcp.credential_id.clone().into(),
                mcp.env_json.clone().into(),
            ],
        )
    }

    pub fn list_mcps(&self) -> Result<Vec<ResourceMcp>, StorageError> {
        let sql = format!("SELECT {RESOURCE_MCP_COLUMNS} FROM resource_mcp ORDER BY mcp_id");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], map_resource_mcp)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::Query)
    }

    pub fn delete_mcp(&self, mcp_id: &str) -> Result<bool, StorageError> {
        delete_by_pk(&self.conn, "resource_mcp", "mcp_id", mcp_id)
    }

    /// Update the mutable fields of an MCP entry. `false` means the entry
    /// was unknown.
    pub fn update_mcp(&self, mcp: &ResourceMcp) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "UPDATE resource_mcp SET name = ?2, transport = ?3, command = ?4, \
             args_json = ?5, url = ?6, credential_id = ?7, env_json = ?8 WHERE mcp_id = ?1",
            rusqlite::params![
                mcp.mcp_id,
                mcp.name,
                mcp.transport,
                mcp.command,
                mcp.args_json,
                mcp.url,
                mcp.credential_id,
                mcp.env_json,
            ],
        )?;
        Ok(changed > 0)
    }

    pub fn insert_skill(&self, skill: &ResourceSkill) -> Result<(), StorageError> {
        execute_insert(
            &self.conn,
            "resource_skill",
            RESOURCE_SKILL_COLUMNS,
            6,
            &[
                skill.skill_id.clone().into(),
                skill.name.clone().into(),
                skill.description.clone().into(),
                skill.files_json.clone().into(),
                skill.builtin.into(),
                skill.credential_id.clone().into(),
            ],
        )
    }

    pub fn list_skills(&self) -> Result<Vec<ResourceSkill>, StorageError> {
        let sql = format!("SELECT {RESOURCE_SKILL_COLUMNS} FROM resource_skill ORDER BY skill_id");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], map_resource_skill)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::Query)
    }

    pub fn delete_skill(&self, skill_id: &str) -> Result<bool, StorageError> {
        delete_by_pk(&self.conn, "resource_skill", "skill_id", skill_id)
    }

    /// Update the mutable fields of a skill. `false` means the skill was
    /// unknown.
    pub fn update_skill(&self, skill: &ResourceSkill) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "UPDATE resource_skill SET name = ?2, description = ?3, files_json = ?4, \
             builtin = ?5, credential_id = ?6 WHERE skill_id = ?1",
            rusqlite::params![
                skill.skill_id,
                skill.name,
                skill.description,
                skill.files_json,
                skill.builtin,
                skill.credential_id,
            ],
        )?;
        Ok(changed > 0)
    }

    pub fn insert_config(&self, config: &ResourceConfig) -> Result<(), StorageError> {
        execute_insert(
            &self.conn,
            "resource_config",
            RESOURCE_CONFIG_COLUMNS,
            5,
            &[
                config.config_id.clone().into(),
                config.agent_kind.clone().into(),
                config.format.clone().into(),
                config.body.clone().into(),
                config.credential_id.clone().into(),
            ],
        )
    }

    pub fn list_configs(&self) -> Result<Vec<ResourceConfig>, StorageError> {
        let sql =
            format!("SELECT {RESOURCE_CONFIG_COLUMNS} FROM resource_config ORDER BY config_id");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], map_resource_config)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::Query)
    }

    pub fn delete_config(&self, config_id: &str) -> Result<bool, StorageError> {
        delete_by_pk(&self.conn, "resource_config", "config_id", config_id)
    }

    /// Update the mutable fields of a config entry. `false` means the entry
    /// was unknown.
    pub fn update_config(&self, config: &ResourceConfig) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "UPDATE resource_config SET agent_kind = ?2, format = ?3, body = ?4, \
             credential_id = ?5 WHERE config_id = ?1",
            rusqlite::params![
                config.config_id,
                config.agent_kind,
                config.format,
                config.body,
                config.credential_id,
            ],
        )?;
        Ok(changed > 0)
    }

    pub fn insert_env_profile(&self, profile: &EnvProfile) -> Result<(), StorageError> {
        execute_insert(
            &self.conn,
            "env_profile",
            ENV_PROFILE_COLUMNS,
            9,
            &[
                profile.profile_id.clone().into(),
                profile.project_id.clone().into(),
                profile.name.clone().into(),
                profile.agent_id.clone().into(),
                profile.provider_id.clone().into(),
                profile.config_id.clone().into(),
                profile.pre_actions_json.clone().into(),
                profile.created_at.into(),
                profile.updated_at.into(),
            ],
        )
    }

    pub fn get_env_profile(&self, profile_id: &str) -> Result<Option<EnvProfile>, StorageError> {
        let sql = format!("SELECT {ENV_PROFILE_COLUMNS} FROM env_profile WHERE profile_id = ?1");
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params![profile_id])?;
        match rows.next()? {
            Some(row) => map_env_profile(row).map(Some).map_err(StorageError::Query),
            None => Ok(None),
        }
    }

    // ---- Code area (schema v5) -----------------------------------------
    // project_repo / repo_remote / repo_credential / remote_credential /
    // task_branch / git_outbox. Ownership is checked here (project and
    // repository existence) the same way insert_binding does; foreign keys
    // stay off by design.

    /// Load the single bare-repository record of a project, if any.
    pub fn get_project_repo(&self, project_id: &str) -> Result<Option<ProjectRepo>, StorageError> {
        let sql = format!("SELECT {PROJECT_REPO_COLUMNS} FROM project_repo WHERE project_id = ?1");
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params![project_id])?;
        match rows.next()? {
            Some(row) => map_project_repo(row).map(Some).map_err(StorageError::Query),
            None => Ok(None),
        }
    }

    /// Load a project_repo row by its own id.
    /// Insert the single bare-repository record of a project. The record
    /// starts with an empty `storage_path`; the Hub fills it after the bare
    /// repository is created on disk.
    pub fn insert_project_repo(&self, repo: &ProjectRepo) -> Result<(), StorageError> {
        execute_insert(
            &self.conn,
            "project_repo",
            PROJECT_REPO_COLUMNS,
            5,
            &[
                repo.repo_id.clone().into(),
                repo.project_id.clone().into(),
                repo.storage_path.clone().into(),
                repo.default_branch.clone().into(),
                repo.created_at.into(),
            ],
        )
    }

    pub fn get_project_repo_by_id(
        &self,
        repo_id: &str,
    ) -> Result<Option<ProjectRepo>, StorageError> {
        let sql = format!("SELECT {PROJECT_REPO_COLUMNS} FROM project_repo WHERE repo_id = ?1");
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params![repo_id])?;
        match rows.next()? {
            Some(row) => map_project_repo(row).map(Some).map_err(StorageError::Query),
            None => Ok(None),
        }
    }

    /// Record the on-disk path after the Hub created the bare repository.
    /// Returns `false` when the project has no repository record.
    pub fn update_project_repo_path(
        &self,
        project_id: &str,
        storage_path: &str,
    ) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "UPDATE project_repo SET storage_path = ?2 WHERE project_id = ?1",
            rusqlite::params![project_id, storage_path],
        )?;
        Ok(changed > 0)
    }

    /// Remove a project's repository record (code area disabled). Remotes,
    /// credential links and credentials of that repository are removed in
    /// the same transaction so no dangling binding survives; the Hub decides
    /// what may be disabled before calling this. Task-branch rows stay as
    /// historical session records.
    pub fn delete_project_repo(&self, project_id: &str) -> Result<bool, StorageError> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(StorageError::Query)?;
        let repo_id = {
            let mut stmt = tx.prepare("SELECT repo_id FROM project_repo WHERE project_id = ?1")?;
            let mut rows = stmt.query(rusqlite::params![project_id])?;
            match rows.next()? {
                Some(row) => Some(row.get::<_, String>(0)?),
                None => None,
            }
        };
        if let Some(repo_id) = repo_id.as_deref() {
            tx.execute(
                "DELETE FROM remote_credential WHERE remote_id IN \
                 (SELECT remote_id FROM repo_remote WHERE repo_id = ?1)",
                rusqlite::params![repo_id],
            )?;
            tx.execute(
                "DELETE FROM repo_remote WHERE repo_id = ?1",
                rusqlite::params![repo_id],
            )?;
            tx.execute(
                "DELETE FROM repo_credential WHERE repo_id = ?1",
                rusqlite::params![repo_id],
            )?;
        }
        let changed = delete_by_pk_tx(&tx, "project_repo", "project_id", project_id)?;
        tx.commit().map_err(StorageError::Query)?;
        Ok(changed)
    }

    /// Credential ids that belong to one repository, for secret-file
    /// cleanup after the rows are gone. Keyed by `repo_id` (not
    /// `project_id`): the first-create path may allocate a repo id that
    /// differs from the project id, and a project lookup would silently
    /// return an empty list there.
    pub fn repo_credential_ids(&self, repo_id: &str) -> Result<Vec<String>, StorageError> {
        let sql = "SELECT credential_id FROM repo_credential WHERE repo_id = ?1 \
                   ORDER BY credential_id";
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map(rusqlite::params![repo_id], |row| row.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::Query)
    }

    /// Insert one remote and its credential links atomically: every linked
    /// credential must already exist in the same repository pool, or the
    /// whole insert is refused. A duplicate credential id in the list is
    /// stored once.
    pub fn insert_repo_remote_with_credentials(
        &self,
        remote: &RepoRemote,
        credential_ids: &[String],
    ) -> Result<(), StorageError> {
        validate_remote_fields(remote)?;
        if !self.repo_exists(&remote.repo_id)? {
            return Err(invalid(format!(
                "repository {} does not exist; cannot bind remote {}",
                remote.repo_id, remote.remote_id
            )));
        }
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(StorageError::Query)?;
        for credential_id in credential_ids {
            let mut stmt = tx.prepare(
                "SELECT 1 FROM repo_credential WHERE credential_id = ?1 AND repo_id = ?2",
            )?;
            if !stmt.exists(rusqlite::params![credential_id, remote.repo_id])? {
                return Err(invalid(format!(
                    "credential {credential_id} does not belong to repository {}",
                    remote.repo_id
                )));
            }
        }
        execute_insert_tx(
            &tx,
            "repo_remote",
            REPO_REMOTE_COLUMNS,
            11,
            &[
                remote.remote_id.clone().into(),
                remote.repo_id.clone().into(),
                remote.name.clone().into(),
                remote.url.clone().into(),
                remote.policy.clone().into(),
                i64::from(remote.is_push_default).into(),
                i64::from(remote.is_pull_default).into(),
                remote.last_fetched_sha.clone().into(),
                remote.divergence.clone().into(),
                remote.created_at.into(),
                remote.updated_at.into(),
            ],
        )?;
        let mut seen = std::collections::HashSet::new();
        for credential_id in credential_ids {
            if seen.insert(credential_id.as_str()) {
                execute_insert_tx(
                    &tx,
                    "remote_credential",
                    REMOTE_CREDENTIAL_COLUMNS,
                    2,
                    &[
                        remote.remote_id.clone().into(),
                        credential_id.clone().into(),
                    ],
                )?;
            }
        }
        tx.commit().map_err(StorageError::Query)
    }

    pub fn get_repo_remote(&self, remote_id: &str) -> Result<Option<RepoRemote>, StorageError> {
        let sql = format!("SELECT {REPO_REMOTE_COLUMNS} FROM repo_remote WHERE remote_id = ?1");
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params![remote_id])?;
        match rows.next()? {
            Some(row) => map_repo_remote(row).map(Some).map_err(StorageError::Query),
            None => Ok(None),
        }
    }

    pub fn list_repo_remotes(&self, repo_id: &str) -> Result<Vec<RepoRemote>, StorageError> {
        let sql = format!(
            "SELECT {REPO_REMOTE_COLUMNS} FROM repo_remote WHERE repo_id = ?1 ORDER BY name"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params![repo_id], map_repo_remote)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::Query)
    }

    /// Update the mutable fields of a remote (name/url/policy/defaults and
    /// fetch tracking). Repository, id and creation time are immutable.
    pub fn update_repo_remote(&self, remote: &RepoRemote) -> Result<bool, StorageError> {
        validate_remote_fields(remote)?;
        let changed = self.conn.execute(
            "UPDATE repo_remote SET name = ?2, url = ?3, policy = ?4, \
             is_push_default = ?5, is_pull_default = ?6, last_fetched_sha = ?7, \
             divergence = ?8, updated_at = ?9 WHERE remote_id = ?1",
            rusqlite::params![
                remote.remote_id,
                remote.name,
                remote.url,
                remote.policy,
                i64::from(remote.is_push_default),
                i64::from(remote.is_pull_default),
                remote.last_fetched_sha,
                remote.divergence,
                remote.updated_at,
            ],
        )?;
        Ok(changed > 0)
    }

    /// Record the outcome of one remote fetch: the new upstream head (when
    /// observed) and the divergence verdict (`None` keeps the previous
    /// value only when `divergence` is `Some`; pass `Some("")` to clear).
    pub fn update_repo_remote_fetch(
        &self,
        remote_id: &str,
        last_fetched_sha: Option<&str>,
        divergence: Option<&str>,
        updated_at: i64,
    ) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "UPDATE repo_remote SET last_fetched_sha = COALESCE(?2, last_fetched_sha), \
             divergence = CASE WHEN ?3 IS NULL THEN divergence \
                               WHEN ?3 = '' THEN NULL ELSE ?3 END, \
             updated_at = ?4 WHERE remote_id = ?1",
            rusqlite::params![remote_id, last_fetched_sha, divergence, updated_at],
        )?;
        Ok(changed > 0)
    }

    /// Delete a remote binding and its credential links. Pooled credentials
    /// themselves survive (shared pool); drafts referencing the remote are
    /// the caller's concern.
    pub fn delete_repo_remote(&self, remote_id: &str) -> Result<bool, StorageError> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(StorageError::Query)?;
        delete_by_pk(&tx, "remote_credential", "remote_id", remote_id)?;
        let changed = delete_by_pk(&tx, "repo_remote", "remote_id", remote_id)?;
        tx.commit().map_err(StorageError::Query)?;
        Ok(changed)
    }

    pub fn get_repo_credential(
        &self,
        credential_id: &str,
    ) -> Result<Option<RepoCredential>, StorageError> {
        let sql = format!(
            "SELECT {REPO_CREDENTIAL_COLUMNS} FROM repo_credential WHERE credential_id = ?1"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params![credential_id])?;
        match rows.next()? {
            Some(row) => map_repo_credential(row)
                .map(Some)
                .map_err(StorageError::Query),
            None => Ok(None),
        }
    }

    pub fn list_repo_credentials(
        &self,
        repo_id: &str,
    ) -> Result<Vec<RepoCredential>, StorageError> {
        let sql = format!(
            "SELECT {REPO_CREDENTIAL_COLUMNS} FROM repo_credential WHERE repo_id = ?1 \
             ORDER BY credential_id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params![repo_id], map_repo_credential)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::Query)
    }

    /// Delete a pooled credential and its remote links in one transaction.
    /// The caller must have unlinked every remote first (HTTP layer checks);
    /// the secret file removal is the caller's file-system job.
    pub fn delete_repo_credential(&self, credential_id: &str) -> Result<bool, StorageError> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(StorageError::Query)?;
        delete_by_pk(&tx, "remote_credential", "credential_id", credential_id)?;
        let changed = delete_by_pk(&tx, "repo_credential", "credential_id", credential_id)?;
        tx.commit().map_err(StorageError::Query)?;
        Ok(changed)
    }

    /// Insert one pooled credential and, when `remote_id` is given, its
    /// remote link atomically. A rejected link (remote missing or belonging
    /// to another repository) rolls the credential row back, so the caller
    /// may remove the just-written secret file without leaving a usable row
    /// without the intended binding behind.
    pub fn insert_repo_credential_with_remote(
        &self,
        credential: &RepoCredential,
        remote_id: Option<&str>,
    ) -> Result<(), StorageError> {
        validate_credential_fields(credential)?;
        if !self.repo_exists(&credential.repo_id)? {
            return Err(invalid(format!(
                "repository {} does not exist; cannot store credential {}",
                credential.repo_id, credential.credential_id
            )));
        }
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(StorageError::Query)?;
        if let Some(remote_id) = remote_id {
            let mut stmt = tx.prepare("SELECT repo_id FROM repo_remote WHERE remote_id = ?1")?;
            let remote_repo = stmt
                .query_row(rusqlite::params![remote_id], |row| row.get::<_, String>(0))
                .optional()?;
            drop(stmt);
            match remote_repo.as_deref() {
                None => {
                    return Err(invalid(format!("remote {remote_id} does not exist")));
                }
                Some(remote_repo_id) if remote_repo_id != credential.repo_id => {
                    return Err(invalid(format!(
                        "remote {remote_id} does not belong to repository {}",
                        credential.repo_id
                    )));
                }
                _ => {}
            }
        }
        execute_insert_tx(
            &tx,
            "repo_credential",
            REPO_CREDENTIAL_COLUMNS,
            7,
            &[
                credential.credential_id.clone().into(),
                credential.repo_id.clone().into(),
                credential.kind.clone().into(),
                credential.username.clone().into(),
                credential.secret_ref.clone().into(),
                credential.fingerprint.clone().into(),
                credential.created_at.into(),
            ],
        )?;
        if let Some(remote_id) = remote_id {
            execute_insert_tx(
                &tx,
                "remote_credential",
                REMOTE_CREDENTIAL_COLUMNS,
                2,
                &[
                    remote_id.to_owned().into(),
                    credential.credential_id.clone().into(),
                ],
            )?;
        }
        tx.commit().map_err(StorageError::Query)
    }

    /// Link one pooled credential to one remote.
    pub fn insert_remote_credential(&self, link: &RemoteCredential) -> Result<(), StorageError> {
        execute_insert(
            &self.conn,
            "remote_credential",
            REMOTE_CREDENTIAL_COLUMNS,
            2,
            &[
                link.remote_id.clone().into(),
                link.credential_id.clone().into(),
            ],
        )
    }

    pub fn list_remote_credentials(
        &self,
        remote_id: &str,
    ) -> Result<Vec<RemoteCredential>, StorageError> {
        let sql = format!(
            "SELECT {REMOTE_CREDENTIAL_COLUMNS} FROM remote_credential \
             WHERE remote_id = ?1 ORDER BY credential_id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params![remote_id], map_remote_credential)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::Query)
    }

    pub fn delete_remote_credential(&self, link: &RemoteCredential) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "DELETE FROM remote_credential WHERE remote_id = ?1 AND credential_id = ?2",
            rusqlite::params![link.remote_id, link.credential_id],
        )?;
        Ok(changed > 0)
    }

    fn repo_exists(&self, repo_id: &str) -> Result<bool, StorageError> {
        let mut stmt = self
            .conn
            .prepare("SELECT 1 FROM project_repo WHERE repo_id = ?1")?;
        Ok(stmt.exists(rusqlite::params![repo_id])?)
    }

    /// Record (or refresh) the task branch row for one session. The row is
    /// created at dispatch time with head still unknown; `INSERT OR IGNORE`
    /// keeps a retry from rewriting the branch name or base.
    pub fn insert_task_branch(&self, branch: &TaskBranch) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT OR IGNORE INTO task_branch \
             (session_id, project_id, branch_name, base_sha, head_sha, pushed_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![
                branch.session_id,
                branch.project_id,
                branch.branch_name,
                branch.base_sha,
                branch.head_sha,
                branch.pushed_at,
            ],
        )?;
        Ok(())
    }

    pub fn get_task_branch(&self, session_id: &str) -> Result<Option<TaskBranch>, StorageError> {
        let sql = format!("SELECT {TASK_BRANCH_COLUMNS} FROM task_branch WHERE session_id = ?1");
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params![session_id])?;
        match rows.next()? {
            Some(row) => map_task_branch(row).map(Some).map_err(StorageError::Query),
            None => Ok(None),
        }
    }

    /// Advance the recorded head of a task branch (retry pushes a new head
    /// while the old one stays reachable in the bare repository).
    pub fn update_task_branch_head(
        &self,
        session_id: &str,
        head_sha: &str,
        pushed_at: i64,
    ) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "UPDATE task_branch SET head_sha = ?2, pushed_at = ?3 WHERE session_id = ?1",
            rusqlite::params![session_id, head_sha, pushed_at],
        )?;
        Ok(changed > 0)
    }

    /// Enqueue one durable outward git action. Idempotent on
    /// `idempotency_key`: a retry returns the existing row unchanged
    /// instead of duplicating the action.
    pub fn insert_git_outbox(&self, entry: &GitOutbox) -> Result<GitOutbox, StorageError> {
        validate_outbox_fields(entry)?;
        let inserted = self.conn.execute(
            "INSERT OR IGNORE INTO git_outbox \
             (outbox_id, kind, project_id, session_id, execution_id, payload_json, \
              idempotency_key, state, attempts, last_error, next_attempt_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            rusqlite::params![
                entry.outbox_id,
                entry.kind,
                entry.project_id,
                entry.session_id,
                entry.execution_id,
                entry.payload_json,
                entry.idempotency_key,
                entry.state,
                entry.attempts,
                entry.last_error,
                entry.next_attempt_at,
            ],
        )?;
        if inserted > 0 {
            return Ok(entry.clone());
        }
        match self.get_git_outbox_by_key(&entry.idempotency_key)? {
            Some(existing) => Ok(existing),
            None => Err(invalid(format!(
                "git outbox {} vanished after idempotent insert",
                entry.idempotency_key
            ))),
        }
    }

    pub fn get_git_outbox_by_key(
        &self,
        idempotency_key: &str,
    ) -> Result<Option<GitOutbox>, StorageError> {
        let sql = format!("SELECT {GIT_OUTBOX_COLUMNS} FROM git_outbox WHERE idempotency_key = ?1");
        let mut stmt = self.conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params![idempotency_key])?;
        match rows.next()? {
            Some(row) => map_git_outbox(row).map(Some).map_err(StorageError::Query),
            None => Ok(None),
        }
    }

    pub fn list_git_outbox(&self, project_id: &str) -> Result<Vec<GitOutbox>, StorageError> {
        let sql = format!(
            "SELECT {GIT_OUTBOX_COLUMNS} FROM git_outbox WHERE project_id = ?1 \
             ORDER BY rowid"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params![project_id], map_git_outbox)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::Query)
    }

    /// How long a claimed row may stay `running` before another worker
    /// pass may take it over. A worker that crashes between claim and
    /// finish leaves its row `running`; without an expiry that row would
    /// never run again and would keep `delete_repo` blocked forever.
    pub const GIT_OUTBOX_LEASE_MS: i64 = 60_000;

    /// Claim up to `limit` due actions for one project, flipping each to
    /// `running` in the same write. `next_attempt_at` is the single gate for
    /// "is this row due", so the three states it governs agree with the rest
    /// of the worker:
    /// - `pending`: due immediately unless a retry delay was set;
    /// - `failed`: due once the worker's retry delay has elapsed, which is
    ///   what makes a failed action replayable without operator input;
    /// - `running`: due once its lease ([`Self::GIT_OUTBOX_LEASE_MS`]) has
    ///   expired, which recovers a row left behind by a crashed worker and
    ///   keeps it from blocking `delete_repo` forever.
    ///
    /// The claim writes a fresh lease in the same transaction, so two workers
    /// cannot both take the same expired row.
    pub fn claim_pending_git_outbox(
        &self,
        project_id: &str,
        now: i64,
        limit: usize,
    ) -> Result<Vec<GitOutbox>, StorageError> {
        let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
        let lease_until = now.saturating_add(Self::GIT_OUTBOX_LEASE_MS);
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(StorageError::Query)?;
        let claimed_ids: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT outbox_id FROM git_outbox WHERE project_id = ?1 \
                 AND state IN ('pending', 'failed', 'running') \
                 AND (next_attempt_at IS NULL OR next_attempt_at <= ?2) \
                 ORDER BY outbox_id LIMIT ?3",
            )?;
            let rows = stmt.query_map(rusqlite::params![project_id, now, limit_i64], |row| {
                row.get::<_, String>(0)
            })?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(StorageError::Query)?
        };
        for outbox_id in &claimed_ids {
            tx.execute(
                "UPDATE git_outbox SET state = 'running', next_attempt_at = ?2 \
                 WHERE outbox_id = ?1 AND state IN ('pending', 'failed', 'running')",
                rusqlite::params![outbox_id, lease_until],
            )?;
        }
        tx.commit().map_err(StorageError::Query)?;
        let mut claimed = Vec::new();
        for outbox_id in &claimed_ids {
            let sql = format!("SELECT {GIT_OUTBOX_COLUMNS} FROM git_outbox WHERE outbox_id = ?1");
            let mut stmt = self.conn.prepare(&sql)?;
            let mut rows = stmt.query(rusqlite::params![outbox_id])?;
            if let Some(row) = rows.next()? {
                claimed.push(map_git_outbox(row).map_err(StorageError::Query)?);
            }
        }
        Ok(claimed)
    }

    /// Finish one claimed action. Only `done`/`failed` are accepted finish
    /// states; `attempts` is incremented and the error/next-attempt pair is
    /// written so a failed action can be replayed by the worker loop.
    pub fn finish_git_outbox(
        &self,
        outbox_id: &str,
        state: &str,
        last_error: Option<&str>,
        next_attempt_at: Option<i64>,
    ) -> Result<bool, StorageError> {
        if state != "done" && state != "failed" {
            return Err(invalid(format!("invalid git outbox finish state {state}")));
        }
        let changed = self.conn.execute(
            "UPDATE git_outbox SET state = ?2, attempts = attempts + 1, \
             last_error = ?3, next_attempt_at = ?4 WHERE outbox_id = ?1",
            rusqlite::params![outbox_id, state, last_error, next_attempt_at],
        )?;
        Ok(changed > 0)
    }

    /// Re-queue a failed action for the next worker pass.
    pub fn requeue_git_outbox(
        &self,
        outbox_id: &str,
        next_attempt_at: i64,
    ) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "UPDATE git_outbox SET state = 'pending', next_attempt_at = ?2 \
             WHERE outbox_id = ?1 AND state = 'failed'",
            rusqlite::params![outbox_id, next_attempt_at],
        )?;
        Ok(changed > 0)
    }

    pub fn list_env_profiles(&self, project_id: &str) -> Result<Vec<EnvProfile>, StorageError> {
        let sql = format!(
            "SELECT {ENV_PROFILE_COLUMNS} FROM env_profile WHERE project_id = ?1 ORDER BY profile_id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params![project_id], map_env_profile)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::Query)
    }

    /// Update the mutable fields of an environment profile. The project and
    /// creation timestamp are immutable.
    pub fn update_env_profile(&self, profile: &EnvProfile) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "UPDATE env_profile SET name = ?2, agent_id = ?3, provider_id = ?4, config_id = ?5, \
             pre_actions_json = ?6, updated_at = ?7 WHERE profile_id = ?1",
            rusqlite::params![
                profile.profile_id,
                profile.name,
                profile.agent_id,
                profile.provider_id,
                profile.config_id,
                profile.pre_actions_json,
                profile.updated_at,
            ],
        )?;
        Ok(changed > 0)
    }

    /// Delete an environment profile only when no session references it.
    /// Existence, the `session.profile_id` scan, and the delete run under the
    /// caller's storage lock, so a concurrent `create_session` cannot sneak a
    /// reference between check and delete (the 4b TOCTOU fix).
    pub fn delete_env_profile_if_unreferenced(
        &self,
        profile_id: &str,
    ) -> Result<ProfileDeleteOutcome, StorageError> {
        if self.get_env_profile(profile_id)?.is_none() {
            return Ok(ProfileDeleteOutcome::NotFound);
        }
        let mut stmt = self
            .conn
            .prepare("SELECT 1 FROM session WHERE profile_id = ?1 LIMIT 1")?;
        let referenced = stmt.exists(rusqlite::params![profile_id])?;
        drop(stmt);
        if referenced {
            return Ok(ProfileDeleteOutcome::InUse);
        }
        match self.delete_env_profile(profile_id)? {
            true => Ok(ProfileDeleteOutcome::Deleted),
            false => Ok(ProfileDeleteOutcome::NotFound),
        }
    }

    pub fn delete_env_profile(&self, profile_id: &str) -> Result<bool, StorageError> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(StorageError::Query)?;
        delete_by_pk(&tx, "env_profile_mcp", "profile_id", profile_id)?;
        delete_by_pk(&tx, "env_profile_skill", "profile_id", profile_id)?;
        let changed = delete_by_pk(&tx, "env_profile", "profile_id", profile_id)?;
        tx.commit().map_err(StorageError::Query)?;
        Ok(changed)
    }

    pub fn insert_env_profile_mcp(&self, link: &EnvProfileMcp) -> Result<(), StorageError> {
        execute_insert(
            &self.conn,
            "env_profile_mcp",
            ENV_PROFILE_MCP_COLUMNS,
            2,
            &[link.profile_id.clone().into(), link.mcp_id.clone().into()],
        )
    }

    pub fn list_env_profile_mcps(
        &self,
        profile_id: &str,
    ) -> Result<Vec<EnvProfileMcp>, StorageError> {
        let sql = format!(
            "SELECT {ENV_PROFILE_MCP_COLUMNS} FROM env_profile_mcp WHERE profile_id = ?1 ORDER BY mcp_id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params![profile_id], map_env_profile_mcp)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::Query)
    }

    pub fn delete_env_profile_mcp(&self, link: &EnvProfileMcp) -> Result<bool, StorageError> {
        delete_link(
            &self.conn,
            "env_profile_mcp",
            "profile_id",
            &link.profile_id,
            "mcp_id",
            &link.mcp_id,
        )
    }

    pub fn insert_env_profile_skill(&self, link: &EnvProfileSkill) -> Result<(), StorageError> {
        execute_insert(
            &self.conn,
            "env_profile_skill",
            ENV_PROFILE_SKILL_COLUMNS,
            2,
            &[link.profile_id.clone().into(), link.skill_id.clone().into()],
        )
    }

    pub fn list_env_profile_skills(
        &self,
        profile_id: &str,
    ) -> Result<Vec<EnvProfileSkill>, StorageError> {
        let sql = format!(
            "SELECT {ENV_PROFILE_SKILL_COLUMNS} FROM env_profile_skill WHERE profile_id = ?1 ORDER BY skill_id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params![profile_id], map_env_profile_skill)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::Query)
    }

    pub fn delete_env_profile_skill(&self, link: &EnvProfileSkill) -> Result<bool, StorageError> {
        delete_link(
            &self.conn,
            "env_profile_skill",
            "profile_id",
            &link.profile_id,
            "skill_id",
            &link.skill_id,
        )
    }
}

/// Pure classifier for the follow-up existence check. Extracted so the query
/// result can be classified without a live connection. On a live connection
/// the preceding UPDATE fails first when the table is gone; this classifier
/// only maps the SELECT result after that UPDATE has succeeded.
fn archive_project_stmt(
    conn: &rusqlite::Connection,
    project_id: &str,
    status: &str,
    now: i64,
) -> Result<usize, StorageError> {
    conn.execute(
        "UPDATE project SET status = ?2, archived_at = ?3
         WHERE project_id = ?1 AND status != ?2",
        rusqlite::params![project_id, status, now],
    )
    .map_err(StorageError::Query)
}

/// Restore only from the archived state, mirroring `archive_project_stmt` but
/// clearing `archived_at` instead of stamping it. `now` is accepted for
/// signature parity with `archive_project`; the restore does not persist it.
fn restore_project_stmt(
    conn: &rusqlite::Connection,
    project_id: &str,
    _now: i64,
) -> Result<usize, StorageError> {
    conn.execute(
        "UPDATE project SET status = ?2, archived_at = NULL
         WHERE project_id = ?1 AND status = ?3",
        rusqlite::params![project_id, PROJECT_STATUS_ACTIVE, PROJECT_STATUS_ARCHIVED],
    )
    .map_err(StorageError::Query)
}

#[cfg(test)]
fn invalid_reason(error: &StorageError) -> Option<&str> {
    match error {
        StorageError::Query(rusqlite::Error::InvalidParameterName(reason)) => Some(reason),
        _ => None,
    }
}

fn classify_join_token_existence(
    exists: Result<bool, rusqlite::Error>,
) -> Result<ConsumeOutcome, StorageError> {
    match exists {
        Ok(true) => Ok(ConsumeOutcome::AlreadyUsed),
        Ok(false) => Ok(ConsumeOutcome::NotFound),
        Err(error) => Err(StorageError::Query(error)),
    }
}

impl From<rusqlite::Error> for StorageError {
    fn from(error: rusqlite::Error) -> Self {
        StorageError::Query(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::vocabulary::TASK_STATE_PENDING;
    use test_support::TempDb;

    fn storage_temp_db() -> TempDb {
        TempDb::new("fd-storage", |_| {}).expect("create temp db dir")
    }

    fn sample_device(node_id: &str) -> Device {
        Device {
            node_id: node_id.to_string(),
            fingerprint: "a1b2c3d4e5f60718".to_string(),
            display_name: String::new(),
            status: DEVICE_STATUS_ONLINE.to_string(),
            last_heartbeat: Some(100),
            meta_json: "{}".to_string(),
            created_at: 1,
        }
    }

    #[test]
    fn open_sets_wal_busy_timeout_and_creates_four_tables() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let journal_mode: String = storage
            .conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .expect("read journal mode");
        let busy_timeout: i64 = storage
            .conn
            .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
            .expect("read busy timeout");
        assert_eq!(journal_mode, "wal");
        assert_eq!(busy_timeout, 5000);
        let mut stmt = storage
            .conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .expect("prepare table query");
        let names: Vec<String> = stmt
            .query_map([], |row| row.get(0))
            .expect("query tables")
            .collect::<Result<_, _>>()
            .expect("collect table names");
        for required in ["agent_scan", "device", "event", "session"] {
            assert!(
                names.iter().any(|name| name == required),
                "missing table {required}"
            );
        }
    }

    #[test]
    fn open_creates_join_token_table() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let mut stmt = storage
            .conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'join_token'")
            .expect("prepare join_token lookup");
        let names: Vec<String> = stmt
            .query_map([], |row| row.get(0))
            .expect("query join_token")
            .collect::<Result<_, _>>()
            .expect("collect names");
        assert_eq!(names, vec!["join_token".to_owned()]);
        let mut stmt = storage
            .conn
            .prepare("PRAGMA table_info(join_token)")
            .expect("prepare table_info");
        let columns: Vec<(String, String, bool)> = stmt
            .query_map([], |row| Ok((row.get(1)?, row.get(2)?, row.get(5)?)))
            .expect("query table_info")
            .collect::<Result<_, _>>()
            .expect("collect columns");
        assert_eq!(
            columns,
            vec![
                ("token_id".to_owned(), "TEXT".to_owned(), true),
                ("token_hash".to_owned(), "TEXT".to_owned(), false),
                ("created_at".to_owned(), "INTEGER".to_owned(), false),
                ("used_at".to_owned(), "INTEGER".to_owned(), false),
            ]
        );
    }

    #[test]
    fn open_returns_err_for_unwritable_path() {
        let db = storage_temp_db();
        let impossible = db.path().join("missing-parent").join("db.sqlite");
        assert!(Storage::open(&impossible).is_err());
    }

    #[test]
    fn open_migrates_legacy_device_table_without_display_name() {
        let db = storage_temp_db();
        // Recreate the shipped v0.3.0 schema: device has no display_name yet.
        {
            let conn = rusqlite::Connection::open(db.path()).expect("create legacy db");
            conn.execute_batch(
                "CREATE TABLE device (
                    node_id TEXT PRIMARY KEY,
                    fingerprint TEXT NOT NULL,
                    status TEXT NOT NULL,
                    last_heartbeat INTEGER,
                    meta_json TEXT NOT NULL,
                    created_at INTEGER NOT NULL
                 );
                 INSERT INTO device (node_id, fingerprint, status, last_heartbeat, meta_json, created_at)
                 VALUES ('legacy-node', 'a1b2c3d4e5f60718', 'offline', 42, '{\"legacy\":true}', 7);",
            )
            .expect("create legacy schema and row");
        }

        // Reopening through Storage must add the column in place and leave
        // existing data intact.
        let storage = Storage::open(&db.path()).expect("open legacy db");
        let expected = Device {
            node_id: "legacy-node".to_owned(),
            fingerprint: "a1b2c3d4e5f60718".to_owned(),
            display_name: String::new(),
            status: DEVICE_STATUS_OFFLINE.to_owned(),
            last_heartbeat: Some(42),
            meta_json: "{\"legacy\":true}".to_owned(),
            created_at: 7,
        };
        assert_eq!(
            storage
                .get_device("legacy-node")
                .expect("get migrated device"),
            Some(expected.clone())
        );
        assert_eq!(
            storage.list_devices().expect("list migrated devices"),
            vec![expected]
        );

        // Migration is idempotent: reopening the already-migrated database
        // must not fail or re-add the column.
        drop(storage);
        let reopened = Storage::open(&db.path()).expect("reopen migrated db");
        assert_eq!(
            reopened
                .get_device("legacy-node")
                .expect("get device after reopen")
                .expect("device exists")
                .display_name,
            ""
        );
    }

    #[test]
    fn upsert_get_and_mark_offline_round_trip() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let device = sample_device("node-1");
        storage.upsert_device(&device).expect("insert device");
        assert_eq!(
            storage.get_device("node-1").expect("get device"),
            Some(device.clone())
        );

        let updated = Device {
            fingerprint: "0011223344556677".to_string(),
            last_heartbeat: Some(200),
            ..device
        };
        storage.upsert_device(&updated).expect("update device");
        assert_eq!(
            storage.get_device("node-1").expect("get updated"),
            Some(updated)
        );

        storage.mark_offline("node-1").expect("mark offline");
        let marked = storage
            .get_device("node-1")
            .expect("get marked")
            .expect("device exists");
        assert_eq!(marked.status, "offline");
        assert_eq!(marked.last_heartbeat, Some(200));
        assert_eq!(storage.get_device("missing").expect("get missing"), None);
    }

    #[test]
    fn upsert_preserves_created_at_on_conflict() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let original = sample_device("node-created-at");
        storage.upsert_device(&original).expect("insert device");

        let updated = Device {
            fingerprint: "ffeeddccbbaa9988".to_string(),
            status: DEVICE_STATUS_OFFLINE.to_string(),
            last_heartbeat: Some(999),
            meta_json: "{\"updated\":true}".to_string(),
            created_at: original.created_at + 5_000,
            ..original.clone()
        };
        storage.upsert_device(&updated).expect("update device");

        let stored = storage
            .get_device("node-created-at")
            .expect("get updated device")
            .expect("device exists");
        assert_eq!(stored.created_at, original.created_at);
        assert_eq!(stored.fingerprint, updated.fingerprint);
        assert_eq!(stored.status, updated.status);
        assert_eq!(stored.last_heartbeat, updated.last_heartbeat);
        assert_eq!(stored.meta_json, updated.meta_json);
    }

    #[test]
    fn upsert_sql_is_derived_from_device_columns_in_both_directions() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");

        // Ground truth is the shipped DDL, not `DEVICE_COLUMNS`: if the constant
        // and the table diverge, `execute` fails with "table device has N
        // columns but M values were supplied" — the original bug shape.
        let mut stmt = storage
            .conn
            .prepare("PRAGMA table_info(device)")
            .expect("prepare table_info");
        let table_columns: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .expect("query table_info")
            .collect::<Result<_, _>>()
            .expect("collect table columns");
        assert_eq!(
            device_column_names(),
            table_columns.iter().map(String::as_str).collect::<Vec<_>>(),
            "DEVICE_COLUMNS and the device DDL must list the same columns in the same order"
        );

        // One placeholder per constant column, numbered 1..=N in constant order.
        let expected_placeholders = (1..=table_columns.len())
            .map(|index| format!("?{index}"))
            .collect::<Vec<_>>();
        assert_eq!(device_placeholders(), expected_placeholders);

        let sql = upsert_device_sql();
        let (insert_clause, conflict_clause) = sql
            .split_once(" ON CONFLICT(node_id) DO UPDATE SET ")
            .expect("upsert SQL keeps its conflict clause");
        assert_eq!(
            insert_clause,
            format!(
                "INSERT INTO device ({DEVICE_COLUMNS}) VALUES ({})",
                expected_placeholders.join(", ")
            )
        );
        // Every mutable non-key column is refreshed on conflict; the key and
        // the immutable creation timestamp are not.
        for column in table_columns
            .iter()
            .filter(|column| column.as_str() != "node_id" && column.as_str() != "created_at")
        {
            assert!(
                conflict_clause.contains(&format!("{column} = excluded.{column}")),
                "conflict clause must update {column}"
            );
        }
        assert!(!conflict_clause.contains("node_id = excluded.node_id"));
        assert!(!conflict_clause.contains("created_at = excluded.created_at"));
        // The generated statement is valid SQLite against the shipped DDL.
        assert!(storage.conn.prepare(&sql).is_ok());
    }

    #[test]
    fn upsert_write_order_matches_device_columns() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        // Each binding lands in the constant's column position; swapping two
        // binds in from_row/params would surface as a cross-column mismatch.
        let device = Device {
            node_id: "node-order".to_string(),
            fingerprint: "fingerprint-order".to_string(),
            display_name: "命名顺序".to_string(),
            status: DEVICE_STATUS_OFFLINE.to_string(),
            last_heartbeat: Some(4242),
            meta_json: "{\"order\":true}".to_string(),
            created_at: 777,
        };
        storage.upsert_device(&device).expect("insert device");
        let row: (String, String, String, String, Option<i64>, String, i64) = storage
            .conn
            .query_row(
                &format!("SELECT {DEVICE_COLUMNS} FROM device WHERE node_id = ?1"),
                rusqlite::params!["node-order"],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                        row.get(6)?,
                    ))
                },
            )
            .expect("read back raw columns");
        assert_eq!(
            row,
            (
                device.node_id.clone(),
                device.fingerprint.clone(),
                device.display_name.clone(),
                device.status.clone(),
                device.last_heartbeat,
                device.meta_json.clone(),
                device.created_at,
            )
        );
    }

    #[test]
    fn query_error_propagates_as_storage_error() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .conn
            .execute_batch("DROP TABLE device")
            .expect("drop device table");
        let error = storage.get_device("node-1").expect_err("query must fail");
        assert!(matches!(error, StorageError::Query(_)));
    }

    #[test]
    fn upsert_device_propagates_query_error() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .conn
            .execute_batch("DROP TABLE device")
            .expect("drop device table");

        let error = storage
            .upsert_device(&sample_device("node-1"))
            .expect_err("upsert must fail");
        assert!(matches!(error, StorageError::Query(_)));
    }

    #[test]
    fn rename_device_updates_only_display_name_and_reports_missing() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let original = sample_device("node-rename");
        storage.upsert_device(&original).expect("insert device");

        assert!(storage
            .rename_device("node-rename", "我的机器")
            .expect("rename existing"));
        let renamed = storage
            .get_device("node-rename")
            .expect("read renamed")
            .expect("device exists");
        assert_eq!(renamed.display_name, "我的机器");
        assert_eq!(renamed.fingerprint, original.fingerprint);
        assert_eq!(renamed.status, original.status);
        assert_eq!(renamed.last_heartbeat, original.last_heartbeat);
        assert_eq!(renamed.created_at, original.created_at);

        assert!(!storage
            .rename_device("missing-node", "ghost")
            .expect("rename missing"));
        assert_eq!(
            storage.get_device("missing-node").expect("read missing"),
            None
        );
    }

    #[test]
    fn rename_device_propagates_query_error() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .conn
            .execute_batch("DROP TABLE device")
            .expect("drop device table");
        assert!(matches!(
            storage
                .rename_device("node-1", "name")
                .expect_err("rename must fail"),
            StorageError::Query(_)
        ));
    }

    #[test]
    fn mark_offline_propagates_query_error() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .conn
            .execute_batch("DROP TABLE device")
            .expect("drop device table");

        let error = storage
            .mark_offline("node-1")
            .expect_err("mark_offline must fail");
        assert!(matches!(error, StorageError::Query(_)));
    }

    #[test]
    fn list_devices_returns_all_devices_sorted_by_node_id() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        assert!(storage.list_devices().expect("list empty").is_empty());

        storage
            .upsert_device(&sample_device("node-2"))
            .expect("insert node-2");
        storage
            .upsert_device(&sample_device("node-1"))
            .expect("insert node-1");
        let devices = storage.list_devices().expect("list devices");
        let ids: Vec<&str> = devices
            .iter()
            .map(|device| device.node_id.as_str())
            .collect();
        assert_eq!(ids, vec!["node-1", "node-2"]);
    }

    #[test]
    fn list_devices_propagates_query_error() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .conn
            .execute_batch("DROP TABLE device")
            .expect("drop device table");
        let error = storage.list_devices().expect_err("list_devices must fail");
        assert!(matches!(error, StorageError::Query(_)));
    }

    fn sample_agent_scan(scan_id: &str, node_id: &str, agent_id: &str) -> AgentScan {
        AgentScan {
            scan_id: scan_id.to_owned(),
            node_id: node_id.to_owned(),
            agent_id: agent_id.to_owned(),
            state: "ready".to_owned(),
            capabilities_json: "[]".to_owned(),
            note: None,
            detected_bin: Some("/usr/bin/codex".to_owned()),
            is_custom: false,
            scanned_at: 1,
        }
    }

    #[test]
    fn upsert_and_list_agent_scans_sorted_and_overwritten() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        assert!(storage.list_agent_scans().expect("list empty").is_empty());

        storage
            .upsert_agent_scan(&sample_agent_scan("s-2", "node-1", "b-agent"))
            .expect("insert b");
        storage
            .upsert_agent_scan(&sample_agent_scan("s-1", "node-1", "a-agent"))
            .expect("insert a");
        let scans = storage.list_agent_scans().expect("list scans");
        let ids: Vec<&str> = scans.iter().map(|scan| scan.agent_id.as_str()).collect();
        assert_eq!(ids, vec!["a-agent", "b-agent"]);

        let updated = AgentScan {
            state: "unavailable".to_owned(),
            note: Some("timeout".to_owned()),
            scanned_at: 2,
            ..sample_agent_scan("s-1", "node-1", "a-agent")
        };
        storage
            .upsert_agent_scan(&updated)
            .expect("update existing scan_id");
        let scans = storage.list_agent_scans().expect("list updated");
        let first = scans
            .iter()
            .find(|scan| scan.scan_id == "s-1")
            .expect("scan exists");
        assert_eq!(first.state, "unavailable");
        assert_eq!(first.note.as_deref(), Some("timeout"));
        assert_eq!(first.scanned_at, 2);
    }

    #[test]
    fn agent_scan_sql_is_derived_from_shipped_ddl() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let mut stmt = storage
            .conn
            .prepare("PRAGMA table_info(agent_scan)")
            .expect("prepare table_info");
        let table_columns: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .expect("query table_info")
            .collect::<Result<_, _>>()
            .expect("collect columns");
        assert_eq!(
            agent_scan_column_names(),
            table_columns.iter().map(String::as_str).collect::<Vec<_>>()
        );
        let sql = upsert_agent_scan_sql();
        assert_eq!(
            agent_scan_placeholders(),
            (1..=table_columns.len())
                .map(|index| format!("?{index}"))
                .collect::<Vec<_>>()
        );
        assert!(sql.contains("state = excluded.state"));
        assert!(!sql.contains("scan_id = excluded.scan_id"));
        assert!(storage.conn.prepare(&sql).is_ok());
    }

    #[test]
    fn agent_scan_queries_propagate_query_errors() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .conn
            .execute_batch("DROP TABLE agent_scan")
            .expect("drop agent_scan table");
        assert!(matches!(
            storage
                .upsert_agent_scan(&sample_agent_scan("s", "n", "a"))
                .expect_err("upsert must fail"),
            StorageError::Query(_)
        ));
        assert!(matches!(
            storage.list_agent_scans().expect_err("list must fail"),
            StorageError::Query(_)
        ));
    }

    fn sample_session(id: &str, node: &str, created_at: i64) -> Session {
        Session {
            session_id: id.to_owned(),
            node_id: node.to_owned(),
            agent_id: "dsh".to_owned(),
            origin: "fd_created".to_owned(),
            title: Some("first question".to_owned()),
            cwd: "/workspace".to_owned(),
            state: None,
            created_at,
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
        }
    }

    fn sample_event(session_id: &str, node: &str, kind: &str) -> NewEvent {
        NewEvent {
            session_id: session_id.to_owned(),
            node_id: node.to_owned(),
            kind: kind.to_owned(),
            payload_json: "{\"text\":\"hello\"}".to_owned(),
            fd_started_at: Some(10),
            fd_finished_at: None,
        }
    }

    #[test]
    fn session_crud_and_state_replay() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        assert!(storage.list_sessions().expect("list empty").is_empty());
        assert_eq!(storage.get_session("missing").expect("get missing"), None);

        storage
            .create_session(&sample_session("s-2", "node-b", 200))
            .expect("create s-2");
        storage
            .create_session(&sample_session("s-1", "node-a", 100))
            .expect("create s-1");
        let sessions = storage.list_sessions().expect("list sessions");
        let ids: Vec<&str> = sessions
            .iter()
            .map(|session| session.session_id.as_str())
            .collect();
        assert_eq!(ids, vec!["s-1", "s-2"]);
        assert_eq!(
            storage.get_session("s-1").expect("get s-1"),
            Some(sample_session("s-1", "node-a", 100))
        );

        // Replaying state transitions in order ends at the last value; an
        // unknown session is reported as an unchanged row, never inserted.
        assert!(storage
            .update_session_state("s-1", "Running")
            .expect("state Running"));
        assert!(storage
            .update_session_state("s-1", "WaitingPermission")
            .expect("state WaitingPermission"));
        assert!(storage
            .update_session_state("s-1", "Running")
            .expect("replay state Running"));
        assert_eq!(
            storage
                .get_session("s-1")
                .expect("get after replay")
                .expect("session exists")
                .state
                .as_deref(),
            Some("Running")
        );
        assert!(!storage
            .update_session_state("missing", "Failed")
            .expect("unknown session unchanged"));
        assert_eq!(storage.get_session("missing").expect("still missing"), None);
    }

    #[test]
    fn session_promote_demote_and_state_filter_cover_task_attributes() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let mut conversation = sample_session("chat", "node", 1);
        conversation.state = None;
        storage
            .create_session(&conversation)
            .expect("create conversation");
        let mut task = sample_session("task", "node", 2);
        task.state = Some(protocol::vocabulary::TASK_STATE_REVIEW.to_owned());
        task.done_when_description = Some("review me".to_owned());
        storage.create_session(&task).expect("create task");

        assert!(storage
            .list_sessions_by_state(&[])
            .expect("empty states")
            .is_empty());
        let review = storage
            .list_sessions_by_state(&[protocol::vocabulary::TASK_STATE_REVIEW])
            .expect("list review");
        assert_eq!(
            review
                .iter()
                .map(|session| session.session_id.as_str())
                .collect::<Vec<_>>(),
            vec!["task"]
        );
        assert!(storage
            .list_sessions_by_state(&[protocol::vocabulary::TASK_STATE_PENDING])
            .expect("no pending")
            .is_empty());
        assert_eq!(
            storage
                .get_session("chat")
                .expect("conversation")
                .expect("conversation exists")
                .state,
            None
        );

        assert!(storage
            .promote_session("chat", "fix the bug", "[\"c1\"]", "done", false, 50)
            .expect("promote conversation"));
        let promoted = storage
            .get_session("chat")
            .expect("promoted")
            .expect("exists");
        assert_eq!(
            promoted.state.as_deref(),
            Some(protocol::vocabulary::TASK_STATE_PENDING)
        );
        assert_eq!(promoted.done_when_criteria.as_deref(), Some("[\"c1\"]"));
        assert_eq!(promoted.done_when_description.as_deref(), Some("done"));
        assert!(!promoted.needs_human_acceptance);
        assert_eq!(promoted.updated_at, Some(50));
        assert!(!storage
            .promote_session("missing", "p", "[]", "gone", true, 51)
            .expect("promote missing"));

        assert!(storage
            .demote_session("chat", 60)
            .expect("demote promoted task"));
        let demoted = storage
            .get_session("chat")
            .expect("demoted")
            .expect("exists");
        assert_eq!(demoted.state, None);
        assert_eq!(demoted.done_when_criteria, None);
        assert_eq!(demoted.done_when_description, None);
        assert!(!demoted.needs_human_acceptance);
        assert_eq!(demoted.updated_at, Some(60));
        assert!(!storage
            .demote_session("missing", 61)
            .expect("demote missing"));

        storage
            .conn
            .execute_batch("DROP TABLE session")
            .expect("drop session table");
        assert!(matches!(
            storage.promote_session("chat", "p", "[]", "x", false, 62),
            Err(StorageError::Query(_))
        ));
        assert!(matches!(
            storage.demote_session("chat", 62),
            Err(StorageError::Query(_))
        ));
        assert!(matches!(
            storage.list_sessions_by_state(&["pending"]),
            Err(StorageError::Query(_))
        ));
    }

    #[test]
    fn session_state_nullable_migration_preserves_rows_and_rejects_residue() {
        let db = storage_temp_db();
        {
            let conn = rusqlite::Connection::open(db.path()).expect("open legacy db");
            conn.execute_batch(
                "PRAGMA user_version = 2;
                 CREATE TABLE session (
                    session_id TEXT PRIMARY KEY,
                    node_id TEXT NOT NULL,
                    agent_id TEXT NOT NULL,
                    origin TEXT NOT NULL,
                    title TEXT,
                    cwd TEXT NOT NULL,
                    state TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    last_seq INTEGER NOT NULL,
                    project_id TEXT,
                    prompt TEXT,
                    done_when_criteria TEXT,
                    done_when_description TEXT,
                    needs_human_acceptance INTEGER NOT NULL DEFAULT 0,
                    failure_reason TEXT,
                    allowed_node_ids_json TEXT,
                    allowed_agent_ids_json TEXT,
                    current_execution_id TEXT,
                    updated_at INTEGER
                 );
                 INSERT INTO session (
                    session_id, node_id, agent_id, origin, title, cwd, state, created_at,
                    last_seq, project_id, prompt, done_when_criteria, done_when_description,
                    needs_human_acceptance, failure_reason, allowed_node_ids_json,
                    allowed_agent_ids_json, current_execution_id, updated_at
                 )
                 VALUES ('s1','n1','a1','fd_created','title','/work','Idle',1,0,NULL,NULL,NULL,NULL,0,NULL,NULL,NULL,NULL,NULL);",
            )
            .expect("create version-2 session schema");
        }
        let storage = Storage::open(&db.path()).expect("migrate to current version");
        assert_eq!(user_version(&storage.conn), SCHEMA_VERSION);
        assert!(!table_exists(&storage.conn, "session_new").expect("check residue"));
        let migrated = storage
            .get_session("s1")
            .expect("get migrated session")
            .expect("row preserved");
        assert_eq!(migrated.state, None);
        assert_eq!(migrated.title.as_deref(), Some("title"));
        assert!(storage
            .demote_session("s1", 2)
            .expect("nullable after migration"));
        assert_eq!(
            storage
                .get_session("s1")
                .expect("get demoted")
                .expect("exists")
                .state,
            None
        );

        let blocked = storage_temp_db();
        {
            let conn = rusqlite::Connection::open(blocked.path()).expect("open blocked db");
            conn.execute_batch(
                "PRAGMA user_version = 2;
                 CREATE TABLE session (session_id TEXT PRIMARY KEY);
                 CREATE TABLE session_new (session_id TEXT PRIMARY KEY);",
            )
            .expect("create residue");
        }
        let error = match Storage::open(&blocked.path()) {
            Ok(_) => panic!("residue must fail migration"),
            Err(error) => error,
        };
        assert!(
            error.to_string().contains("session state migration failed"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn unknown_legacy_project_shape_fails_open_without_advancing_version() {
        // A pre-v2 database whose project shape is neither center, mirror nor
        // isolated (or is the empty string) cannot be migrated safely: the
        // `has_code` mapping is unknowable, so open must fail and the whole
        // migration transaction must roll back, leaving user_version unmoved.
        for shape in ["sphere", ""] {
            let db = storage_temp_db();
            {
                let conn = rusqlite::Connection::open(db.path()).expect("open legacy db");
                conn.execute(
                    "CREATE TABLE project (
                         project_id TEXT PRIMARY KEY,
                         name TEXT NOT NULL,
                         status TEXT NOT NULL DEFAULT 'active',
                         shape TEXT NOT NULL DEFAULT 'center',
                         summary TEXT,
                         created_at INTEGER NOT NULL,
                         updated_at INTEGER NOT NULL
                     )",
                    [],
                )
                .expect("create legacy project table");
                conn.execute(
                    "INSERT INTO project (project_id, name, shape, created_at, updated_at) \
                     VALUES ('p1', 'legacy', ?1, 1, 1)",
                    rusqlite::params![shape],
                )
                .expect("insert legacy project");
            }
            let error = match Storage::open(&db.path()) {
                Ok(_) => panic!("unknown legacy shape must fail migration"),
                Err(error) => error,
            };
            assert!(
                error.to_string().contains("unknown legacy shape"),
                "unexpected error for shape {shape:?}: {error}"
            );
            let conn = rusqlite::Connection::open(db.path()).expect("reopen legacy db");
            assert_eq!(
                user_version(&conn),
                0,
                "user_version must not advance when shape {shape:?} migration fails"
            );
        }
    }

    #[test]
    fn terminal_session_state_never_regresses() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .insert_project(&sample_project("p1"))
            .expect("create project");
        storage
            .insert_binding(&sample_binding("b1", "p1", "node"))
            .expect("create binding");
        let mut session = sample_session("task", "node", 1);
        session.state = Some(protocol::vocabulary::TASK_STATE_PENDING.to_owned());
        session.project_id = Some("p1".to_owned());
        storage.create_session(&session).expect("create task");

        assert!(storage
            .update_session_state("task", protocol::vocabulary::TASK_STATE_DONE)
            .expect("pending to done"));
        assert!(!storage
            .update_session_state("task", protocol::vocabulary::TASK_STATE_PENDING)
            .expect("done must refuse pending"));
        assert!(!storage
            .update_session_state("task", protocol::vocabulary::TASK_STATE_FAILED)
            .expect("done must refuse failed"));
        assert_eq!(
            storage
                .get_session("task")
                .expect("get session")
                .expect("session exists")
                .state
                .as_deref(),
            Some(protocol::vocabulary::TASK_STATE_DONE)
        );

        // The atomic report path enforces the same rule: a report whose
        // expected state is the terminal state itself still cannot move the
        // session to a different state, and nothing else is written.
        let execution = Execution {
            execution_id: "e1".to_owned(),
            task_id: "task".to_owned(),
            project_id: "p1".to_owned(),
            node_id: "node".to_owned(),
            agent_id: "dsh".to_owned(),
            state: protocol::vocabulary::TASK_STATE_PENDING.to_owned(),
            reason: None,
            output_json: None,
            created_at: 2,
            started_at: None,
            finished_at: None,
        };
        storage
            .insert_execution(&execution)
            .expect("create execution");
        let events_before = storage
            .events_after("task", 0)
            .expect("events before")
            .len();
        let report = TaskStateReport {
            session_id: "task".to_owned(),
            expected_state: protocol::vocabulary::TASK_STATE_DONE.to_owned(),
            execution_id: "e1".to_owned(),
            state: protocol::vocabulary::TASK_STATE_PENDING.to_owned(),
            reason: None,
            output_json: None,
            finished_at: None,
            kind: "task_state_reported".to_owned(),
            payload_json: "{}".to_owned(),
        };
        assert!(!storage
            .apply_task_state_report(&report)
            .expect("terminal report refused"));
        assert_eq!(
            storage
                .get_session("task")
                .expect("get session after report")
                .expect("session exists")
                .state
                .as_deref(),
            Some(protocol::vocabulary::TASK_STATE_DONE)
        );
        assert_eq!(
            storage.events_after("task", 0).expect("events after").len(),
            events_before,
            "refused report must not write an audit event"
        );

        // Hub-initiated retry is the one sanctioned terminal exit: a failed
        // session requeues, while done/pending/missing sessions refuse.
        let mut failed = sample_session("task-retry", "node", 1);
        failed.state = Some(protocol::vocabulary::TASK_STATE_FAILED.to_owned());
        storage.create_session(&failed).expect("create failed task");
        assert!(storage
            .requeue_failed_session("task-retry")
            .expect("failed requeues"));
        assert_eq!(
            storage
                .get_session("task-retry")
                .expect("get retried session")
                .expect("session exists")
                .state
                .as_deref(),
            Some(protocol::vocabulary::TASK_STATE_QUEUED)
        );
        assert!(!storage
            .requeue_failed_session("task")
            .expect("done must not requeue"));
        assert!(!storage
            .requeue_failed_session("task-retry")
            .expect("queued must not requeue again"));
        assert!(!storage
            .requeue_failed_session("missing")
            .expect("missing must not requeue"));
    }

    #[test]
    fn delete_session_covers_present_absent_and_query_error() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .create_session(&sample_session("s", "node", 1))
            .expect("create session");
        assert!(storage.delete_session("s").expect("delete existing"));
        assert_eq!(storage.get_session("s").expect("get after delete"), None);
        assert!(!storage.delete_session("s").expect("delete absent"));

        storage
            .conn
            .execute_batch("DROP TABLE session")
            .expect("drop session table");
        assert!(matches!(
            storage.delete_session("s").expect_err("delete must fail"),
            StorageError::Query(_)
        ));
    }

    #[test]
    fn append_event_is_monotonic_and_events_after_is_incremental() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .create_session(&sample_session("s", "node", 1))
            .expect("create session");
        storage
            .create_session(&sample_session("other", "node", 2))
            .expect("create other session");

        let first = storage
            .append_event(&sample_event("s", "node", "prompt"))
            .expect("append first");
        let second = storage
            .append_event(&sample_event("s", "node", "text"))
            .expect("append second");
        let third = storage
            .append_event(&sample_event("other", "node", "text"))
            .expect("append other session");
        assert!(
            first < second && second < third,
            "event_seq must be monotonic"
        );

        assert_eq!(
            storage.events_after("s", third).expect("empty tail").len(),
            0
        );
        let resumed = storage
            .events_after("s", first)
            .expect("resume after first");
        assert_eq!(resumed.len(), 1);
        assert_eq!(resumed[0].event_seq, second);
        assert_eq!(resumed[0].kind, "text");
        assert_eq!(resumed[0].fd_started_at, Some(10));
        assert_eq!(resumed[0].fd_finished_at, None);
        let all = storage.events_after("s", 0).expect("all events");
        assert_eq!(
            all.iter().map(|event| event.event_seq).collect::<Vec<_>>(),
            vec![first, second]
        );
        let stored = storage
            .get_session("s")
            .expect("get session")
            .expect("session exists");
        assert_eq!(stored.last_seq, second, "last_seq mirrors newest event_seq");
    }

    #[test]
    fn session_and_event_queries_propagate_query_errors() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .conn
            .execute_batch("DROP TABLE session")
            .expect("drop session table");
        assert!(matches!(
            storage
                .create_session(&sample_session("s", "n", 1))
                .expect_err("create must fail"),
            StorageError::Query(_)
        ));
        assert!(matches!(
            storage.get_session("s").expect_err("get must fail"),
            StorageError::Query(_)
        ));
        assert!(matches!(
            storage.list_sessions().expect_err("list must fail"),
            StorageError::Query(_)
        ));
        assert!(matches!(
            storage
                .update_session_state("s", "Running")
                .expect_err("update state must fail"),
            StorageError::Query(_)
        ));
    }

    #[test]
    fn event_queries_propagate_query_errors() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .conn
            .execute_batch("DROP TABLE event")
            .expect("drop event table");
        assert!(matches!(
            storage
                .append_event(&sample_event("s", "n", "text"))
                .expect_err("append must fail"),
            StorageError::Query(_)
        ));
        assert!(matches!(
            storage
                .events_after("s", 0)
                .expect_err("list events must fail"),
            StorageError::Query(_)
        ));
    }

    #[test]
    fn append_event_propagates_cursor_update_error() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .create_session(&sample_session("s", "n", 1))
            .expect("create session");
        storage
            .conn
            .execute_batch("DROP TABLE session")
            .expect("drop session after insert path is allowed");
        assert!(matches!(
            storage
                .append_event(&sample_event("s", "n", "text"))
                .expect_err("cursor update must fail"),
            StorageError::Query(_)
        ));
    }

    fn sample_join_token(id: &str, hash: &str, created_at: i64) -> JoinToken {
        JoinToken {
            token_id: id.to_owned(),
            token_hash: hash.to_owned(),
            created_at,
            used_at: None,
        }
    }

    #[test]
    fn join_token_insert_list_delete_and_consume_states() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        assert!(storage.list_join_tokens().expect("list empty").is_empty());

        // Insert out of created_at order; list must be ascending by created_at.
        storage
            .insert_join_token(&sample_join_token("id-b", "hash-b", 200))
            .expect("insert b");
        storage
            .insert_join_token(&sample_join_token("id-a", "hash-a", 100))
            .expect("insert a");
        let tokens = storage.list_join_tokens().expect("list tokens");
        assert_eq!(
            tokens,
            vec![
                sample_join_token("id-a", "hash-a", 100),
                sample_join_token("id-b", "hash-b", 200),
            ]
        );

        // Consume the same token twice, then ask for one that never existed.
        assert_eq!(
            storage
                .consume_join_token("hash-a", 500)
                .expect("consume token a"),
            ConsumeOutcome::Consumed
        );
        assert_eq!(
            storage
                .consume_join_token("hash-a", 600)
                .expect("consume token a again"),
            ConsumeOutcome::AlreadyUsed
        );
        assert_eq!(
            storage
                .consume_join_token("hash-missing", 700)
                .expect("consume missing token"),
            ConsumeOutcome::NotFound
        );

        let tokens = storage.list_join_tokens().expect("list after consume");
        assert_eq!(tokens[0].used_at, Some(500));
        assert_eq!(tokens[1].used_at, None);

        assert!(!storage
            .delete_join_token("id-missing")
            .expect("delete missing token"));
        assert!(storage
            .delete_join_token("id-a")
            .expect("delete consumed token"));
        let tokens = storage.list_join_tokens().expect("list after delete");
        assert_eq!(tokens, vec![sample_join_token("id-b", "hash-b", 200)]);
        // Deleting a consumed token now makes the hash genuinely unknown.
        assert_eq!(
            storage
                .consume_join_token("hash-a", 800)
                .expect("consume deleted token"),
            ConsumeOutcome::NotFound
        );
    }

    #[test]
    fn join_token_methods_propagate_query_errors() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .conn
            .execute_batch("DROP TABLE join_token")
            .expect("drop join_token table");
        assert!(matches!(
            storage
                .insert_join_token(&sample_join_token("id", "hash", 1))
                .expect_err("insert must fail"),
            StorageError::Query(_)
        ));
        assert!(matches!(
            storage.list_join_tokens().expect_err("list must fail"),
            StorageError::Query(_)
        ));
        assert!(matches!(
            storage
                .delete_join_token("id")
                .expect_err("delete must fail"),
            StorageError::Query(_)
        ));
        assert!(matches!(
            storage
                .consume_join_token("hash", 2)
                .expect_err("consume must fail"),
            StorageError::Query(_)
        ));
    }

    #[test]
    fn classify_join_token_existence_maps_all_three_results() {
        assert!(matches!(
            classify_join_token_existence(Ok(true)),
            Ok(ConsumeOutcome::AlreadyUsed)
        ));
        assert!(matches!(
            classify_join_token_existence(Ok(false)),
            Ok(ConsumeOutcome::NotFound)
        ));
        let error = rusqlite::Error::ExecuteReturnedResults;
        assert!(matches!(
            classify_join_token_existence(Err(error)),
            Err(StorageError::Query(_))
        ));
    }

    #[test]
    fn join_token_consume_propagates_update_query_error() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .insert_join_token(&sample_join_token("id", "hash", 1))
            .expect("insert join token");
        storage
            .consume_join_token("hash", 10)
            .expect("consume join token first");
        storage
            .conn
            .execute_batch("DROP TABLE join_token")
            .expect("drop join_token table");
        assert!(matches!(
            storage
                .consume_join_token("hash", 20)
                .expect_err("conditional update must fail"),
            StorageError::Query(_)
        ));
    }

    // ---- Stage 1 tests: project / binding / task / execution ----------------

    fn sample_project(id: &str) -> Project {
        Project {
            project_id: id.to_string(),
            name: "Foundry".to_string(),
            has_code: true,
            status: "active".to_string(),
            created_at: 10,
            archived_at: None,
        }
    }

    fn sample_binding(id: &str, project_id: &str, node_id: &str) -> Binding {
        Binding {
            binding_id: id.to_string(),
            project_id: project_id.to_string(),
            node_id: node_id.to_string(),
            cwd: "/srv/work".to_string(),
            created_at: 11,
        }
    }

    fn sample_task_session(id: &str, project_id: &str) -> Session {
        Session {
            session_id: id.to_string(),
            node_id: "node-1".to_string(),
            agent_id: "dsh".to_string(),
            origin: "fd_created".to_string(),
            title: Some("Implement stage1".to_string()),
            cwd: "/workspace".to_string(),
            state: Some(TASK_STATE_PENDING.to_string()),
            created_at: 12,
            last_seq: 0,
            project_id: Some(project_id.to_string()),
            prompt: Some("Read the milestone".to_string()),
            done_when_criteria: Some("tests pass".to_string()),
            done_when_description: Some("All gates green".to_string()),
            needs_human_acceptance: true,
            failure_reason: None,
            allowed_node_ids_json: Some("[]".to_string()),
            allowed_agent_ids_json: Some("[]".to_string()),
            profile_id: None,
            current_execution_id: None,
            updated_at: Some(12),
        }
    }

    fn sample_execution(id: &str, task_id: &str, project_id: &str, node_id: &str) -> Execution {
        Execution {
            execution_id: id.to_string(),
            task_id: task_id.to_string(),
            project_id: project_id.to_string(),
            node_id: node_id.to_string(),
            agent_id: "claude".to_string(),
            state: "queued".to_string(),
            reason: None,
            output_json: None,
            created_at: 13,
            started_at: None,
            finished_at: None,
        }
    }

    fn assert_invalid(result: Result<impl std::fmt::Debug, StorageError>, needle: &str) {
        let error = result.expect_err("expected StorageError::Invalid");
        let reason = invalid_reason(&error).unwrap_or("NO-REASON");
        assert!(
            reason.contains(needle),
            "error {error:?} does not contain {needle:?}"
        );
    }

    #[test]
    fn stage1_error_display_covers_all_variants() {
        let open = StorageError::Open(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(1),
            Some("denied".to_string()),
        ));
        assert!(open.to_string().contains("failed to open storage"));
        let query = StorageError::Query(rusqlite::Error::ExecuteReturnedResults);
        assert!(query.to_string().contains("storage query failed"));
        let business = invalid("readable reason");
        assert!(invalid_reason(&StorageError::Query(
            rusqlite::Error::ExecuteReturnedResults
        ))
        .is_none());
        assert!(business.to_string().contains("readable reason"));
        // Keep the Error impl reachable for trait-object use.
        let as_error: &dyn std::error::Error = &business;
        assert!(as_error.to_string().contains("readable reason"));
    }

    #[test]
    fn stage1_project_crud_and_invalid_values() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let project = sample_project("p1");
        storage.insert_project(&project).expect("insert project");
        assert_eq!(
            storage.get_project("p1").expect("get"),
            Some(project.clone())
        );
        assert_eq!(
            storage.list_projects().expect("list"),
            vec![project.clone()]
        );

        let code_free = Project {
            project_id: "code-free".to_string(),
            has_code: false,
            ..project.clone()
        };
        storage
            .insert_project(&code_free)
            .expect("insert code-free project");
        assert_eq!(
            storage.get_project("code-free").expect("get code-free"),
            Some(code_free)
        );

        let mut bad_status = project.clone();
        bad_status.project_id = "bad-status".to_string();
        bad_status.status = "paused".to_string();
        assert_invalid(
            storage.insert_project(&bad_status),
            "invalid project status",
        );

        let mut missing_archive_time = project.clone();
        missing_archive_time.project_id = "bad-archive".to_string();
        missing_archive_time.status = "archived".to_string();
        assert_invalid(
            storage.insert_project(&missing_archive_time),
            "requires archived_at",
        );

        let mut archived = project.clone();
        archived.project_id = "p-archived".to_string();
        archived.status = "archived".to_string();
        archived.archived_at = Some(20);
        storage
            .insert_project(&archived)
            .expect("insert archived project");

        assert!(storage.archive_project("p1", 30).expect("archive"));
        assert!(!storage.archive_project("p1", 31).expect("archive again"));
        let read_back = storage
            .get_project("p1")
            .expect("get archived")
            .expect("row exists");
        assert_eq!(read_back.status, "archived");
        assert_eq!(read_back.archived_at, Some(30));
        assert_eq!(storage.list_projects().expect("list").len(), 3);

        assert_invalid(storage.archive_project("missing", 30), "does not exist");

        assert!(storage.restore_project("p1", 40).expect("restore"));
        assert!(!storage.restore_project("p1", 41).expect("restore again"));
        let restored = storage
            .get_project("p1")
            .expect("get restored")
            .expect("row exists");
        assert_eq!(restored.status, "active");
        assert_eq!(restored.archived_at, None);
        assert_eq!(restored.name, project.name);
        assert_eq!(restored.created_at, project.created_at);
        assert_invalid(storage.restore_project("missing", 40), "does not exist");
    }

    #[test]
    fn stage1_project_query_errors_propagate() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .insert_project(&sample_project("p1"))
            .expect("insert");
        storage
            .conn
            .execute_batch("DROP TABLE project")
            .expect("drop project");
        assert!(matches!(
            storage.get_project("p1"),
            Err(StorageError::Query(_))
        ));
        assert!(matches!(
            storage.list_projects(),
            Err(StorageError::Query(_))
        ));
        assert!(matches!(
            storage.archive_project("p1", 30),
            Err(StorageError::Query(_))
        ));
        assert!(matches!(
            storage.restore_project("p1", 40),
            Err(StorageError::Query(_))
        ));
        assert!(matches!(
            storage.insert_project(&sample_project("p2")),
            Err(StorageError::Query(_))
        ));
        // Exercise every fallible statement in one combined path so llvm-cov
        // records the `?` continuation lines after the table drop.
        let _ = storage.conn.execute("DROP TABLE IF EXISTS project", []);
    }

    #[test]
    fn stage1_binding_crud_and_ownership() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .insert_project(&sample_project("p1"))
            .expect("insert project");
        let binding = sample_binding("b1", "p1", "node-1");
        storage.insert_binding(&binding).expect("insert binding");
        assert_eq!(
            storage.get_binding("p1", "node-1").expect("get"),
            Some(binding.clone())
        );
        assert!(storage.get_binding("p1", "node-2").expect("get").is_none());
        assert_eq!(
            storage.list_bindings("p1").expect("list"),
            vec![binding.clone()]
        );

        let orphan = sample_binding("b2", "missing", "node-2");
        assert_invalid(storage.insert_binding(&orphan), "does not exist");
        assert!(storage.delete_binding("b1").expect("delete"));
        assert!(!storage.delete_binding("b1").expect("delete again"));
        assert!(storage.get_binding("p1", "node-1").expect("get").is_none());
    }

    #[test]
    fn stage1_binding_query_errors_propagate() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .insert_project(&sample_project("p1"))
            .expect("insert project");
        storage
            .conn
            .execute_batch("DROP TABLE binding")
            .expect("drop binding");
        assert!(matches!(
            storage.get_binding("p1", "n"),
            Err(StorageError::Query(_))
        ));
        assert!(matches!(
            storage.list_bindings("p1"),
            Err(StorageError::Query(_))
        ));
        assert!(matches!(
            storage.delete_binding("b1"),
            Err(StorageError::Query(_))
        ));
        assert!(matches!(
            storage.insert_binding(&sample_binding("b", "p1", "n")),
            Err(StorageError::Query(_))
        ));
    }

    #[test]
    fn stage1_execution_crud_and_ownership() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .insert_project(&sample_project("p1"))
            .expect("insert project");
        storage
            .insert_project(&sample_project("p2"))
            .expect("insert project 2");
        storage
            .insert_binding(&sample_binding("b1", "p1", "node-1"))
            .expect("insert binding");
        storage
            .create_session(&sample_task_session("t1", "p1"))
            .expect("insert task session");
        let execution = sample_execution("e1", "t1", "p1", "node-1");
        storage
            .insert_execution(&execution)
            .expect("insert execution");
        assert_eq!(
            storage.get_execution("t1", "e1").expect("get"),
            Some(execution.clone())
        );
        assert!(storage.get_execution("other", "e1").expect("get").is_none());
        assert_eq!(
            storage.list_executions("t1").expect("list"),
            vec![execution]
        );

        let mut mismatch = sample_execution("e2", "t1", "p2", "node-1");
        assert_invalid(
            storage.insert_execution(&mismatch),
            "belongs to project p1, not p2",
        );
        mismatch = sample_execution("e2", "t1", "p1", "node-2");
        assert_invalid(storage.insert_execution(&mismatch), "has no binding");
        mismatch = sample_execution("e2", "t1", "p1", "node-1");
        mismatch.state = "bogus".to_string();
        assert_invalid(
            storage.insert_execution(&mismatch),
            "invalid execution state",
        );
        mismatch = sample_execution("e2", "t1", "p1", "node-1");
        mismatch.state = "failed".to_string();
        assert_invalid(storage.insert_execution(&mismatch), "requires a reason");
        mismatch.reason = Some("crash".to_string());
        storage
            .insert_execution(&mismatch)
            .expect("failed execution with reason");

        let task = storage
            .get_session("t1")
            .expect("get task session")
            .expect("row");
        assert_eq!(task.state.as_deref(), Some(TASK_STATE_PENDING));
        assert!(storage.get_session("missing-task").expect("get").is_none());
    }

    #[test]
    fn stage1_execution_state_updates_and_delete() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .insert_project(&sample_project("p1"))
            .expect("insert project");
        storage
            .insert_binding(&sample_binding("b1", "p1", "node-1"))
            .expect("insert binding");
        storage
            .create_session(&sample_task_session("t1", "p1"))
            .expect("insert task session");
        storage
            .insert_execution(&sample_execution("e1", "t1", "p1", "node-1"))
            .expect("insert execution");
        storage
            .update_execution_state(
                "e1",
                "failed",
                Some("timeout".to_string()),
                Some("{}".to_string()),
                Some(999),
            )
            .expect("update execution");
        let updated = storage
            .get_execution("t1", "e1")
            .expect("get")
            .expect("row");
        assert_eq!(updated.state, "failed");
        assert_eq!(updated.reason.as_deref(), Some("timeout"));
        assert_eq!(updated.output_json.as_deref(), Some("{}"));
        assert_eq!(updated.finished_at, Some(999));

        assert_invalid(
            storage.update_execution_state("e1", "bogus", None, None, None),
            "invalid execution state",
        );
        assert_invalid(
            storage.update_execution_state("e1", "failed", None, None, None),
            "requires a reason",
        );
        // Updating a non-existent execution reports no change, not false success.
        assert!(!storage
            .update_execution_state("missing", "done", None, None, None)
            .expect("no-op update"));

        assert!(storage.delete_execution("e1").expect("delete"));
        assert!(!storage.delete_execution("e1").expect("delete again"));
        assert!(storage.get_execution("t1", "e1").expect("get").is_none());
    }

    #[test]
    fn stage1_execution_query_errors_propagate() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .insert_project(&sample_project("p1"))
            .expect("insert project");
        storage
            .insert_binding(&sample_binding("b1", "p1", "node-1"))
            .expect("insert binding");
        storage
            .create_session(&sample_task_session("t1", "p1"))
            .expect("insert task session");
        storage
            .insert_execution(&sample_execution("e1", "t1", "p1", "node-1"))
            .expect("insert execution");
        storage
            .conn
            .execute_batch("DROP TABLE execution")
            .expect("drop execution");
        assert!(matches!(
            storage.get_execution("t1", "e1"),
            Err(StorageError::Query(_))
        ));
        assert!(matches!(
            storage.list_executions("t1"),
            Err(StorageError::Query(_))
        ));
        assert!(matches!(
            storage.update_execution_state("e1", "done", None, None, None),
            Err(StorageError::Query(_))
        ));
        assert!(matches!(
            storage.delete_execution("e1"),
            Err(StorageError::Query(_))
        ));
        assert!(matches!(
            storage.insert_execution(&sample_execution("e2", "t1", "p1", "node-1")),
            Err(StorageError::Query(_))
        ));
    }

    // ---- v0.10 schema migration -------------------------------------------

    fn legacy_schema_sql() -> &'static str {
        "CREATE TABLE task (
            task_id TEXT PRIMARY KEY,
            project_id TEXT NOT NULL,
            title TEXT NOT NULL,
            prompt TEXT NOT NULL,
            done_when_criteria TEXT,
            done_when_description TEXT NOT NULL,
            allowed_node_ids_json TEXT NOT NULL,
            allowed_agent_ids_json TEXT NOT NULL,
            needs_human_acceptance INTEGER NOT NULL,
            state TEXT NOT NULL,
            failure_reason TEXT,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
         );
         CREATE TABLE execution (
            execution_id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            project_id TEXT NOT NULL,
            node_id TEXT NOT NULL,
            agent_id TEXT NOT NULL,
            state TEXT NOT NULL,
            reason TEXT,
            output_json TEXT,
            created_at INTEGER NOT NULL,
            started_at INTEGER,
            finished_at INTEGER
         );
         CREATE TABLE project (
            project_id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            shape TEXT NOT NULL,
            status TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            archived_at INTEGER
         );"
    }

    fn user_version(conn: &rusqlite::Connection) -> i32 {
        conn.query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("read user_version")
    }

    #[test]
    fn fresh_database_is_current_version_without_task_migration() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open fresh db");
        assert_eq!(user_version(&storage.conn), SCHEMA_VERSION);
        assert!(!table_columns(&storage.conn, "project")
            .expect("project columns")
            .iter()
            .any(|column| column == "shape"));
        let version: i64 = storage
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("read user_version");
        assert_eq!(version, SCHEMA_VERSION as i64);
        assert!(!table_exists(&storage.conn, "task").expect("task table check"));
        let columns = table_columns(&storage.conn, "session").expect("session columns");
        for column in [
            "project_id",
            "prompt",
            "done_when_criteria",
            "done_when_description",
            "needs_human_acceptance",
            "failure_reason",
            "allowed_node_ids_json",
            "allowed_agent_ids_json",
            "current_execution_id",
            "updated_at",
        ] {
            assert!(columns.iter().any(|c| c == column), "missing {column}");
        }
        let events: Vec<(String, String)> = storage
            .conn
            .prepare("SELECT session_id, kind FROM event ORDER BY event_seq")
            .expect("prepare events")
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("query events")
            .collect::<Result<_, _>>()
            .expect("collect events");
        assert_eq!(
            events,
            Vec::<(String, String)>::new(),
            "fresh database must not consume the global event sequence"
        );
    }

    #[test]
    fn migration_drops_shape_column_and_maps_task_rows() {
        let db = storage_temp_db();
        {
            let conn = rusqlite::Connection::open(db.path()).expect("open legacy db");
            conn.execute_batch(legacy_schema_sql())
                .expect("create legacy schema");
            conn.execute_batch(
                "INSERT INTO project (project_id, name, shape, status, created_at, archived_at)
                    VALUES ('p1','one','center','active',1,NULL),
                           ('p2','two','mirror','active',2,NULL),
                           ('p3','three','isolated','active',3,NULL);
                 INSERT INTO task (task_id, project_id, title, prompt, done_when_criteria,
                                   done_when_description, allowed_node_ids_json,
                                   allowed_agent_ids_json, needs_human_acceptance, state,
                                   failure_reason, created_at, updated_at)
                    VALUES ('t1','p1','title','prompt','{\"all\":[]}','desc','[\"n1\"]','[\"a1\"]',1,'todo',NULL,10,11);
                 INSERT INTO execution (execution_id, task_id, project_id, node_id, agent_id,
                                        state, reason, output_json, created_at)
                    VALUES ('e1','t1','p1','n1','a1','running',NULL,NULL,12);",
            )
            .expect("insert legacy rows");
        }
        let storage = Storage::open(&db.path()).expect("migrate legacy db");
        assert_eq!(user_version(&storage.conn), SCHEMA_VERSION);
        assert!(!table_columns(&storage.conn, "project")
            .expect("project columns")
            .iter()
            .any(|column| column == "shape"));
        let migrated = storage.get_session("t1").expect("get migrated session");
        assert_eq!(
            migrated,
            Some(Session {
                session_id: "t1".to_owned(),
                node_id: String::new(),
                agent_id: String::new(),
                origin: "task".to_owned(),
                title: Some("title".to_owned()),
                cwd: String::new(),
                state: Some(protocol::vocabulary::TASK_STATE_PENDING.to_owned()),
                created_at: 10,
                last_seq: 0,
                project_id: Some("p1".to_owned()),
                prompt: Some("prompt".to_owned()),
                done_when_criteria: Some("{\"all\":[]}".to_owned()),
                done_when_description: Some("desc".to_owned()),
                needs_human_acceptance: true,
                failure_reason: None,
                allowed_node_ids_json: Some("[\"n1\"]".to_owned()),
                allowed_agent_ids_json: Some("[\"a1\"]".to_owned()),
                profile_id: None,
                current_execution_id: None,
                updated_at: Some(11),
            })
        );
        let execution: String = storage
            .conn
            .query_row(
                "SELECT task_id FROM execution WHERE execution_id = 'e1'",
                [],
                |row| row.get(0),
            )
            .expect("read migrated execution");
        assert_eq!(execution, "t1");
        let has_code: Vec<(String, i64)> = storage
            .conn
            .prepare("SELECT project_id, has_code FROM project ORDER BY project_id")
            .expect("prepare projects")
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("query projects")
            .collect::<Result<_, _>>()
            .expect("collect projects");
        assert_eq!(
            has_code,
            vec![
                ("p1".to_owned(), 1),
                ("p2".to_owned(), 0),
                ("p3".to_owned(), 0),
            ]
        );
        assert!(
            !table_exists(&storage.conn, "task").expect("check task table"),
            "legacy task table must be dropped after its rows are migrated"
        );
        let audit: Vec<(String, String)> = storage
            .conn
            .prepare("SELECT session_id, kind FROM event ORDER BY event_seq")
            .expect("prepare events")
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("query events")
            .collect::<Result<_, _>>()
            .expect("collect events");
        assert_eq!(
            audit,
            vec![(
                "hub-schema-migration".to_owned(),
                SCHEMA_MIGRATED_KIND.to_owned()
            )]
        );
        drop(storage);
        let reopened = Storage::open(&db.path()).expect("reopen migrated db");
        assert_eq!(user_version(&reopened.conn), SCHEMA_VERSION);
        assert!(reopened.get_session("t1").expect("get session").is_some());
    }

    #[test]
    fn migration_avoids_session_id_collision() {
        let db = storage_temp_db();
        {
            let conn = rusqlite::Connection::open(db.path()).expect("open legacy db");
            conn.execute_batch(legacy_schema_sql())
                .expect("create legacy schema");
            conn.execute_batch(
                "CREATE TABLE session (
                    session_id TEXT PRIMARY KEY,
                    node_id TEXT NOT NULL,
                    agent_id TEXT NOT NULL,
                    origin TEXT NOT NULL,
                    title TEXT,
                    cwd TEXT NOT NULL,
                    state TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    last_seq INTEGER NOT NULL
                 );
                 INSERT INTO session (session_id, node_id, agent_id, origin, cwd, state, created_at, last_seq)
                    VALUES ('t1','n','a','fd_created','/','Idle',1,0);
                 INSERT INTO task (task_id, project_id, title, prompt, done_when_description,
                                   allowed_node_ids_json, allowed_agent_ids_json,
                                   needs_human_acceptance, state, created_at, updated_at)
                    VALUES ('t1','p1','title','prompt','desc','[]','[]',0,'todo',2,3);
                 INSERT INTO execution (execution_id, task_id, project_id, node_id, agent_id,
                                        state, created_at)
                    VALUES ('e1','t1','p1','n','a','running',4);",
            )
            .expect("insert colliding rows");
        }
        let storage = Storage::open(&db.path()).expect("migrate collision db");
        assert_eq!(user_version(&storage.conn), SCHEMA_VERSION);
        assert!(storage
            .get_session("t1")
            .expect("original session")
            .is_some());
        assert_eq!(
            storage
                .get_session("task-t1")
                .expect("prefixed task session")
                .expect("collision session exists")
                .origin,
            "task"
        );
        let execution: String = storage
            .conn
            .query_row(
                "SELECT task_id FROM execution WHERE execution_id = 'e1'",
                [],
                |row| row.get(0),
            )
            .expect("read execution");
        assert_eq!(execution, "task-t1");
    }

    #[test]
    fn migration_adds_credential_id_to_existing_resource_tables() {
        let db = storage_temp_db();
        {
            let conn = rusqlite::Connection::open(db.path()).expect("open legacy db");
            conn.execute_batch(
                "CREATE TABLE resource_skill (
                    skill_id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    description TEXT NOT NULL,
                    files_json TEXT NOT NULL,
                    builtin INTEGER NOT NULL
                 );
                 CREATE TABLE resource_config (
                    config_id TEXT PRIMARY KEY,
                    agent_kind TEXT NOT NULL,
                    format TEXT NOT NULL,
                    body TEXT NOT NULL
                 );",
            )
            .expect("create legacy resource tables");
            conn.pragma_update(None, "user_version", 3)
                .expect("set current session schema version");
        }
        let storage = Storage::open(&db.path()).expect("migrate resource tables");
        assert_eq!(user_version(&storage.conn), SCHEMA_VERSION);
        for table in ["resource_skill", "resource_config"] {
            let columns = table_columns(&storage.conn, table).expect("table columns");
            assert!(
                columns.iter().any(|column| column == "credential_id"),
                "missing credential_id on {table}"
            );
        }
        let skill = sample_skill();
        storage.insert_skill(&skill).expect("insert migrated skill");
        assert_eq!(
            storage.list_skills().expect("list migrated skills"),
            vec![skill]
        );
        let config = sample_config();
        storage
            .insert_config(&config)
            .expect("insert migrated config");
        assert_eq!(
            storage.list_configs().expect("list migrated configs"),
            vec![config]
        );
        drop(storage);
        let reopened = Storage::open(&db.path()).expect("reopen migrated db");
        assert_eq!(user_version(&reopened.conn), SCHEMA_VERSION);
        assert_eq!(reopened.list_skills().expect("reopen skills").len(), 1);
        assert_eq!(reopened.list_configs().expect("reopen configs").len(), 1);
    }

    #[test]
    fn project_has_code_defaults_to_zero_for_direct_insert() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .conn
            .execute(
                "INSERT INTO project (project_id, name, status, created_at)
                 VALUES ('p','x','active',1)",
                [],
            )
            .expect("insert project without explicit has_code");
        let has_code: i64 = storage
            .conn
            .query_row(
                "SELECT has_code FROM project WHERE project_id = 'p'",
                [],
                |row| row.get(0),
            )
            .expect("read has_code");
        assert_eq!(has_code, 0);
    }

    /// v4→v5: every code project that predated `project_repo` gets exactly
    /// one row, keyed by its own project id, and non-code projects get none.
    #[test]
    fn v4_database_backfills_one_project_repo_row_per_code_project() {
        let db = storage_temp_db();
        {
            let storage = Storage::open(&db.path()).expect("open storage");
            storage
                .insert_project(&sample_project("code-proj"))
                .expect("insert code project");
            let mut plain = sample_project("plain-proj");
            plain.has_code = false;
            storage
                .insert_project(&plain)
                .expect("insert plain project");
            storage
                .conn
                .execute_batch("DROP TABLE project_repo; PRAGMA user_version = 4;")
                .expect("reshape database as v4");
        }
        let storage = Storage::open(&db.path()).expect("reopen storage");
        let rows: Vec<(String, String)> = storage
            .conn
            .prepare("SELECT repo_id, project_id FROM project_repo ORDER BY project_id")
            .expect("prepare")
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("query")
            .collect::<Result<Vec<_>, _>>()
            .expect("collect");
        assert_eq!(
            rows,
            vec![("code-proj".to_string(), "code-proj".to_string())],
            "only the code project is backfilled, keyed by its own id"
        );
        assert_eq!(user_version(&storage.conn), SCHEMA_VERSION);
    }

    /// A project without code never gets a repository record: `has_code`
    /// decides whether the transaction writes one.
    #[test]
    fn plain_project_gets_no_project_repo_row() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let mut plain = sample_project("plain-only");
        plain.has_code = false;
        storage
            .insert_project(&plain)
            .expect("insert plain project");
        let count: i64 = storage
            .conn
            .query_row("SELECT COUNT(*) FROM project_repo", [], |row| row.get(0))
            .expect("count repo rows");
        assert_eq!(count, 0, "plain project must not create a repo row");
    }

    /// `project_repo.project_id` is UNIQUE: a second row for the same
    /// project is refused by the schema, not silently duplicated.
    #[test]
    fn second_project_repo_row_for_one_project_is_rejected() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .insert_project(&sample_project("dup-proj"))
            .expect("insert code project");
        let extra = ProjectRepo {
            repo_id: "fd-repo-other".to_string(),
            project_id: "dup-proj".to_string(),
            storage_path: String::new(),
            default_branch: "main".to_string(),
            created_at: 1,
        };
        let error = storage
            .insert_project_repo(&extra)
            .expect_err("second repo row must be rejected");
        assert!(
            error.to_string().contains("UNIQUE"),
            "unexpected error: {error}"
        );
    }

    fn sample_outbox(id: &str, state: &str, next_attempt_at: Option<i64>) -> GitOutbox {
        GitOutbox {
            outbox_id: id.to_string(),
            kind: "push_branch".to_string(),
            project_id: "claim-proj".to_string(),
            session_id: None,
            execution_id: None,
            payload_json: "{}".to_string(),
            idempotency_key: format!("key-{id}"),
            state: state.to_string(),
            attempts: 0,
            last_error: None,
            next_attempt_at,
        }
    }

    /// The worker's single due-gate: a pending row is due at once, a failed
    /// row once its retry delay passed, and a running row once its lease
    /// expired — the last case is what recovers a row abandoned by a crashed
    /// worker instead of blocking the project forever.
    #[test]
    fn claim_takes_pending_failed_and_expired_running_rows() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let now = 1_000_000;
        for entry in [
            sample_outbox("pending", "pending", None),
            sample_outbox("failed-due", "failed", Some(now - 1)),
            sample_outbox("failed-waiting", "failed", Some(now + 10_000)),
            sample_outbox("running-expired", "running", Some(now - 1)),
            sample_outbox("running-live", "running", Some(now + 10_000)),
            sample_outbox("done", "done", None),
        ] {
            storage.insert_git_outbox(&entry).expect("insert outbox");
        }

        let claimed = storage
            .claim_pending_git_outbox("claim-proj", now, 16)
            .expect("claim due rows");
        let ids: Vec<&str> = claimed
            .iter()
            .map(|entry| entry.outbox_id.as_str())
            .collect();
        assert_eq!(ids, ["failed-due", "pending", "running-expired"]);
        let lease = now + Storage::GIT_OUTBOX_LEASE_MS;
        for entry in &claimed {
            assert_eq!(entry.state, "running", "claimed rows run");
            assert_eq!(
                entry.next_attempt_at,
                Some(lease),
                "the claim stamps a fresh lease"
            );
        }

        let again = storage
            .claim_pending_git_outbox("claim-proj", now, 16)
            .expect("second claim");
        assert!(
            again.is_empty(),
            "a live lease must not be claimed twice: {again:?}"
        );

        let after_lease = storage
            .claim_pending_git_outbox("claim-proj", lease, 16)
            .expect("claim after lease");
        assert_eq!(
            after_lease.len(),
            5,
            "once the lease and the retry delays have all elapsed every non-done row \
             is due again; only `done` stays out"
        );
    }

    /// The Rust vocabulary and the SQL `CHECK` constraints must agree: a
    /// value added to one without the other would pass validation and then
    /// be rejected at write time.
    #[test]
    fn declared_vocabulary_matches_the_schema_checks() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .insert_project(&sample_project("vocab-proj"))
            .expect("insert code project");
        for (index, policy) in REMOTE_POLICIES.iter().enumerate() {
            storage
                .conn
                .execute(
                    "INSERT INTO repo_remote (remote_id, repo_id, name, url, policy, \
                     is_push_default, is_pull_default, created_at, updated_at) \
                     VALUES (?1, 'vocab-proj', ?2, 'https://example.invalid/r.git', ?3, 0, 0, 1, 1)",
                    rusqlite::params![format!("remote-{index}"), format!("r{index}"), policy],
                )
                .unwrap_or_else(|error| {
                    panic!("schema CHECK rejects declared policy {policy}: {error}")
                });
        }
        for (index, kind) in CREDENTIAL_KINDS.iter().enumerate() {
            storage
                .conn
                .execute(
                    "INSERT INTO repo_credential (credential_id, repo_id, kind, secret_ref, \
                     fingerprint, created_at) VALUES (?1, 'vocab-proj', ?2, 'ref', 'fp', 1)",
                    rusqlite::params![format!("cred-{index}"), kind],
                )
                .unwrap_or_else(|error| {
                    panic!("schema CHECK rejects declared kind {kind}: {error}")
                });
        }
    }

    #[test]
    fn invalid_table_name_is_rejected_before_pragma() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        assert_invalid(
            table_columns(&storage.conn, "bad;DROP TABLE task").map(|_| ()),
            "invalid table name",
        );
    }

    // ---- Resource library and environment profile CRUD --------------------

    fn sample_credential(id: &str) -> Credential {
        Credential {
            credential_id: id.to_owned(),
            name: "api key".to_owned(),
            kind: "api_key".to_owned(),
            username: Some("alice".to_owned()),
            secret_ref: "secrets/api-key.json".to_owned(),
            fingerprint: "sha256:abc".to_owned(),
            created_at: 100,
        }
    }

    fn sample_provider() -> ResourceProvider {
        ResourceProvider {
            provider_id: "provider-1".to_owned(),
            name: "local".to_owned(),
            kind: "openai_compatible".to_owned(),
            base_url: "http://localhost:11434".to_owned(),
            credential_id: Some("cred-1".to_owned()),
            default_model: Some("qwen".to_owned()),
        }
    }

    fn sample_mcp() -> ResourceMcp {
        ResourceMcp {
            mcp_id: "mcp-1".to_owned(),
            name: "filesystem".to_owned(),
            transport: "stdio".to_owned(),
            command: Some("npx".to_owned()),
            args_json: Some("[\"-y\",\"server\"]".to_owned()),
            url: None,
            credential_id: None,
            env_json: Some("{\"KEY\":\"value\"}".to_owned()),
        }
    }

    fn sample_skill() -> ResourceSkill {
        ResourceSkill {
            skill_id: "skill-1".to_owned(),
            name: "review".to_owned(),
            description: "review code".to_owned(),
            files_json: "[\"SKILL.md\"]".to_owned(),
            builtin: true,
            credential_id: Some("cred-skill".to_owned()),
        }
    }

    fn sample_config() -> ResourceConfig {
        ResourceConfig {
            config_id: "config-1".to_owned(),
            agent_kind: "dsh".to_owned(),
            format: "toml".to_owned(),
            body: "[agent]\nmodel = \"dsh\"".to_owned(),
            credential_id: Some("cred-config".to_owned()),
        }
    }

    fn sample_profile() -> EnvProfile {
        EnvProfile {
            profile_id: "profile-1".to_owned(),
            project_id: "p1".to_owned(),
            name: "default".to_owned(),
            agent_id: "dsh".to_owned(),
            provider_id: Some("provider-1".to_owned()),
            config_id: Some("config-1".to_owned()),
            pre_actions_json: Some("[\"git status\"]".to_owned()),
            created_at: 10,
            updated_at: 20,
        }
    }

    #[test]
    fn resource_library_and_env_profile_crud() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let credential = sample_credential("cred-1");
        storage
            .insert_credential(&credential)
            .expect("insert credential");
        assert_eq!(
            storage.get_credential("cred-1").expect("get credential"),
            Some(credential.clone())
        );
        assert_eq!(
            vec![storage
                .get_credential("cred-1")
                .expect("get cred")
                .expect("cred exists")],
            vec![credential]
        );
        let provider = sample_provider();
        storage.insert_provider(&provider).expect("insert provider");
        assert_eq!(
            storage.list_providers().expect("list providers"),
            vec![provider]
        );
        let mcp = sample_mcp();
        storage.insert_mcp(&mcp).expect("insert mcp");
        assert_eq!(storage.list_mcps().expect("list mcps"), vec![mcp]);
        let skill = sample_skill();
        storage.insert_skill(&skill).expect("insert skill");
        assert_eq!(storage.list_skills().expect("list skills"), vec![skill]);
        let config = sample_config();
        storage.insert_config(&config).expect("insert config");
        assert_eq!(storage.list_configs().expect("list configs"), vec![config]);
        let profile = sample_profile();
        storage
            .insert_env_profile(&profile)
            .expect("insert env profile");
        assert_eq!(
            storage
                .get_env_profile("profile-1")
                .expect("get env profile"),
            Some(profile.clone())
        );
        assert_eq!(
            storage.list_env_profiles("p1").expect("list env profiles"),
            vec![profile.clone()]
        );
        assert!(storage
            .list_env_profiles("other")
            .expect("list empty profiles")
            .is_empty());
        let mut updated = profile.clone();
        updated.name = "updated".to_owned();
        updated.updated_at = 30;
        assert!(storage
            .update_env_profile(&updated)
            .expect("update profile"));
        assert_eq!(
            storage
                .get_env_profile("profile-1")
                .expect("get updated profile")
                .expect("profile exists")
                .name,
            "updated"
        );
        let mcp_link = EnvProfileMcp {
            profile_id: "profile-1".to_owned(),
            mcp_id: "mcp-1".to_owned(),
        };
        let skill_link = EnvProfileSkill {
            profile_id: "profile-1".to_owned(),
            skill_id: "skill-1".to_owned(),
        };
        storage
            .insert_env_profile_mcp(&mcp_link)
            .expect("insert mcp link");
        storage
            .insert_env_profile_skill(&skill_link)
            .expect("insert skill link");
        assert_eq!(
            storage
                .list_env_profile_mcps("profile-1")
                .expect("list mcp links"),
            vec![mcp_link.clone()]
        );
        assert_eq!(
            storage
                .list_env_profile_skills("profile-1")
                .expect("list skill links"),
            vec![skill_link.clone()]
        );
        assert!(!storage
            .delete_credential("missing")
            .expect("delete missing credential"));
        assert!(!storage
            .delete_provider("missing")
            .expect("delete missing provider"));
        assert!(!storage.delete_mcp("missing").expect("delete missing mcp"));
        assert!(!storage
            .delete_skill("missing")
            .expect("delete missing skill"));
        assert!(!storage
            .delete_config("missing")
            .expect("delete missing config"));
        assert!(!storage
            .delete_env_profile("missing")
            .expect("delete missing profile"));
        assert!(!storage
            .delete_env_profile_mcp(&EnvProfileMcp {
                profile_id: "missing".to_owned(),
                mcp_id: "mcp-1".to_owned(),
            })
            .expect("delete missing mcp link"));
        assert!(!storage
            .delete_env_profile_skill(&EnvProfileSkill {
                profile_id: "missing".to_owned(),
                skill_id: "skill-1".to_owned(),
            })
            .expect("delete missing skill link"));
        assert!(storage
            .delete_env_profile_mcp(&mcp_link)
            .expect("delete mcp link"));
        assert!(storage
            .delete_env_profile_skill(&skill_link)
            .expect("delete skill link"));
        assert!(storage
            .delete_env_profile("profile-1")
            .expect("delete env profile"));
        assert!(storage
            .delete_credential("cred-1")
            .expect("delete credential"));
        assert!(storage
            .delete_provider("provider-1")
            .expect("delete provider"));
        assert!(storage.delete_mcp("mcp-1").expect("delete mcp"));
        assert!(storage.delete_skill("skill-1").expect("delete skill"));
        assert!(storage.delete_config("config-1").expect("delete config"));
        assert_eq!(
            storage.get_credential("cred-1").expect("get credential"),
            None
        );
        assert_eq!(
            storage.get_credential("cred-1").expect("get credential"),
            None
        );
        assert!(storage.list_providers().expect("list providers").is_empty());
        assert!(storage.list_mcps().expect("list mcps").is_empty());
        assert!(storage.list_skills().expect("list skills").is_empty());
        assert!(storage.list_configs().expect("list configs").is_empty());
    }

    #[test]
    fn credential_table_never_stores_plaintext_secret() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let mut credential = sample_credential("cred-secret");
        credential.secret_ref = "secrets/secret-cred.json".to_owned();
        credential.fingerprint = "sha256:deadbeef".to_owned();
        storage
            .insert_credential(&credential)
            .expect("insert credential");
        let rows: Vec<String> = storage
            .conn
            .prepare("SELECT * FROM credential")
            .expect("prepare credential dump")
            .query_map([], |row| {
                Ok((0..row.as_ref().column_count())
                    .map(|index| row.get::<_, rusqlite::types::Value>(index))
                    .collect::<Result<Vec<_>, _>>()?
                    .iter()
                    .map(|value| format!("{value:?}"))
                    .collect::<Vec<_>>()
                    .join("|"))
            })
            .expect("query credential dump")
            .collect::<Result<_, _>>()
            .expect("collect credential dump");
        let dump = rows.join("\n");
        // Exact shape: one row whose values are only id/name/kind/username/
        // secret_ref/fingerprint/timestamp. A plaintext column would add a
        // value and break this equality (the old contains() check could not).
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0],
            "Text(\"cred-secret\")|Text(\"api key\")|Text(\"api_key\")|Text(\"alice\")|Text(\"secrets/secret-cred.json\")|Text(\"sha256:deadbeef\")|Integer(100)",
            "credential row must contain exactly the seven stored columns"
        );
        // `dump` is the joined row asserted above; keep it referenced so a
        // future column addition breaks this equality instead of silently
        // passing (the old plaintext `contains` checks were vacuous: the
        // sample never wrote the secret string).
        assert_eq!(dump, rows[0]);
    }
}
