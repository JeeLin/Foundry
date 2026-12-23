//! Shared logging setup for Foundry binaries.
//!
//! Logs go to stderr and to daily-rotated files under the application data
//! directory (`<data_dir>/logs` unless [`LOG_DIR_ENV`] overrides it). Only the
//! most recent [`MAX_LOG_FILES`] files are kept.

use std::fmt;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use tracing::Level;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling;
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::fmt as fmt_layer;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// Number of daily log files kept per application before the oldest is deleted.
pub const MAX_LOG_FILES: usize = 14;
/// Overrides the log directory; defaults to `<data_dir>/logs`.
pub const LOG_DIR_ENV: &str = "FD_LOG_DIR";
/// Sets the maximum log level (`trace`, `debug`, `info`, `warn`, `error`).
pub const LOG_LEVEL_ENV: &str = "FD_LOG_LEVEL";

#[derive(Debug)]
pub enum LoggingError {
    CreateDir {
        path: PathBuf,
        source: std::io::Error,
    },
    BuildAppender {
        path: PathBuf,
        source: rolling::InitError,
    },
    AlreadyInitialized,
}

impl fmt::Display for LoggingError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CreateDir { path, source } => {
                write!(
                    formatter,
                    "failed to create log directory {}: {source}",
                    path.display()
                )
            }
            Self::BuildAppender { path, source } => {
                write!(
                    formatter,
                    "failed to open log files in {}: {source}",
                    path.display()
                )
            }
            Self::AlreadyInitialized => write!(formatter, "logging is already initialized"),
        }
    }
}

impl std::error::Error for LoggingError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::CreateDir { source, .. } => Some(source),
            Self::BuildAppender { source, .. } => Some(source),
            Self::AlreadyInitialized => None,
        }
    }
}

/// Keeps the background log writer alive; flushing happens when this is dropped.
pub struct LogHandle {
    _guard: WorkerGuard,
}

/// Resolves the log directory: `FD_LOG_DIR` when set, else `<data_dir>/logs`.
pub fn log_dir(data_dir: &Path) -> PathBuf {
    match std::env::var_os(LOG_DIR_ENV) {
        Some(dir) => PathBuf::from(dir),
        None => data_dir.join("logs"),
    }
}

/// Resolves the maximum log level from `FD_LOG_LEVEL`, defaulting to `info`.
pub fn level() -> Level {
    match std::env::var(LOG_LEVEL_ENV) {
        Ok(value) => value.parse().unwrap_or(Level::INFO),
        Err(_) => Level::INFO,
    }
}

/// Installs the global subscriber writing to stderr and to a daily-rotated file.
///
/// Can only succeed once per process; a second call returns
/// [`LoggingError::AlreadyInitialized`].
pub fn init(app: &str, data_dir: &Path) -> Result<LogHandle, LoggingError> {
    let dir = log_dir(data_dir);
    std::fs::create_dir_all(&dir).map_err(|source| LoggingError::CreateDir {
        path: dir.clone(),
        source,
    })?;
    let files = rolling::Builder::new()
        .rotation(rolling::Rotation::DAILY)
        .filename_prefix(app)
        .filename_suffix("log")
        .max_log_files(MAX_LOG_FILES)
        .build(&dir)
        .map_err(|source| LoggingError::BuildAppender {
            path: dir.clone(),
            source,
        })?;
    let (file_writer, guard) = tracing_appender::non_blocking(files);
    let console = fmt_layer::layer()
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal());
    let file = fmt_layer::layer().with_writer(file_writer).with_ansi(false);
    tracing_subscriber::registry()
        .with(LevelFilter::from_level(level()))
        .with(console)
        .with(file)
        .try_init()
        .map_err(|_| LoggingError::AlreadyInitialized)?;
    Ok(LogHandle { _guard: guard })
}

#[cfg(test)]
mod tests {
    use super::*;

    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn temp_dir(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("foundry-logging-{name}-{}", std::process::id()))
    }

    #[test]
    fn level_and_dir_read_environment_overrides() {
        let _guard = ENV_LOCK.lock().unwrap();
        std::env::remove_var(LOG_DIR_ENV);
        std::env::remove_var(LOG_LEVEL_ENV);
        assert_eq!(
            log_dir(Path::new("/data/node")),
            PathBuf::from("/data/node/logs")
        );
        assert_eq!(level(), Level::INFO);

        std::env::set_var(LOG_DIR_ENV, "/var/log/foundry");
        std::env::set_var(LOG_LEVEL_ENV, "debug");
        assert_eq!(
            log_dir(Path::new("/data/node")),
            PathBuf::from("/var/log/foundry")
        );
        assert_eq!(level(), Level::DEBUG);

        std::env::set_var(LOG_LEVEL_ENV, "not-a-level");
        assert_eq!(level(), Level::INFO);

        std::env::remove_var(LOG_DIR_ENV);
        std::env::remove_var(LOG_LEVEL_ENV);
    }

    #[test]
    fn init_writes_a_daily_file_and_only_succeeds_once() {
        let _guard = ENV_LOCK.lock().unwrap();
        let data = temp_dir("init");
        let _ = std::fs::remove_dir_all(&data);
        std::env::remove_var(LOG_DIR_ENV);
        std::env::remove_var(LOG_LEVEL_ENV);

        std::fs::create_dir_all(&data).unwrap();
        let blocked = data.join("logs");
        std::fs::write(&blocked, b"not a directory").unwrap();
        let error = init("hub", &data).err().unwrap();
        assert!(matches!(&error, LoggingError::CreateDir { .. }));
        assert!(error.to_string().contains("log directory"));
        assert!(std::error::Error::source(&error).is_some());

        std::fs::remove_file(&blocked).unwrap();
        let handle = init("hub", &data).unwrap();
        tracing::info!("hello from the logging test");
        drop(handle);

        let files: Vec<PathBuf> = std::fs::read_dir(data.join("logs"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(files.len(), 1);
        let contents = std::fs::read_to_string(&files[0]).unwrap();
        assert!(contents.contains("hello from the logging test"));

        // A directory where the log file should be makes opening it fail.
        std::fs::remove_file(&files[0]).unwrap();
        std::fs::create_dir(&files[0]).unwrap();
        let error = init("hub", &data).err().unwrap();
        assert!(matches!(&error, LoggingError::BuildAppender { .. }));
        assert!(error.to_string().contains("failed to open log files"));
        assert!(std::error::Error::source(&error).is_some());
        std::fs::remove_dir(&files[0]).unwrap();

        let error = init("hub", &data).err().unwrap();
        assert!(matches!(&error, LoggingError::AlreadyInitialized));
        assert!(error.to_string().contains("already initialized"));
        assert!(std::error::Error::source(&error).is_none());

        std::fs::remove_dir_all(&data).unwrap();
    }
}
