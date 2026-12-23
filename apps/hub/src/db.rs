use crate::api::AppError;
use sha2::{Digest, Sha384};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{Row, SqliteConnection, SqlitePool};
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

const MIGRATIONS_TABLE: &str = "_sqlx_migrations";
const BUSY_TIMEOUT: Duration = Duration::from_millis(5000);

/// How long an issued session stays valid. The auth layer issues sessions with
/// this lifetime and the legacy upgrade backfills expired ones from it.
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
    adopt_legacy_schema(pool).await?;
    MIGRATOR.run(pool).await?;
    Ok(())
}

/// Databases written before SQLx carry their schema in `user_version` plus
/// hand-written upgrades. Finish those upgrades once, then record the
/// baseline migration so SQLx can take over from here.
async fn adopt_legacy_schema(pool: &SqlitePool) -> Result<(), AppError> {
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(pool)
        .await?;
    if version == 0 || has_migrations_table(pool).await? {
        return Ok(());
    }
    // Adoption must be all or nothing: a half-written baseline would leave a
    // migrations table that makes the next start skip the upgrade and then
    // fail on the tables the upgrade had already created.
    let mut tx = pool.begin().await?;
    legacy_upgrade(&mut tx).await?;
    create_migrations_table(&mut tx).await?;
    let checksum = Sha384::digest(include_bytes!("../migrations/0001_initial.sql"));
    sqlx::query(
        "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) VALUES (1, 'initial', 1, ?1, 0)",
    )
    .bind(checksum.to_vec())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

async fn has_migrations_table(pool: &SqlitePool) -> Result<bool, AppError> {
    let found: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1")
            .bind(MIGRATIONS_TABLE)
            .fetch_one(pool)
            .await?;
    Ok(found > 0)
}

async fn create_migrations_table(connection: &mut SqliteConnection) -> Result<(), AppError> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS _sqlx_migrations (
             version BIGINT PRIMARY KEY,
             description TEXT NOT NULL,
             installed_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
             success BOOLEAN NOT NULL,
             checksum BLOB NOT NULL,
             execution_time BIGINT NOT NULL
         )",
    )
    .execute(&mut *connection)
    .await?;
    Ok(())
}

async fn table_has_column(
    connection: &mut SqliteConnection,
    table: &str,
    column: &str,
) -> Result<bool, AppError> {
    let found: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2")
            .bind(table)
            .bind(column)
            .fetch_optional(&mut *connection)
            .await?;
    Ok(found.is_some())
}

/// The baseline schema is defined once, in the migration SQLx records as
/// applied. Replaying it for a legacy database must tolerate tables that
/// already exist, so `CREATE TABLE` becomes `CREATE TABLE IF NOT EXISTS`.
async fn legacy_baseline_schema(connection: &mut SqliteConnection) -> Result<(), AppError> {
    let baseline = include_str!("../migrations/0001_initial.sql")
        .replace("CREATE TABLE ", "CREATE TABLE IF NOT EXISTS ");
    sqlx::raw_sql(&baseline).execute(&mut *connection).await?;
    Ok(())
}

async fn legacy_upgrade(connection: &mut SqliteConnection) -> Result<(), AppError> {
    legacy_baseline_schema(&mut *connection).await?;
    legacy_upgrade_sessions(&mut *connection).await?;
    legacy_upgrade_resources(&mut *connection).await?;
    for column in [
        "fd_step",
        "fd_review",
        "fd_bugs",
        "fd_report",
        "fd_git_ref",
        "fd_events",
    ] {
        if !table_has_column(&mut *connection, "project_tasks", column).await? {
            sqlx::query(&format!(
                "ALTER TABLE project_tasks ADD COLUMN {column} TEXT NOT NULL DEFAULT ''"
            ))
            .execute(&mut *connection)
            .await?;
        }
    }
    Ok(())
}

