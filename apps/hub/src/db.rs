use crate::api::AppError;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::path::Path;
use std::time::Duration;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// The migration set applied at startup, exposed so tests can assert against
/// the real count instead of a hardcoded number that goes stale on every new
/// migration.
#[cfg(test)]
pub fn migrator() -> &'static sqlx::migrate::Migrator {
    &MIGRATOR
}

const BUSY_TIMEOUT: Duration = Duration::from_millis(5000);

/// How long an issued session stays valid.
pub const SESSION_TTL_SECS: i64 = 7 * 24 * 60 * 60;

pub async fn open(path: &Path) -> Result<SqlitePool, AppError> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent).map_err(|error| AppError::Internal(error.to_string()))?;
    }
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(BUSY_TIMEOUT);
    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(options)
        .await?;
    restrict_permissions(path)?;
    prepare(&pool).await?;
    Ok(pool)
}

/// The database holds the password hash and provider credentials, so it must
/// not be readable by other accounts on the machine.
#[cfg(unix)]
fn restrict_permissions(path: &Path) -> Result<(), AppError> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|error| AppError::Internal(error.to_string()))
}

#[cfg(not(unix))]
fn restrict_permissions(_path: &Path) -> Result<(), AppError> {
    Ok(())
}

#[cfg(test)]
pub async fn open_in_memory() -> Result<SqlitePool, AppError> {
    // Every connection to `sqlite::memory:` is a separate database, so the
    // pool must stay on a single connection or migrations would be invisible.
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("in-memory SQLite must accept a connection");
    prepare(&pool).await?;
    Ok(pool)
}

async fn prepare(pool: &SqlitePool) -> Result<(), AppError> {
    MIGRATOR.run(pool).await?;
    Ok(())
}

/// A fresh per-process temporary directory for tests across the crate. The tag
/// keeps concurrently running tests apart.
#[cfg(test)]
pub(crate) fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("foundry-{tag}-{}", std::process::id()));
    let cleared = std::fs::remove_dir_all(&dir).is_ok();
    assert!(cleared || !dir.exists(), "cannot clear {dir:?}");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqliteConnectOptions;

    async fn create_database(path: &Path, sql: &str) {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(path)
                    .create_if_missing(true),
            )
            .await
            .unwrap();
        sqlx::raw_sql(sql).execute(&pool).await.unwrap();
        pool.close().await;
    }

    fn is_internal(error: AppError) -> bool {
        matches!(error, AppError::Internal(message) if !message.is_empty())
    }

    #[tokio::test]
    async fn open_creates_the_chat_first_schema() {
        let dir = temp_dir("chat-first-schema");
        let path = dir.join("foundry.db");
        let pool = open(&path).await.unwrap();
        assert!(path.parent().unwrap().is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let tables: Vec<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name != '_sqlx_migrations' ORDER BY name",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        for expected in [
            "admission_tokens",
            "approval_rules",
            "audit",
            "chat_sessions",
            "environment_resources",
            "environments",
            "manual_bins",
            "node_commands",
            "nodes",
            "notifications",
            "preferences",
            "providers",
            "registry_entries",
            "resources",
            "runtime_meta",
            "session_attachments",
            "session_events",
            "sessions",
            "settings",
            "skills",
            "projects",
            "git_platforms",
            "session_steps",
        ] {
            assert!(
                tables.iter().any(|name| name == expected),
                "missing table {expected}"
            );
        }
        let columns: Vec<String> =
            sqlx::query_scalar("SELECT name FROM pragma_table_info('chat_sessions')")
                .fetch_all(&pool)
                .await
                .unwrap();
        for expected in [
            "project_id",
            "work_dir",
            "fd_flow",
            "fd_step_current",
            "fd_step_done",
            "fd_step_total",
            "base_commit",
            "fd_work_branch",
            "fd_node_id",
            "fd_pr_url",
            "fd_transfer_to",
            "fd_merge_state",
            "fd_issue_number",
            "fd_issue_url",
            "fd_issue_title",
            "archived",
        ] {
            assert!(
                columns.iter().any(|c| c == expected),
                "missing column {expected}"
            );
        }
        assert!(!columns.iter().any(|c| c == "tag"));
        let allowed = [
            "admission_tokens",
            "approval_rules",
            "audit",
            "chat_sessions",
            "environment_resources",
            "environments",
            "git_platforms",
            "manual_bins",
            "node_commands",
            "nodes",
            "notifications",
            "permission_requests",
            "preferences",
            "project_issues",
            "projects",
            "providers",
            "registry_entries",
            "resources",
            "runtime_meta",
            "session_attachments",
            "session_events",
            "session_steps",
            "sessions",
            "settings",
            "skills",
        ];
        for table in &tables {
            assert!(
                allowed.iter().any(|name| name == table),
                "unexpected table {table}"
            );
        }
        let applied: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE success = 1")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(applied as usize, migrator().migrations.len());
        let journal: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(journal.to_lowercase(), "wal");
        pool.close().await;
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn restrict_permissions_reports_a_missing_file() {
        let dir = temp_dir("missing-permissions");
        let error = restrict_permissions(&dir.join("absent.db")).unwrap_err();
        assert!(is_internal(error));
    }

    #[tokio::test]
    async fn open_reports_path_without_parent() {
        let error = open(Path::new("/")).await.unwrap_err();
        assert!(is_internal(error));
    }

    #[tokio::test]
    async fn open_reports_unusable_parent_path() {
        let dir = temp_dir("bad-parent");
        let file = dir.join("file");
        std::fs::write(&file, b"x").unwrap();
        let error = open(&file.join("foundry.db")).await.unwrap_err();
        assert!(is_internal(error));
    }

    #[tokio::test]
    async fn open_reports_unopenable_database_path() {
        let dir = temp_dir("dir-as-db");
        let error = open(&dir).await.unwrap_err();
        assert!(is_internal(error));
    }

    #[tokio::test]
    async fn open_reports_conflicting_schema() {
        let dir = temp_dir("conflict");
        let path = dir.join("foundry.db");
        create_database(
            &path,
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )
        .await;
        let error = open(&path).await.unwrap_err();
        assert!(is_internal(error));
    }
}
