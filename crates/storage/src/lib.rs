use std::path::Path;

/// Canonical device status values shared by all producers.
pub const DEVICE_STATUS_ONLINE: &str = "online";
pub const DEVICE_STATUS_OFFLINE: &str = "offline";

#[derive(Debug)]
pub enum StorageError {
    Open(rusqlite::Error),
    Query(rusqlite::Error),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub node_id: String,
    pub fingerprint: String,
    pub status: String,
    pub last_heartbeat: Option<i64>,
    pub meta_json: String,
    pub created_at: i64,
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
                af_started_at INTEGER,
                af_finished_at INTEGER
             );",
            )
            .map_err(StorageError::Query)
    }

    pub fn upsert_device(&self, device: &Device) -> Result<(), StorageError> {
        self.conn.execute(
            "INSERT INTO device (node_id, fingerprint, status, last_heartbeat, meta_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(node_id) DO UPDATE SET
                fingerprint = excluded.fingerprint,
                status = excluded.status,
                last_heartbeat = excluded.last_heartbeat,
                meta_json = excluded.meta_json",
            rusqlite::params![
                device.node_id,
                device.fingerprint,
                device.status,
                device.last_heartbeat,
                device.meta_json,
                device.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn get_device(&self, node_id: &str) -> Result<Option<Device>, StorageError> {
        let mut stmt = self
            .conn
            .prepare("SELECT node_id, fingerprint, status, last_heartbeat, meta_json, created_at FROM device WHERE node_id = ?1")?;
        let mut rows = stmt.query(rusqlite::params![node_id])?;
        let row = rows.next()?;
        match row {
            Some(row) => Ok(Some(Device {
                node_id: row.get(0)?,
                fingerprint: row.get(1)?,
                status: row.get(2)?,
                last_heartbeat: row.get(3)?,
                meta_json: row.get(4)?,
                created_at: row.get(5)?,
            })),
            None => Ok(None),
        }
    }

    pub fn list_devices(&self) -> Result<Vec<Device>, StorageError> {
        let mut stmt = self.conn.prepare(
            "SELECT node_id, fingerprint, status, last_heartbeat, meta_json, created_at FROM device ORDER BY node_id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(Device {
                node_id: row.get(0)?,
                fingerprint: row.get(1)?,
                status: row.get(2)?,
                last_heartbeat: row.get(3)?,
                meta_json: row.get(4)?,
                created_at: row.get(5)?,
            })
        })?;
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
        TempDb::new("af-storage", |_| {}).expect("create temp db dir")
    }

    fn sample_device(node_id: &str) -> Device {
        Device {
            node_id: node_id.to_string(),
            fingerprint: "a1b2c3d4e5f60718".to_string(),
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
    fn open_returns_err_for_unwritable_path() {
        let db = storage_temp_db();
        let impossible = db.path().join("missing-parent").join("db.sqlite");
        assert!(Storage::open(&impossible).is_err());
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
}