async fn legacy_upgrade_sessions(connection: &mut SqliteConnection) -> Result<(), AppError> {
    if table_has_column(&mut *connection, "sessions", "expires_at").await? {
        return Ok(());
    }
    let ttl = SESSION_TTL_SECS;
    sqlx::raw_sql(&format!(
        "ALTER TABLE sessions RENAME TO sessions_legacy;
         CREATE TABLE sessions (
             token TEXT PRIMARY KEY,
             created_at INTEGER NOT NULL,
             expires_at INTEGER NOT NULL
         );
         INSERT INTO sessions (token, created_at, expires_at)
           SELECT token,
                  CASE WHEN CAST(created_at AS INTEGER) > 0
                       THEN CAST(created_at AS INTEGER)
                       ELSE strftime('%s', 'now') END,
                  CASE WHEN CAST(created_at AS INTEGER) > 0
                       THEN CAST(created_at AS INTEGER)
                       ELSE strftime('%s', 'now') END + {ttl}
           FROM sessions_legacy;
         DROP TABLE sessions_legacy;"
    ))
    .execute(&mut *connection)
    .await?;
    Ok(())
}

async fn legacy_upgrade_resources(connection: &mut SqliteConnection) -> Result<(), AppError> {
    if !table_has_column(&mut *connection, "resources", "fd_task_grants").await? {
        sqlx::query("ALTER TABLE resources ADD COLUMN fd_task_grants TEXT NOT NULL DEFAULT ''")
            .execute(&mut *connection)
            .await?;
    } else {
        let row = sqlx::query(
            "SELECT type FROM pragma_table_info('resources') WHERE name = 'fd_task_grants'",
        )
        .fetch_one(&mut *connection)
        .await?;
        let declared: String = row.get(0);
        if !declared.eq_ignore_ascii_case("TEXT") {
            // The column used to be declared INTEGER; grants are a
            // comma-separated id list, so rebuild with TEXT affinity.
            sqlx::raw_sql(
                "ALTER TABLE resources RENAME TO resources_legacy;
                 CREATE TABLE resources (
                     environment TEXT NOT NULL,
                     id INTEGER NOT NULL,
                     name TEXT NOT NULL,
                     address TEXT NOT NULL,
                     mcp INTEGER NOT NULL DEFAULT 0,
                     mode TEXT NOT NULL DEFAULT '只读',
                     fd_sensitive INTEGER NOT NULL DEFAULT 0,
                     fd_task_grants TEXT NOT NULL DEFAULT '',
                     PRIMARY KEY (environment, id)
                 );
                 INSERT INTO resources (environment, id, name, address, mcp, mode, fd_sensitive, fd_task_grants)
                   SELECT environment, id, name, address, mcp, mode, fd_sensitive,
                          CASE WHEN CAST(fd_task_grants AS TEXT) IN ('', '0') THEN ''
                               ELSE CAST(fd_task_grants AS TEXT) END
                   FROM resources_legacy;
                 DROP TABLE resources_legacy;",
            )
            .execute(&mut *connection)
            .await?;
        }
    }
    if !table_has_column(&mut *connection, "resources", "fd_sensitive").await? {
        sqlx::query("ALTER TABLE resources ADD COLUMN fd_sensitive INTEGER NOT NULL DEFAULT 0")
            .execute(&mut *connection)
            .await?;
    }
    for column in ["fd_kind", "fd_username", "fd_credential_ref"] {
        if !table_has_column(&mut *connection, "resources", column).await? {
            sqlx::query(&format!(
                "ALTER TABLE resources ADD COLUMN {column} TEXT NOT NULL DEFAULT ''"
            ))
            .execute(&mut *connection)
            .await?;
        }
    }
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

    async fn create_legacy(path: &Path, sql: &str) {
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
    async fn open_creates_missing_parent_directories() {
        let dir = temp_dir("parents");
        let path = dir.join("nested/data/foundry.db");
        let pool = open(&path).await.unwrap();
        assert!(path.parent().unwrap().is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        pool.close().await;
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
        create_legacy(
            &path,
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )
        .await;
        let error = open(&path).await.unwrap_err();
        assert!(is_internal(error));
    }

    #[tokio::test]
    async fn open_reports_broken_legacy_schema() {
        let dir = temp_dir("broken-legacy");
        let path = dir.join("foundry.db");
        create_legacy(
            &path,
            "CREATE TABLE sessions (token TEXT PRIMARY KEY, created_at TEXT NOT NULL);
             CREATE TABLE sessions_legacy (token TEXT);
             PRAGMA user_version = 5;",
        )
        .await;
        let error = open(&path).await.unwrap_err();
        assert!(is_internal(error));
    }

    #[tokio::test]
    async fn open_upgrades_minimal_legacy_database() {
        let dir = temp_dir("minimal-legacy");
        let path = dir.join("foundry.db");
        create_legacy(
            &path,
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE sessions (token TEXT PRIMARY KEY, created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL);
             INSERT INTO sessions VALUES ('keep', 1000, 2000);
             CREATE TABLE resources (environment TEXT NOT NULL, id INTEGER NOT NULL, name TEXT NOT NULL, address TEXT NOT NULL, mcp INTEGER NOT NULL DEFAULT 0, mode TEXT NOT NULL DEFAULT '只读', PRIMARY KEY (environment, id));
             INSERT INTO resources (environment, id, name, address) VALUES ('主环境', 1, 'db', 'mysql://db');
             CREATE TABLE project_tasks (id TEXT PRIMARY KEY, title TEXT NOT NULL, status TEXT NOT NULL, meta TEXT NOT NULL DEFAULT '', why TEXT NOT NULL DEFAULT '', fd_step TEXT NOT NULL DEFAULT '', fd_review TEXT NOT NULL DEFAULT '', fd_bugs TEXT NOT NULL DEFAULT '', fd_report TEXT NOT NULL DEFAULT '', fd_git_ref TEXT NOT NULL DEFAULT '', fd_events TEXT NOT NULL DEFAULT '');
             CREATE TABLE projects (name TEXT PRIMARY KEY, environment TEXT NOT NULL DEFAULT '', archived INTEGER NOT NULL DEFAULT 0);
             INSERT INTO projects VALUES ('主环境项目', '主环境', 0);
             INSERT INTO project_tasks (id, title, status) VALUES ('#7', '旧任务', '待办');
             PRAGMA user_version = 5;",
        )
        .await;
        let pool = open(&path).await.unwrap();
        let expires: i64 =
            sqlx::query_scalar("SELECT expires_at FROM sessions WHERE token = 'keep'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(expires, 2000);
        let grants: String =
            sqlx::query_scalar("SELECT fd_task_grants FROM resources WHERE id = 1")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(grants, "");
        let sensitive: i64 = sqlx::query_scalar("SELECT fd_sensitive FROM resources WHERE id = 1")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(sensitive, 0);
        let owner: String = sqlx::query_scalar("SELECT project FROM project_tasks WHERE id = '#7'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(owner, "主环境项目");
        let applied: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM _sqlx_migrations WHERE success = 1")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(applied as usize, MIGRATOR.migrations.len());
        pool.close().await;
    }

    #[tokio::test]
    async fn open_upgrades_partially_migrated_legacy_database() {
        let dir = temp_dir("partial-legacy");
        let path = dir.join("foundry.db");
        create_legacy(
            &path,
            "CREATE TABLE resources (environment TEXT NOT NULL, id INTEGER NOT NULL, name TEXT NOT NULL, address TEXT NOT NULL, mcp INTEGER NOT NULL DEFAULT 0, mode TEXT NOT NULL DEFAULT '只读', fd_sensitive INTEGER NOT NULL DEFAULT 0, fd_task_grants TEXT NOT NULL DEFAULT '', fd_kind TEXT NOT NULL DEFAULT '', PRIMARY KEY (environment, id));
             CREATE TABLE project_tasks (id TEXT PRIMARY KEY, title TEXT NOT NULL, status TEXT NOT NULL, meta TEXT NOT NULL DEFAULT '', why TEXT NOT NULL DEFAULT '', fd_step TEXT NOT NULL DEFAULT '');
             PRAGMA user_version = 5;",
        )
        .await;
        let pool = open(&path).await.unwrap();
        let task_columns: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM pragma_table_info('project_tasks') WHERE name LIKE 'fd_%'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(task_columns, 7);
        let resource_columns: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM pragma_table_info('resources') WHERE name LIKE 'fd_%'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(resource_columns, 5);
        pool.close().await;
    }
}
