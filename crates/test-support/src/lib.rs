//! Shared test helpers. Unique temporary directories for tests that need a
//! private SQLite file; uniqueness comes from the process id plus an atomic
//! counter so parallel `cargo test` runs never collide.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

static NEXT_DB: AtomicU64 = AtomicU64::new(0);

/// A uniquely named temporary directory, removed on `Drop`.
pub struct TempDb {
    dir: PathBuf,
    report_cleanup_error: Arc<dyn Fn(&std::io::Error) + Send + Sync>,
}

impl TempDb {
    /// Create a directory named with `prefix`, the process id and a counter.
    /// `report_cleanup_error` is called if `Drop` cannot remove the directory;
    /// tests can capture it to assert the failure path ran. Callers decide how
    /// to handle creation failure.
    pub fn new(
        prefix: &str,
        report_cleanup_error: impl Fn(&std::io::Error) + Send + Sync + 'static,
    ) -> Result<Self, std::io::Error> {
        let dir = std::env::temp_dir().join(format!(
            "{}-{}-{}",
            prefix,
            std::process::id(),
            NEXT_DB.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            report_cleanup_error: Arc::new(report_cleanup_error),
        })
    }

    /// Path of the SQLite file inside this directory.
    pub fn path(&self) -> PathBuf {
        self.dir.join("db.sqlite")
    }

    /// Directory itself. Fixtures that need a real directory tree (for
    /// example a fake bare git repository) root there instead of at
    /// `path()`, which points at the SQLite file inside it.
    pub fn dir(&self) -> &PathBuf {
        &self.dir
    }

    /// Make `Drop`'s directory removal fail (for cleanup-error tests).
    pub fn sabotage_cleanup(&self) -> Result<(), std::io::Error> {
        std::fs::remove_dir_all(&self.dir)
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_dir_all(&self.dir) {
            (self.report_cleanup_error)(&error);
        }
    }
}
