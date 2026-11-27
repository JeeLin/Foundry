//! Shared test helpers. Unique temporary directories for tests that need a
//! private SQLite file; uniqueness comes from the process id plus an atomic
//! counter so parallel `cargo test` runs never collide.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_DB: AtomicU64 = AtomicU64::new(0);

/// A uniquely named temporary directory, removed on `Drop`.
pub struct TempDb {
    dir: PathBuf,
    report_cleanup_error: fn(&std::io::Error),
}

impl TempDb {
    /// Create a directory named with `prefix`, the process id and a counter.
    /// Callers (tests) decide how to handle an I/O failure.
    pub fn new(
        prefix: &str,
        report_cleanup_error: fn(&std::io::Error),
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
            report_cleanup_error,
        })
    }

    /// Path of the SQLite file inside this directory.
    pub fn path(&self) -> PathBuf {
        self.dir.join("db.sqlite")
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
