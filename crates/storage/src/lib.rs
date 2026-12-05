use std::fmt;
use std::path::Path;

use protocol::stage1::{
    ExecutionState, ProjectShape, ProjectStatus, TaskState, EXECUTION_STATE_FAILED,
    PROJECT_STATUS_ARCHIVED, TASK_STATE_FAILED,
};
use rusqlite::Row;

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
fn invalid(reason: impl Into<String>) -> StorageError {
    StorageError::Query(rusqlite::Error::InvalidParameterName(reason.into()))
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
    pub state: String,
    pub created_at: i64,
    /// Highest `event.event_seq` appended for this session. Redundant by
    /// design: it lets the API answer "where do I resume" without a MAX query.
    pub last_seq: i64,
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
    "session_id, node_id, agent_id, origin, title, cwd, state, created_at, last_seq";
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

/// A project is the primary axis of Foundry. `shape` is one of the protocol
/// project-shape constants; `status` is active until archived. Archiving never
/// deletes the row, so historical tasks and executions stay readable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub project_id: String,
    pub name: String,
    pub shape: String,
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

/// A unit of work inside a project. `state` is one of the six task-state
/// constants; `failure_reason` is mandatory when the state is `failed`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub task_id: String,
    pub project_id: String,
    pub title: String,
    pub prompt: String,
    pub done_when_criteria: Option<String>,
    pub done_when_description: String,
    /// JSON array of node ids; empty means unconstrained.
    pub allowed_node_ids_json: String,
    /// JSON array of agent ids; empty means unconstrained.
    pub allowed_agent_ids_json: String,
    pub needs_human_acceptance: bool,
    pub state: String,
    pub failure_reason: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// One attempt of a task on a device. `Task : Execution = 1:N`; keeping the
/// `project_id` on the execution makes the ownership check independent of a
/// JOIN and explicit in the API.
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

const PROJECT_COLUMNS: &str = "project_id, name, shape, status, created_at, archived_at";
const BINDING_COLUMNS: &str = "binding_id, project_id, node_id, cwd, created_at";
const TASK_COLUMNS: &str =
    "task_id, project_id, title, prompt, done_when_criteria, done_when_description, \
     allowed_node_ids_json, allowed_agent_ids_json, needs_human_acceptance, state, \
     failure_reason, created_at, updated_at";
const EXECUTION_COLUMNS: &str =
    "execution_id, task_id, project_id, node_id, agent_id, state, reason, output_json, \
     created_at, started_at, finished_at";

fn map_project(row: &Row<'_>) -> Result<Project, rusqlite::Error> {
    Ok(Project {
        project_id: row.get(0)?,
        name: row.get(1)?,
        shape: row.get(2)?,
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

fn map_task(row: &Row<'_>) -> Result<Task, rusqlite::Error> {
    Ok(Task {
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
}

impl Storage {
    /// Expose the underlying connection for in-process fault injection in
    /// cross-crate tests. Production code must not use this to bypass
    /// `Storage`'s typed query helpers.
    #[doc(hidden)]
    pub fn storage_conn(&self) -> &rusqlite::Connection {
        &self.conn
    }
}

impl Storage {
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        let conn = rusqlite::Connection::open(path).map_err(StorageError::Open)?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000;")?;
        let storage = Self { conn };
        storage.migrate()?;
        Ok(storage)
    }

    fn migrate(&self) -> Result<(), StorageError> {
        self.conn
            .execute_batch(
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
                state TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                last_seq INTEGER NOT NULL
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
             -- Stage 1: project / binding / task / execution. No foreign keys;
             -- ownership is checked explicitly by the storage methods.
             CREATE TABLE IF NOT EXISTS project (
                project_id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                shape TEXT NOT NULL,
                status TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                archived_at INTEGER
             );
             CREATE TABLE IF NOT EXISTS binding (
                binding_id TEXT PRIMARY KEY,
                project_id TEXT NOT NULL,
                node_id TEXT NOT NULL,
                cwd TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                UNIQUE(project_id, node_id)
             );
             CREATE TABLE IF NOT EXISTS task (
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
             );",
            )
            .map_err(StorageError::Query)?;

        // Databases created by v0.3.0 have a `device` table without
        // `display_name`. `CREATE TABLE IF NOT EXISTS` does not add the column
        // to those tables, so upgrade them in place. Inspecting `table_info`
        // makes this idempotent for both old and current schemas.
        let mut stmt = self
            .conn
            .prepare("PRAGMA table_info(device)")
            .map_err(StorageError::Query)?;
        let columns = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(StorageError::Query)?;
        let mut has_display_name = false;
        for column in columns {
            if column.map_err(StorageError::Query)? == "display_name" {
                has_display_name = true;
                break;
            }
        }
        drop(stmt);
        if !has_display_name {
            self.conn
                .execute(
                    "ALTER TABLE device ADD COLUMN display_name TEXT NOT NULL DEFAULT ''",
                    [],
                )
                .map_err(StorageError::Query)?;
        }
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
        self.conn.execute(
            "INSERT INTO session (session_id, node_id, agent_id, origin, title, cwd, state, created_at, last_seq)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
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
            ],
        )?;
        Ok(())
    }

    /// Remove a session row. Returns `false` when the id was already absent;
    /// the Hub uses this to roll back a session whose node command could not
    /// be queued.
    pub fn delete_session(&self, session_id: &str) -> Result<bool, StorageError> {
        let deleted = self.conn.execute(
            "DELETE FROM session WHERE session_id = ?1",
            rusqlite::params![session_id],
        )?;
        Ok(deleted > 0)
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

    /// Apply a state transition reported by a node. `false` means the session
    /// was unknown; the caller must not invent a session row from a report.
    pub fn update_session_state(
        &self,
        session_id: &str,
        state: &str,
    ) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "UPDATE session SET state = ?2 WHERE session_id = ?1",
            rusqlite::params![session_id, state],
        )?;
        Ok(changed > 0)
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
        self.conn.execute(
            "INSERT INTO join_token (token_id, token_hash, created_at, used_at)
             VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![
                token.token_id,
                token.token_hash,
                token.created_at,
                token.used_at,
            ],
        )?;
        Ok(())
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
        let changed = self.conn.execute(
            "DELETE FROM join_token WHERE token_id = ?1",
            rusqlite::params![token_id],
        )?;
        Ok(changed > 0)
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

    fn require_active_project(&self, project_id: &str) -> Result<(), StorageError> {
        let project = self.load_project(project_id)?;
        if project.status == PROJECT_STATUS_ARCHIVED {
            return Err(invalid(format!(
                "project {project_id} is archived; new tasks are not allowed"
            )));
        }
        if ProjectStatus::from_wire(&project.status).is_none() {
            return Err(invalid(format!(
                "project {project_id} has invalid status {}",
                project.status
            )));
        }
        Ok(())
    }

    /// Insert a project. Shape and status are validated against the protocol
    /// constants so no other layer can persist a typo.
    pub fn insert_project(&self, project: &Project) -> Result<(), StorageError> {
        if ProjectShape::from_wire(&project.shape).is_none() {
            return Err(invalid(format!("invalid project shape {}", project.shape)));
        }
        if ProjectStatus::from_wire(&project.status).is_none() {
            return Err(invalid(format!(
                "invalid project status {}",
                project.status
            )));
        }
        if project.status == PROJECT_STATUS_ARCHIVED && project.archived_at.is_none() {
            return Err(invalid("archived project requires archived_at".to_owned()));
        }
        let sql =
            format!("INSERT INTO project ({PROJECT_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6)");
        self.conn.execute(
            &sql,
            rusqlite::params![
                project.project_id,
                project.name,
                project.shape,
                project.status,
                project.created_at,
                project.archived_at,
            ],
        )?;
        Ok(())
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

    /// Insert a `(project, device)` binding. The project must exist.
    pub fn insert_binding(&self, binding: &Binding) -> Result<(), StorageError> {
        if !self.project_exists(&binding.project_id)? {
            return Err(invalid(format!(
                "project {} does not exist; cannot bind device {}",
                binding.project_id, binding.node_id
            )));
        }
        let sql = format!("INSERT INTO binding ({BINDING_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5)");
        self.conn.execute(
            &sql,
            rusqlite::params![
                binding.binding_id,
                binding.project_id,
                binding.node_id,
                binding.cwd,
                binding.created_at,
            ],
        )?;
        Ok(())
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
        let changed = self.conn.execute(
            "DELETE FROM binding WHERE binding_id = ?1",
            rusqlite::params![binding_id],
        )?;
        Ok(changed > 0)
    }

    /// Create a task in an active project. A `failed` task must carry a reason
    /// even at insertion time; the invariant is shared with
    /// [`Storage::update_task_state`].
    pub fn insert_task(&self, task: &Task) -> Result<(), StorageError> {
        self.require_active_project(&task.project_id)?;
        if TaskState::from_wire(&task.state).is_none() {
            return Err(invalid(format!("invalid task state {}", task.state)));
        }
        if task.state == TASK_STATE_FAILED && task.failure_reason.is_none() {
            return Err(invalid("failed task requires a reason".to_owned()));
        }
        let sql = format!("INSERT INTO task ({TASK_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)");
        self.conn.execute(
            &sql,
            rusqlite::params![
                task.task_id,
                task.project_id,
                task.title,
                task.prompt,
                task.done_when_criteria,
                task.done_when_description,
                task.allowed_node_ids_json,
                task.allowed_agent_ids_json,
                task.needs_human_acceptance,
                task.state,
                task.failure_reason,
                task.created_at,
                task.updated_at,
            ],
        )?;
        Ok(())
    }

    fn load_task(&self, task_id: &str) -> Result<Task, StorageError> {
        let sql = format!("SELECT {TASK_COLUMNS} FROM task WHERE task_id = ?1");
        self.conn
            .query_row(&sql, rusqlite::params![task_id], map_task)
            .map_err(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => {
                    invalid(format!("task {task_id} does not exist"))
                }
                other => StorageError::Query(other),
            })
    }

    /// Read a task only when it belongs to `project_id`; a mismatch is a
    /// readable ownership error rather than a silent cross-project read.
    pub fn get_task_for_project(
        &self,
        project_id: &str,
        task_id: &str,
    ) -> Result<Task, StorageError> {
        let task = self.load_task(task_id)?;
        if task.project_id != project_id {
            return Err(invalid(format!(
                "task {task_id} belongs to project {}, not {project_id}",
                task.project_id
            )));
        }
        Ok(task)
    }

    pub fn list_tasks(&self, project_id: &str) -> Result<Vec<Task>, StorageError> {
        let sql = format!(
            "SELECT {TASK_COLUMNS} FROM task WHERE project_id = ?1 ORDER BY created_at, task_id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params![project_id], map_task)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(StorageError::Query)
    }

    /// Transition a task to a protocol state. `TASK_STATE_FAILED` requires a
    /// reason; a failed task never auto-returns to pending here.
    pub fn update_task_state(
        &self,
        task_id: &str,
        state: &str,
        reason: Option<String>,
        now: i64,
    ) -> Result<(), StorageError> {
        self.load_task(task_id)?;
        if TaskState::from_wire(state).is_none() {
            return Err(invalid(format!("invalid task state {state}")));
        }
        if state == TASK_STATE_FAILED && reason.is_none() {
            return Err(invalid("failed task requires a reason".to_owned()));
        }
        update_task_state_stmt(&self.conn, task_id, state, reason, now)?;
        Ok(())
    }

    /// Remove a task and all its executions (no foreign keys, so the cascade
    /// is explicit). Returns `false` when the task id was already absent.
    pub fn delete_task(&self, task_id: &str) -> Result<bool, StorageError> {
        delete_task_executions_stmt(&self.conn, task_id)?;
        delete_task_stmt(&self.conn, task_id)
    }

    /// Create an execution for a task. Both the task and its owning project
    /// must exist and agree; a binding for `(project, node)` must also exist.
    pub fn insert_execution(&self, execution: &Execution) -> Result<(), StorageError> {
        let task = self.load_task(&execution.task_id)?;
        if task.project_id != execution.project_id {
            return Err(invalid(format!(
                "task {} belongs to project {}, not {}",
                execution.task_id, task.project_id, execution.project_id
            )));
        }
        let binding = self.get_binding(&execution.project_id, &execution.node_id)?;
        if binding.is_none() {
            return Err(invalid(format!(
                "node {} has no binding in project {}",
                execution.node_id, execution.project_id
            )));
        }
        if ExecutionState::from_wire(&execution.state).is_none() {
            return Err(invalid(format!(
                "invalid execution state {}",
                execution.state
            )));
        }
        if execution.state == EXECUTION_STATE_FAILED && execution.reason.is_none() {
            return Err(invalid("failed execution requires a reason".to_owned()));
        }
        let sql = format!(
            "INSERT INTO execution ({EXECUTION_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)"
        );
        self.conn.execute(
            &sql,
            rusqlite::params![
                execution.execution_id,
                execution.task_id,
                execution.project_id,
                execution.node_id,
                execution.agent_id,
                execution.state,
                execution.reason,
                execution.output_json,
                execution.created_at,
                execution.started_at,
                execution.finished_at,
            ],
        )?;
        Ok(())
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
    ) -> Result<(), StorageError> {
        if ExecutionState::from_wire(state).is_none() {
            return Err(invalid(format!("invalid execution state {state}")));
        }
        if state == EXECUTION_STATE_FAILED && reason.is_none() {
            return Err(invalid("failed execution requires a reason".to_owned()));
        }
        self.conn.execute(
            "UPDATE execution SET state = ?2, reason = ?3, output_json = ?4, finished_at = ?5
             WHERE execution_id = ?1",
            rusqlite::params![execution_id, state, reason, output_json, finished_at],
        )?;
        Ok(())
    }

    pub fn delete_execution(&self, execution_id: &str) -> Result<bool, StorageError> {
        let changed = self.conn.execute(
            "DELETE FROM execution WHERE execution_id = ?1",
            rusqlite::params![execution_id],
        )?;
        Ok(changed > 0)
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

fn update_task_state_stmt(
    conn: &rusqlite::Connection,
    task_id: &str,
    state: &str,
    reason: Option<String>,
    now: i64,
) -> Result<(), StorageError> {
    conn.execute(
        "UPDATE task SET state = ?2, failure_reason = ?3, updated_at = ?4 WHERE task_id = ?1",
        rusqlite::params![task_id, state, reason, now],
    )
    .map(|_| ())
    .map_err(StorageError::Query)
}

fn delete_task_executions_stmt(
    conn: &rusqlite::Connection,
    task_id: &str,
) -> Result<(), StorageError> {
    conn.execute(
        "DELETE FROM execution WHERE task_id = ?1",
        rusqlite::params![task_id],
    )
    .map(|_| ())
    .map_err(StorageError::Query)
}

fn delete_task_stmt(conn: &rusqlite::Connection, task_id: &str) -> Result<bool, StorageError> {
    conn.execute(
        "DELETE FROM task WHERE task_id = ?1",
        rusqlite::params![task_id],
    )
    .map(|changed| changed > 0)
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
            state: "Idle".to_owned(),
            created_at,
            last_seq: 0,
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
                .state,
            "Running"
        );
        assert!(!storage
            .update_session_state("missing", "Failed")
            .expect("unknown session unchanged"));
        assert_eq!(storage.get_session("missing").expect("still missing"), None);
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
            shape: "center".to_string(),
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

    fn sample_task(id: &str, project_id: &str) -> Task {
        Task {
            task_id: id.to_string(),
            project_id: project_id.to_string(),
            title: "Implement stage1".to_string(),
            prompt: "Read the milestone".to_string(),
            done_when_criteria: Some("tests pass".to_string()),
            done_when_description: "All gates green".to_string(),
            allowed_node_ids_json: "[]".to_string(),
            allowed_agent_ids_json: "[]".to_string(),
            needs_human_acceptance: true,
            state: "pending".to_string(),
            failure_reason: None,
            created_at: 12,
            updated_at: 12,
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

        let mut bad_shape = project.clone();
        bad_shape.project_id = "bad-shape".to_string();
        bad_shape.shape = "sphere".to_string();
        assert_invalid(storage.insert_project(&bad_shape), "invalid project shape");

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
        assert_eq!(storage.list_projects().expect("list").len(), 2);

        assert_invalid(storage.archive_project("missing", 30), "does not exist");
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
    fn stage1_task_crud_states_and_archive() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .insert_project(&sample_project("p1"))
            .expect("insert project");
        let task = sample_task("t1", "p1");
        storage.insert_task(&task).expect("insert task");
        assert_eq!(storage.get_task_for_project("p1", "t1").expect("get"), task);
        assert_eq!(storage.list_tasks("p1").expect("list"), vec![task.clone()]);
        assert_invalid(
            storage.get_task_for_project("p2", "t1"),
            "belongs to project p1, not p2",
        );
        assert_invalid(
            storage.get_task_for_project("p1", "missing"),
            "does not exist",
        );

        // All six task states are accepted by the storage layer.
        for (index, state) in ["pending", "queued", "running", "review", "done", "failed"]
            .iter()
            .enumerate()
        {
            let mut candidate = sample_task(&format!("t-{index}"), "p1");
            candidate.state = (*state).to_string();
            if *state == "failed" {
                candidate.failure_reason = Some("boom".to_string());
            }
            storage.insert_task(&candidate).expect("insert valid state");
        }

        let mut invalid = sample_task("t-invalid", "p1");
        invalid.state = "unknown".to_string();
        assert_invalid(storage.insert_task(&invalid), "invalid task state");

        let mut failed_without_reason = sample_task("t-fail", "p1");
        failed_without_reason.state = "failed".to_string();
        assert_invalid(
            storage.insert_task(&failed_without_reason),
            "requires a reason",
        );

        // update_task_state shares the invariant.
        storage
            .update_task_state("t1", "running", None, 100)
            .expect("update state");
        let updated = storage.get_task_for_project("p1", "t1").expect("get");
        assert_eq!(updated.state, "running");
        assert_eq!(updated.updated_at, 100);
        assert_invalid(
            storage.update_task_state("t1", "unknown", None, 101),
            "invalid task state",
        );
        assert_invalid(
            storage.update_task_state("t1", "failed", None, 101),
            "requires a reason",
        );
        assert_invalid(
            storage.update_task_state("missing", "done", None, 101),
            "does not exist",
        );
        storage
            .update_task_state("t1", "failed", Some("oops".to_string()), 102)
            .expect("fail with reason");
        let failed = storage.get_task_for_project("p1", "t1").expect("get");
        assert_eq!(failed.state, "failed");
        assert_eq!(failed.failure_reason.as_deref(), Some("oops"));

        assert!(storage.archive_project("p1", 200).expect("archive"));
        let archived_task = storage
            .get_task_for_project("p1", "t1")
            .expect("history readable");
        assert_eq!(archived_task.state, "failed");
        let mut new_task = sample_task("t-after-archive", "p1");
        assert_invalid(
            storage.insert_task(&new_task),
            "archived; new tasks are not allowed",
        );
        new_task.project_id = "missing".to_string();
        assert_invalid(storage.insert_task(&new_task), "does not exist");
    }

    #[test]
    fn stage1_task_query_errors_propagate() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .insert_project(&sample_project("p1"))
            .expect("insert project");
        storage
            .insert_task(&sample_task("t1", "p1"))
            .expect("insert task");
        storage
            .conn
            .execute_batch("DROP TABLE task")
            .expect("drop task");
        assert!(matches!(
            storage.get_task_for_project("p1", "t1"),
            Err(StorageError::Query(_))
        ));
        assert!(matches!(
            storage.list_tasks("p1"),
            Err(StorageError::Query(_))
        ));
        assert!(matches!(
            storage.insert_task(&sample_task("t2", "p1")),
            Err(StorageError::Query(_))
        ));
        assert!(matches!(
            storage.update_task_state("t1", "done", None, 1),
            Err(StorageError::Query(_))
        ));
    }

    #[test]
    fn stage1_task_delete_cascades_executions() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        storage
            .insert_project(&sample_project("p1"))
            .expect("insert project");
        storage
            .insert_binding(&sample_binding("b1", "p1", "node-1"))
            .expect("insert binding");
        storage
            .insert_task(&sample_task("t1", "p1"))
            .expect("insert task");
        storage
            .insert_execution(&sample_execution("e1", "t1", "p1", "node-1"))
            .expect("insert execution");
        assert!(storage.delete_task("t1").expect("delete task"));
        assert!(!storage.delete_task("t1").expect("delete task again"));
        assert!(storage.list_executions("t1").expect("list").is_empty());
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
            .insert_task(&sample_task("t1", "p1"))
            .expect("insert task");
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

        assert_invalid(
            storage.get_task_for_project("p2", "t1"),
            "belongs to project p1, not p2",
        );
        assert_invalid(
            storage.get_task_for_project("p1", "missing-task"),
            "does not exist",
        );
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
            .insert_task(&sample_task("t1", "p1"))
            .expect("insert task");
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
        // Updating a non-existent execution is a no-op, not a panic.
        storage
            .update_execution_state("missing", "done", None, None, None)
            .expect("no-op update");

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
            .insert_task(&sample_task("t1", "p1"))
            .expect("insert task");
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

    #[test]
    fn stage1_require_active_project_rejects_invalid_stored_status() {
        let db = storage_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let mut project = sample_project("p1");
        project.status = "bogus".to_string();
        storage
            .insert_project(&project)
            .expect_err("validation rejects invalid status");
        // Persist it directly to simulate a legacy/corrupt row.
        storage
            .conn
            .execute(
                "INSERT INTO project (project_id, name, shape, status, created_at, archived_at)
                 VALUES ('p2', 'x', 'center', 'bogus', 1, NULL)",
                [],
            )
            .expect("insert corrupt row");
        let mut task = sample_task("t1", "p2");
        assert_invalid(storage.insert_task(&task), "invalid status");
        task.project_id = "missing".to_string();
        assert_invalid(storage.insert_task(&task), "does not exist");
    }
}
