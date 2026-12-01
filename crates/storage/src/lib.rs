use std::path::Path;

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
}

/// Pure classifier for the follow-up existence check. Extracted so the query
/// result can be classified without a live connection. On a live connection
/// the preceding UPDATE fails first when the table is gone; this classifier
/// only maps the SELECT result after that UPDATE has succeeded.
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
}
