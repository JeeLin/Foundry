use crate::api::AppError;
use crate::status::{
    COMMAND_DELIVERED, COMMAND_FAILED, COMMAND_PENDING, COMMAND_SUPERSEDED, SYNC_PENDING,
    SYNC_QUEUED,
};
use axum::extract::State;
use axum::Json;
use protocol::COMMAND_CONFIG_SYNC;
use serde::{Deserialize, Serialize};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};
use std::collections::{BTreeMap, HashMap};

const ADMISSION_ONE_TIME_TOKEN: &str = "一次性令牌";
const ADMISSION_MANUAL_APPROVAL: &str = "手动批准";
const MODE_READ_ONLY: &str = "只读";
const MODE_WRITABLE: &str = "可写";
const ENVIRONMENT_NAME_REQUIRED: &str = "environment name is required";
const RESOURCE_NAME_REQUIRED: &str = "resource name is required";
/// Not-found texts. The API answers with these exact words, so every branch
/// that reports a missing row reads them from here instead of a copy.
pub(crate) const ENVIRONMENT_NOT_FOUND: &str = "environment not found";
pub(crate) const RESOURCE_NOT_FOUND: &str = "resource not found";
const ENVIRONMENT_ALREADY_EXISTS: &str = "environment already exists";

/// The columns every `Resource` read returns, in the order `resource_from_row`
/// expects. Keeping one list means a new field cannot be silently dropped from
/// only some of the queries.
const RESOURCE_COLUMNS: &str =
    "id, name, address, mcp, mode, fd_sensitive, fd_task_grants, fd_kind, fd_username, fd_credential_ref";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Resource {
    pub id: u64,
    pub name: String,
    pub address: String,
    pub mcp: bool,
    pub mode: String,
    pub fd_sensitive: bool,
    pub fd_task_grants: String,
    pub fd_kind: String,
    pub fd_username: String,
    pub fd_credential_ref: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ConfigItem {
    pub name: String,
    pub value: String,
    pub secret: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq, Default)]
pub struct AgentConfig {
    pub providers: Vec<ConfigItem>,
    pub skills: Vec<ConfigItem>,
    pub rules: Vec<ConfigItem>,
    pub context: Vec<ConfigItem>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Environment {
    pub name: String,
    pub purpose: String,
    pub admission: String,
    pub resources: Vec<Resource>,
    pub config: AgentConfig,
    pub config_version: u64,
    pub sync_status: String,
    pub synced_at: u64,
    pub next_resource_id: u64,
    pub nodes: Vec<String>,
    pub agents: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct EnvironmentCreateRequest {
    pub name: String,
    #[serde(default)]
    pub purpose: String,
    #[serde(default = "default_admission")]
    pub admission: String,
}

fn default_admission() -> String {
    ADMISSION_ONE_TIME_TOKEN.to_string()
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct EnvironmentCopyRequest {
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct EnvironmentRenameRequest {
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ResourceRequest {
    pub name: String,
    pub address: String,
    #[serde(default)]
    pub mcp: bool,
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default)]
    pub fd_sensitive: bool,
    #[serde(default)]
    pub fd_task_grants: String,
    #[serde(default)]
    pub fd_kind: String,
    #[serde(default)]
    pub fd_username: String,
    #[serde(default)]
    pub fd_credential_ref: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ResourceGrantRequest {
    pub task_id: String,
}

fn default_mode() -> String {
    MODE_READ_ONLY.to_string()
}

/// Builds a `Resource` from a row selecting `RESOURCE_COLUMNS`. Every read of a
/// resource goes through here so a new field is added in one place.
fn resource_from_row(row: &SqliteRow) -> Resource {
    Resource {
        id: row.get::<i64, _>(0) as u64,
        name: row.get(1),
        address: row.get(2),
        mcp: row.get::<i64, _>(3) != 0,
        mode: row.get(4),
        fd_sensitive: row.get::<i64, _>(5) == 1,
        fd_task_grants: row.get(6),
        fd_kind: row.get(7),
        fd_username: row.get(8),
        fd_credential_ref: row.get(9),
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ConfigCopyRequest {
    pub source: String,
}

/// The nodes and agent names per environment, keyed by environment name. Both
/// part of each pair are ordered lists ready for the environment projection.
type Fleets = BTreeMap<String, (Vec<String>, Vec<String>)>;

#[derive(Clone)]
pub struct EnvironmentState {
    pool: SqlitePool,
}

impl EnvironmentState {
    pub fn from_pool(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Whether an environment with this name exists. Every existence check
    /// goes through here so the query has one definition.
    pub(crate) async fn exists(pool: &SqlitePool, name: &str) -> Result<bool, AppError> {
        let found: Option<i64> = sqlx::query_scalar("SELECT 1 FROM environments WHERE name = ?1")
            .bind(name)
            .fetch_optional(pool)
            .await?;
        Ok(found.is_some())
    }

    async fn load_config(pool: &SqlitePool, name: &str) -> Result<AgentConfig, AppError> {
        let mut config = AgentConfig::default();
        let rows = sqlx::query(
            "SELECT group_name, name, value, secret FROM config_items WHERE environment = ?1 ORDER BY id",
        )
        .bind(name)
        .fetch_all(pool)
        .await?;
        for row in rows {
            let group: String = row.get(0);
            let item = ConfigItem {
                name: row.get(1),
                value: row.get(2),
                secret: row.get::<i64, _>(3) != 0,
            };
            match group.as_str() {
                "provider" => config.providers.push(item),
                "skill" => config.skills.push(item),
                "rule" => config.rules.push(item),
                "context" => config.context.push(item),
                _ => return Err(AppError::Internal("unknown config group".to_string())),
            }
        }
        Ok(config)
    }

    async fn load_resources(pool: &SqlitePool, name: &str) -> Result<Vec<Resource>, AppError> {
        let rows = sqlx::query(&format!(
            "SELECT {RESOURCE_COLUMNS} FROM resources WHERE environment = ?1 ORDER BY id"
        ))
        .bind(name)
        .fetch_all(pool)
        .await?;
        Ok(rows.iter().map(resource_from_row).collect())
    }

    /// The nodes admitted into an environment, ordered by name. Every reader
    /// of the fleet goes through here so the query has one definition.
    async fn node_names(pool: &SqlitePool, environment: &str) -> Result<Vec<String>, AppError> {
        Ok(
            sqlx::query_scalar("SELECT name FROM nodes WHERE environment = ?1 ORDER BY name")
                .bind(environment)
                .fetch_all(pool)
                .await?,
        )
    }

    /// A node belongs to exactly one environment, so the fleet of an
    /// environment is only the nodes admitted into it. The agent names are the
    /// distinct probes those nodes reported, in node order.
    fn fleets_from_rows(rows: Vec<(String, String, String)>) -> Result<Fleets, AppError> {
        let mut fleets: Fleets = BTreeMap::new();
        for (environment, node, report) in rows {
            let entry = fleets.entry(environment).or_default();
            entry.0.push(node);
            let probes: Vec<acp::AgentProbe> = serde_json::from_str(&report)
                .map_err(|error| AppError::Internal(format!("invalid agent report: {error}")))?;
            for probe in probes {
                if !entry.1.contains(&probe.name) {
                    entry.1.push(probe.name);
                }
            }
        }
        Ok(fleets)
    }

    /// The fleets of every environment in one query, so listing environments
    /// costs the same number of node queries however many there are.
    async fn all_fleets(pool: &SqlitePool) -> Result<Fleets, AppError> {
        let rows = sqlx::query_as::<_, (String, String, String)>(
            "SELECT environment, name, agents FROM nodes ORDER BY environment, name",
        )
        .fetch_all(pool)
        .await?;
        Self::fleets_from_rows(rows)
    }

    async fn load(pool: &SqlitePool, name: &str) -> Result<Environment, AppError> {
        let fleet = Self::all_fleets(pool)
            .await?
            .remove(name)
            .unwrap_or_default();
        Self::assemble(pool, name, fleet).await
    }

    async fn assemble(
        pool: &SqlitePool,
        name: &str,
        (nodes, agents): (Vec<String>, Vec<String>),
    ) -> Result<Environment, AppError> {
        let row = sqlx::query(
            "SELECT name, config_version, sync_status, synced_at, next_resource_id, purpose, admission FROM environments WHERE name = ?1",
        )
        .bind(name)
        .fetch_one(pool)
        .await?;
        Ok(Environment {
            name: row.get(0),
            purpose: row.get(5),
            admission: row.get(6),
            resources: Self::load_resources(pool, name).await?,
            config: Self::load_config(pool, name).await?,
            config_version: row.get::<i64, _>(1) as u64,
            sync_status: row.get(2),
            synced_at: row.get::<i64, _>(3) as u64,
            next_resource_id: row.get::<i64, _>(4) as u64,
            nodes,
            agents,
        })
    }

    /// Names are required, and the message names the thing the caller was
    /// creating so a resource error cannot read as an environment error.
    fn validate_name(name: &str, required: &'static str) -> Result<(), AppError> {
        if name.trim().is_empty() {
            return Err(AppError::BadRequest(required));
        }
        Ok(())
    }

    fn validate_admission(admission: &str) -> Result<(), AppError> {
        if admission == ADMISSION_ONE_TIME_TOKEN || admission == ADMISSION_MANUAL_APPROVAL {
            return Ok(());
        }
        Err(AppError::BadRequest(
            "admission must be a one-time token or manual approval",
        ))
    }

    fn validate_mode(mode: &str) -> Result<(), AppError> {
        if mode == MODE_READ_ONLY || mode == MODE_WRITABLE {
            return Ok(());
        }
        Err(AppError::BadRequest("mode must be read-only or writable"))
    }

    /// Parse a stored or submitted grant list: comma-separated task ids with
    /// surrounding whitespace dropped and empty items ignored. Every place that
    /// reads grants goes through this so the semantics stay identical.
    fn grant_list(raw: &str) -> Vec<&str> {
        raw.split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .collect()
    }

    /// A task id is a non-empty token of at most 128 bytes without separators
    /// or control characters. Every path that accepts or checks one uses this
    /// rule so a grant stored by one endpoint cannot be rejected by another.
    fn valid_task_id(task_id: &str) -> Result<&str, AppError> {
        let task_id = task_id.trim();
        if task_id.is_empty()
            || task_id.len() > 128
            || task_id.contains(',')
            || task_id.contains(char::is_control)
        {
            return Err(AppError::BadRequest("invalid task id"));
        }
        Ok(task_id)
    }

    /// Grants are a comma-separated list of task ids. Normalize the list and
    /// reject duplicates so authorization state stays unambiguous.
    fn normalize_grants(raw: &str) -> Result<String, AppError> {
        let mut grants: Vec<&str> = Vec::new();
        for item in Self::grant_list(raw) {
            let item = Self::valid_task_id(item)?;
            if grants.contains(&item) {
                return Err(AppError::BadRequest("duplicate task id in grants"));
            }
            grants.push(item);
        }
        Ok(grants.join(","))
    }

    pub async fn list(&self) -> Result<Vec<Environment>, AppError> {
        let names = sqlx::query_scalar::<_, String>("SELECT name FROM environments ORDER BY name")
            .fetch_all(&self.pool)
            .await?;
        let mut fleets = Self::all_fleets(&self.pool).await?;
        let mut environments = Vec::with_capacity(names.len());
        for name in names {
            let fleet = fleets.remove(&name).unwrap_or_default();
            environments.push(Self::assemble(&self.pool, &name, fleet).await?);
        }
        Ok(environments)
    }

    pub async fn create(&self, request: EnvironmentCreateRequest) -> Result<Environment, AppError> {
        Self::validate_name(&request.name, ENVIRONMENT_NAME_REQUIRED)?;
        Self::validate_admission(&request.admission)?;
        if Self::exists(&self.pool, &request.name).await? {
            return Err(AppError::BadRequest(ENVIRONMENT_ALREADY_EXISTS));
        }
        sqlx::query(
            &format!("INSERT INTO environments (name, config_version, sync_status, synced_at, next_resource_id, purpose, admission) VALUES (?1, 1, '{SYNC_PENDING}', 0, 1, ?2, ?3)"),
        )
        .bind(&request.name)
        .bind(&request.purpose)
        .bind(&request.admission)
        .execute(&self.pool)
        .await?;
        Self::load(&self.pool, &request.name).await
    }

    pub async fn rename(&self, from: &str, to: String) -> Result<Environment, AppError> {
        Self::validate_name(&to, ENVIRONMENT_NAME_REQUIRED)?;
        if !Self::exists(&self.pool, from).await? {
            return Err(AppError::BadRequest(ENVIRONMENT_NOT_FOUND));
        }
        if to != from && Self::exists(&self.pool, &to).await? {
            return Err(AppError::BadRequest(ENVIRONMENT_ALREADY_EXISTS));
        }
        let mut transaction = self.pool.begin().await?;
        sqlx::query("UPDATE environments SET name = ?2 WHERE name = ?1")
            .bind(from)
            .bind(&to)
            .execute(&mut *transaction)
            .await?;
        sqlx::query("UPDATE resources SET environment = ?2 WHERE environment = ?1")
            .bind(from)
            .bind(&to)
            .execute(&mut *transaction)
            .await?;
        sqlx::query("UPDATE config_items SET environment = ?2 WHERE environment = ?1")
            .bind(from)
            .bind(&to)
            .execute(&mut *transaction)
            .await?;
        sqlx::query("UPDATE projects SET environment = ?2 WHERE environment = ?1")
            .bind(from)
            .bind(&to)
            .execute(&mut *transaction)
            .await?;
        // Nodes and admission tokens are bound to the environment; leaving
        // them on the old name would orphan them after the rename.
        sqlx::query("UPDATE nodes SET environment = ?2 WHERE environment = ?1")
            .bind(from)
            .bind(&to)
            .execute(&mut *transaction)
            .await?;
        sqlx::query("UPDATE admission_tokens SET environment = ?2 WHERE environment = ?1")
            .bind(from)
            .bind(&to)
            .execute(&mut *transaction)
            .await?;
        // Queued commands embed the environment name in their payload; without
        // rewriting it a later node report would update the old name.
        sqlx::query(
            "UPDATE node_commands SET payload = json_set(payload, '$.environment', ?2) WHERE kind = ?3 AND json_extract(payload, '$.environment') = ?1",
        )
        .bind(from)
        .bind(&to)
        .bind(COMMAND_CONFIG_SYNC)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Self::load(&self.pool, &to).await
    }

    pub async fn copy(&self, from: &str, to: String) -> Result<Environment, AppError> {
        Self::validate_name(&to, ENVIRONMENT_NAME_REQUIRED)?;
        if !Self::exists(&self.pool, from).await? {
            return Err(AppError::BadRequest(ENVIRONMENT_NOT_FOUND));
        }
        if Self::exists(&self.pool, &to).await? {
            return Err(AppError::BadRequest(ENVIRONMENT_ALREADY_EXISTS));
        }
        let secret_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM config_items WHERE environment = ?1 AND secret = 1",
        )
        .bind(from)
        .fetch_one(&self.pool)
        .await?;
        if secret_count > 0 {
            return Err(AppError::BadRequest("secret values are not copied"));
        }
        let mut transaction = self.pool.begin().await?;
        sqlx::query(
            &format!("INSERT INTO environments (name, config_version, sync_status, synced_at, next_resource_id, purpose, admission) SELECT ?2, 1, '{SYNC_PENDING}', 0, next_resource_id, purpose, admission FROM environments WHERE name = ?1"),
        )
        .bind(from)
        .bind(&to)
        .execute(&mut *transaction)
        .await?;
        // Task grants are authorizations for tasks in the source environment, so a
        // snapshot copy keeps the resource identity but never propagates them.
        sqlx::query(
            "INSERT INTO resources (environment, id, name, address, mcp, mode, fd_sensitive, fd_task_grants, fd_kind, fd_username, fd_credential_ref) SELECT ?2, id, name, address, mcp, mode, fd_sensitive, '', fd_kind, fd_username, fd_credential_ref FROM resources WHERE environment = ?1",
        )
        .bind(from)
        .bind(&to)
        .execute(&mut *transaction)
        .await?;
        sqlx::query(
            "INSERT INTO config_items (environment, group_name, name, value, secret) SELECT ?2, group_name, name, value, secret FROM config_items WHERE environment = ?1",
        )
        .bind(from)
        .bind(&to)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Self::load(&self.pool, &to).await
    }

    pub async fn add_resource(
        &self,
        environment: &str,
        request: ResourceRequest,
    ) -> Result<Resource, AppError> {
        Self::validate_name(&request.name, RESOURCE_NAME_REQUIRED)?;
        Self::validate_mode(&request.mode)?;
        let fd_task_grants = Self::normalize_grants(&request.fd_task_grants)?;
        if !Self::exists(&self.pool, environment).await? {
            return Err(AppError::BadRequest(ENVIRONMENT_NOT_FOUND));
        }
        let mut transaction = self.pool.begin().await?;
        // Allocate the id inside the write transaction: a separate read lets
        // two concurrent requests pick the same id and the loser hit the key.
        let id: i64 = sqlx::query_scalar(
            &format!("UPDATE environments SET next_resource_id = next_resource_id + 1, sync_status = '{SYNC_PENDING}' WHERE name = ?1 RETURNING next_resource_id - 1"),
        )
        .bind(environment)
        .fetch_optional(&mut *transaction)
        .await?
        .ok_or(AppError::BadRequest(ENVIRONMENT_NOT_FOUND))?;
        let row = sqlx::query(&format!(
            "INSERT INTO resources (environment, id, name, address, mcp, mode, fd_sensitive, fd_task_grants, fd_kind, fd_username, fd_credential_ref) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) RETURNING {RESOURCE_COLUMNS}",
        ))
        .bind(environment)
        .bind(id)
        .bind(&request.name)
        .bind(&request.address)
        .bind(request.mcp)
        .bind(&request.mode)
        .bind(request.fd_sensitive)
        .bind(&fd_task_grants)
        .bind(&request.fd_kind)
        .bind(&request.fd_username)
        .bind(&request.fd_credential_ref)
        .fetch_one(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(resource_from_row(&row))
    }

    pub async fn grant_resource(
        &self,
        environment: &str,
        id: u64,
        task_id: &str,
    ) -> Result<Resource, AppError> {
        let task_id = Self::valid_task_id(task_id)?;
        let mut transaction = self.pool.begin().await?;
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT fd_task_grants FROM resources WHERE environment = ?1 AND id = ?2",
        )
        .bind(environment)
        .bind(id as i64)
        .fetch_optional(&mut *transaction)
        .await?;
        let Some(existing) = existing else {
            return Err(AppError::BadRequest(RESOURCE_NOT_FOUND));
        };
        let mut grants: Vec<&str> = Self::grant_list(&existing);
        if !grants.contains(&task_id) {
            grants.push(task_id);
        }
        let row = sqlx::query(&format!(
            "UPDATE resources SET fd_task_grants = ?3 WHERE environment = ?1 AND id = ?2 RETURNING {RESOURCE_COLUMNS}",
        ))
        .bind(environment)
        .bind(id as i64)
        .bind(grants.join(","))
        .fetch_one(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(resource_from_row(&row))
    }

    pub async fn resource_access(
        &self,
        environment: &str,
        id: u64,
        task_id: &str,
    ) -> Result<bool, AppError> {
        // An id that could never be stored as a grant (empty, too long,
        // separators, control characters) matches nothing; it is not an error
        // because the query string is free-form input.
        let task_id = Self::valid_task_id(task_id).ok();
        let row = sqlx::query(
            "SELECT fd_sensitive, fd_task_grants FROM resources WHERE environment = ?1 AND id = ?2",
        )
        .bind(environment)
        .bind(id as i64)
        .fetch_optional(&self.pool)
        .await?;
        match row {
            None => Err(AppError::BadRequest(RESOURCE_NOT_FOUND)),
            Some(row) => {
                let sensitive: i64 = row.get(0);
                let grants: String = row.get(1);
                if sensitive == 1 {
                    Ok(task_id.is_some_and(|task_id| Self::grant_list(&grants).contains(&task_id)))
                } else {
                    Ok(true)
                }
            }
        }
    }

    pub async fn update_resource(
        &self,
        environment: &str,
        id: u64,
        request: ResourceRequest,
    ) -> Result<Resource, AppError> {
        Self::validate_name(&request.name, RESOURCE_NAME_REQUIRED)?;
        Self::validate_mode(&request.mode)?;
        let fd_task_grants = Self::normalize_grants(&request.fd_task_grants)?;
        let mut transaction = self.pool.begin().await?;
        let row = sqlx::query(&format!(
            "UPDATE resources SET name = ?3, address = ?4, mcp = ?5, mode = ?6, fd_sensitive = ?7, fd_task_grants = ?8, fd_kind = ?9, fd_username = ?10, fd_credential_ref = ?11 WHERE environment = ?1 AND id = ?2 RETURNING {RESOURCE_COLUMNS}",
        ))
        .bind(environment)
        .bind(id as i64)
        .bind(&request.name)
        .bind(&request.address)
        .bind(request.mcp)
        .bind(&request.mode)
        .bind(request.fd_sensitive)
        .bind(&fd_task_grants)
        .bind(&request.fd_kind)
        .bind(&request.fd_username)
        .bind(&request.fd_credential_ref)
        .fetch_optional(&mut *transaction)
        .await?
        .ok_or(AppError::BadRequest(RESOURCE_NOT_FOUND))?;
        Self::mark_pending(&mut transaction, environment).await?;
        transaction.commit().await?;
        Ok(resource_from_row(&row))
    }

    /// Deletes an environment together with its resources and config. It is
    /// only allowed while no project points at it, so a project never keeps a
    /// dangling environment name.
    pub async fn delete(&self, environment: &str) -> Result<(), AppError> {
        if !Self::exists(&self.pool, environment).await? {
            return Err(AppError::BadRequest(ENVIRONMENT_NOT_FOUND));
        }
        let used: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM projects WHERE environment = ?1 LIMIT 1")
                .bind(environment)
                .fetch_optional(&self.pool)
                .await?;
        if used.is_some() {
            return Err(AppError::BadRequest(
                "environment is used by a project; move or delete the project first",
            ));
        }
        let mut transaction = self.pool.begin().await?;
        sqlx::query("DELETE FROM resources WHERE environment = ?1")
            .bind(environment)
            .execute(&mut *transaction)
            .await?;
        sqlx::query("DELETE FROM config_items WHERE environment = ?1")
            .bind(environment)
            .execute(&mut *transaction)
            .await?;
        // Nodes and tokens only exist inside an environment, so they go with
        // it instead of dangling on a name that no longer resolves. Their
        // queued commands go too: a later node with the same name must not
        // receive work meant for the deleted environment.
        sqlx::query(
            "DELETE FROM node_commands WHERE node_name IN (SELECT name FROM nodes WHERE environment = ?1)",
        )
        .bind(environment)
        .execute(&mut *transaction)
        .await?;
        sqlx::query("DELETE FROM nodes WHERE environment = ?1")
            .bind(environment)
            .execute(&mut *transaction)
            .await?;
        sqlx::query("DELETE FROM admission_tokens WHERE environment = ?1")
            .bind(environment)
            .execute(&mut *transaction)
            .await?;
        sqlx::query("DELETE FROM environments WHERE name = ?1")
            .bind(environment)
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        Ok(())
    }

    pub async fn remove_resource(&self, environment: &str, id: u64) -> Result<(), AppError> {
        if !Self::exists(&self.pool, environment).await? {
            return Err(AppError::BadRequest(ENVIRONMENT_NOT_FOUND));
        }
        let mut transaction = self.pool.begin().await?;
        let removed = sqlx::query("DELETE FROM resources WHERE environment = ?1 AND id = ?2")
            .bind(environment)
            .bind(id as i64)
            .execute(&mut *transaction)
            .await?
            .rows_affected();
        if removed == 0 {
            return Err(AppError::BadRequest(RESOURCE_NOT_FOUND));
        }
        Self::mark_pending(&mut transaction, environment).await?;
        transaction.commit().await?;
        Ok(())
    }

    async fn write_config(
        executor: &mut sqlx::SqliteConnection,
        environment: &str,
        config: &AgentConfig,
    ) -> Result<(), AppError> {
        sqlx::query("DELETE FROM config_items WHERE environment = ?1")
            .bind(environment)
            .execute(&mut *executor)
            .await?;
        for (group, items) in [
            ("provider", &config.providers),
            ("skill", &config.skills),
            ("rule", &config.rules),
            ("context", &config.context),
        ] {
            for item in items {
                sqlx::query(
                    "INSERT INTO config_items (environment, group_name, name, value, secret) VALUES (?1, ?2, ?3, ?4, ?5)",
                )
                .bind(environment)
                .bind(group)
                .bind(&item.name)
                .bind(&item.value)
                .bind(item.secret)
                .execute(&mut *executor)
                .await?;
            }
        }
        Ok(())
    }

    /// A resource or config change makes the environment stale until the nodes
    /// confirm a sync, so every write marks it through this one statement.
    async fn mark_pending(
        executor: &mut sqlx::SqliteConnection,
        environment: &str,
    ) -> Result<(), AppError> {
        sqlx::query(&format!(
            "UPDATE environments SET sync_status = '{SYNC_PENDING}' WHERE name = ?1"
        ))
        .bind(environment)
        .execute(&mut *executor)
        .await?;
        Ok(())
    }

    /// Replaces the whole stored configuration in one transaction and marks
    /// the environment as needing a sync, then returns the reloaded view.
    async fn replace_config(
        &self,
        environment: &str,
        config: &AgentConfig,
    ) -> Result<Environment, AppError> {
        let mut transaction = self.pool.begin().await?;
        Self::write_config(&mut transaction, environment, config).await?;
        sqlx::query("UPDATE environments SET config_version = config_version + 1 WHERE name = ?1")
            .bind(environment)
            .execute(&mut *transaction)
            .await?;
        Self::mark_pending(&mut transaction, environment).await?;
        transaction.commit().await?;
        Self::load(&self.pool, environment).await
    }

    pub async fn update_config(
        &self,
        environment: &str,
        config: AgentConfig,
    ) -> Result<Environment, AppError> {
        if !Self::exists(&self.pool, environment).await? {
            return Err(AppError::BadRequest(ENVIRONMENT_NOT_FOUND));
        }
        self.replace_config(environment, &config).await
    }

    pub async fn copy_config(
        &self,
        environment: &str,
        source: String,
    ) -> Result<Environment, AppError> {
        if !Self::exists(&self.pool, &source).await? {
            return Err(AppError::BadRequest("source environment not found"));
        }
        if !Self::exists(&self.pool, environment).await? {
            return Err(AppError::BadRequest(ENVIRONMENT_NOT_FOUND));
        }
        let config = Self::load_config(&self.pool, &source).await?;
        // Same policy as the environment snapshot copy: secret values stay in
        // the environment they were entered for.
        let has_secret = config
            .providers
            .iter()
            .chain(&config.skills)
            .chain(&config.rules)
            .chain(&config.context)
            .any(|item| item.secret);
        if has_secret {
            return Err(AppError::BadRequest("secret values are not copied"));
        }
        self.replace_config(environment, &config).await
    }

    /// Queue the environment configuration for every joined node, online or
    /// not: an offline node picks its command up when it reconnects, and
    /// skipping it would leave that machine on stale configuration. The status
    /// stays `已下发` until a node reports back that it applied it, so the page
    /// never claims a sync that did not happen.
    pub async fn sync(&self, environment: &str) -> Result<Environment, AppError> {
        if !Self::exists(&self.pool, environment).await? {
            return Err(AppError::BadRequest(ENVIRONMENT_NOT_FOUND));
        }
        let current = Self::load(&self.pool, environment).await?;
        let nodes = Self::node_names(&self.pool, environment).await?;
        if nodes.is_empty() {
            return Err(AppError::BadRequest(
                "no connected node to deliver the configuration to",
            ));
        }
        let mut transaction = self.pool.begin().await?;
        // A new sync round supersedes every unfinished command from the
        // previous round (including delivered-but-unreported ones), so a lost
        // node report cannot keep the environment out of `已同步` forever.
        sqlx::query(
            &format!("UPDATE node_commands SET status = '{COMMAND_SUPERSEDED}', updated_at = ?1 WHERE kind = ?2 AND status IN ('{COMMAND_PENDING}', '{COMMAND_DELIVERED}', '{COMMAND_FAILED}') AND json_extract(payload, '$.environment') = ?3"),
        )
        .bind(crate::auth::unix_seconds())
        .bind(COMMAND_CONFIG_SYNC)
        .bind(environment)
        .execute(&mut *transaction)
        .await?;
        for node in &nodes {
            let payload = serde_json::json!({
                "environment": current.name,
                "config_version": current.config_version,
                "config": current.config,
            });
            crate::commands::enqueue_command(
                &mut transaction,
                node,
                COMMAND_CONFIG_SYNC,
                &payload.to_string(),
            )
            .await?;
        }
        sqlx::query(&format!(
            "UPDATE environments SET sync_status = '{SYNC_QUEUED}' WHERE name = ?1"
        ))
        .bind(environment)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Self::load(&self.pool, environment).await
    }
}

pub async fn list(
    State(state): State<EnvironmentState>,
) -> Result<Json<Vec<Environment>>, AppError> {
    Ok(Json(state.list().await?))
}

pub async fn create(
    State(state): State<EnvironmentState>,
    Json(request): Json<EnvironmentCreateRequest>,
) -> Result<Json<Environment>, AppError> {
    Ok(Json(state.create(request).await?))
}

pub async fn rename(
    State(state): State<EnvironmentState>,
    axum::extract::Path(name): axum::extract::Path<String>,
    Json(request): Json<EnvironmentRenameRequest>,
) -> Result<Json<Environment>, AppError> {
    Ok(Json(state.rename(&name, request.name).await?))
}

pub async fn copy(
    State(state): State<EnvironmentState>,
    axum::extract::Path(name): axum::extract::Path<String>,
    Json(request): Json<EnvironmentCopyRequest>,
) -> Result<Json<Environment>, AppError> {
    Ok(Json(state.copy(&name, request.name).await?))
}

pub async fn add_resource(
    State(state): State<EnvironmentState>,
    axum::extract::Path(name): axum::extract::Path<String>,
    Json(request): Json<ResourceRequest>,
) -> Result<Json<Resource>, AppError> {
    Ok(Json(state.add_resource(&name, request).await?))
}

pub async fn update_resource(
    State(state): State<EnvironmentState>,
    axum::extract::Path((name, id)): axum::extract::Path<(String, u64)>,
    Json(request): Json<ResourceRequest>,
) -> Result<Json<Resource>, AppError> {
    Ok(Json(state.update_resource(&name, id, request).await?))
}

pub async fn delete(
    State(state): State<EnvironmentState>,
    axum::extract::Path(name): axum::extract::Path<String>,
) -> Result<Json<crate::api::OkResponse>, AppError> {
    state.delete(&name).await?;
    Ok(Json(crate::api::OkResponse { ok: true }))
}

pub async fn remove_resource(
    State(state): State<EnvironmentState>,
    axum::extract::Path((name, id)): axum::extract::Path<(String, u64)>,
) -> Result<Json<crate::api::OkResponse>, AppError> {
    state.remove_resource(&name, id).await?;
    Ok(Json(crate::api::OkResponse { ok: true }))
}

pub async fn grant_resource(
    State(state): State<EnvironmentState>,
    axum::extract::Path((name, id)): axum::extract::Path<(String, u64)>,
    Json(request): Json<ResourceGrantRequest>,
) -> Result<Json<Resource>, AppError> {
    Ok(Json(
        state.grant_resource(&name, id, &request.task_id).await?,
    ))
}

pub async fn resource_access(
    State(state): State<EnvironmentState>,
    axum::extract::Path((name, id)): axum::extract::Path<(String, u64)>,
    axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>,
) -> Result<Json<serde_json::Value>, AppError> {
    let task_id = query.get("task").map(String::as_str).unwrap_or("");
    let allowed = state.resource_access(&name, id, task_id).await?;
    Ok(Json(serde_json::json!({ "allowed": allowed })))
}

pub async fn update_config(
    State(state): State<EnvironmentState>,
    axum::extract::Path(name): axum::extract::Path<String>,
    Json(request): Json<AgentConfig>,
) -> Result<Json<Environment>, AppError> {
    Ok(Json(state.update_config(&name, request).await?))
}

pub async fn copy_config(
    State(state): State<EnvironmentState>,
    axum::extract::Path(name): axum::extract::Path<String>,
    Json(request): Json<ConfigCopyRequest>,
) -> Result<Json<Environment>, AppError> {
    Ok(Json(state.copy_config(&name, request.source).await?))
}

pub async fn sync(
    State(state): State<EnvironmentState>,
    axum::extract::Path(name): axum::extract::Path<String>,
) -> Result<Json<Environment>, AppError> {
    Ok(Json(state.sync(&name).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn state() -> EnvironmentState {
        EnvironmentState::from_pool(crate::db::open_in_memory().await.unwrap())
    }

    fn create_request(name: &str) -> EnvironmentCreateRequest {
        EnvironmentCreateRequest {
            name: name.to_string(),
            purpose: String::new(),
            admission: "一次性令牌".to_string(),
        }
    }

    fn request() -> ResourceRequest {
        ResourceRequest {
            name: "staging-mysql".to_string(),
            address: "mysql://db".to_string(),
            mcp: true,
            mode: "只读".to_string(),
            fd_sensitive: false,
            fd_task_grants: String::new(),
            fd_kind: "MySQL".to_string(),
            fd_username: "reader".to_string(),
            fd_credential_ref: "env:MYSQL_PASSWORD".to_string(),
        }
    }

    #[tokio::test]
    async fn environment_crud_and_snapshot_copy_keep_boundaries() {
        let state = state().await;
        let created = state
            .create(EnvironmentCreateRequest {
                name: "主环境".to_string(),
                purpose: "团队日常开发".to_string(),
                admission: "手动批准".to_string(),
            })
            .await
            .unwrap();
        assert_eq!(created.purpose, "团队日常开发");
        assert_eq!(created.admission, "手动批准");
        state.create(create_request("主环境")).await.unwrap_err();
        state.create(create_request("")).await.unwrap_err();
        let bad_admission = EnvironmentCreateRequest {
            admission: "谁都能进".to_string(),
            ..create_request("坏环境")
        };
        state.create(bad_admission).await.unwrap_err();
        let resource = state.add_resource("主环境", request()).await.unwrap();
        assert_eq!(resource.id, 1);
        assert!(!resource.fd_sensitive);
        assert_eq!(resource.fd_kind, "MySQL");
        assert_eq!(resource.fd_username, "reader");
        assert_eq!(resource.fd_credential_ref, "env:MYSQL_PASSWORD");
        assert!(state.resource_access("主环境", 1, "#42").await.unwrap());
        let sensitive = state
            .add_resource(
                "主环境",
                ResourceRequest {
                    fd_sensitive: true,
                    ..request()
                },
            )
            .await
            .unwrap();
        assert!(!state
            .resource_access("主环境", sensitive.id, "#42")
            .await
            .unwrap());
        let granted = state
            .grant_resource("主环境", sensitive.id, "#42")
            .await
            .unwrap();
        assert_eq!(granted.fd_task_grants, "#42");
        assert!(state
            .resource_access("主环境", sensitive.id, "#42")
            .await
            .unwrap());
        assert!(!state
            .resource_access("主环境", sensitive.id, "#43")
            .await
            .unwrap());
        let second = state
            .grant_resource("主环境", sensitive.id, "#43")
            .await
            .unwrap();
        assert_eq!(second.fd_task_grants, "#42,#43");
        assert!(state
            .resource_access("主环境", sensitive.id, "#42")
            .await
            .unwrap());
        assert!(state
            .resource_access("主环境", sensitive.id, "#43")
            .await
            .unwrap());
        assert!(!state
            .resource_access("主环境", sensitive.id, "#44")
            .await
            .unwrap());
        let deduped = state
            .grant_resource("主环境", sensitive.id, "#42")
            .await
            .unwrap();
        assert_eq!(deduped.fd_task_grants, "#42,#43");
        assert!(state
            .grant_resource("主环境", sensitive.id, "#45,#46")
            .await
            .is_err());
        assert!(state.grant_resource("主环境", 999, "#42").await.is_err());
        assert!(state
            .grant_resource("主环境", sensitive.id, "")
            .await
            .is_err());
        // Granting applies the same task-id rule as the grant list on update,
        // so an over-long id is rejected here instead of being stored and then
        // failing the next update of the same resource.
        assert!(state
            .grant_resource("主环境", sensitive.id, &"x".repeat(129))
            .await
            .is_err());
        assert!(state.resource_access("主环境", 999, "#42").await.is_err());
        // A malformed task id in the free-form query string matches nothing.
        assert!(!state
            .resource_access("主环境", sensitive.id, &"x".repeat(129))
            .await
            .unwrap());
        let error = state
            .add_resource(
                "主环境",
                ResourceRequest {
                    name: String::new(),
                    ..request()
                },
            )
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "resource name is required");
        state
            .add_resource(
                "主环境",
                ResourceRequest {
                    mode: "危险".to_string(),
                    ..request()
                },
            )
            .await
            .unwrap_err();
        state.add_resource("缺失", request()).await.unwrap_err();
        let updated = state
            .update_resource(
                "主环境",
                resource.id,
                ResourceRequest {
                    name: "staging-mysql-2".to_string(),
                    ..request()
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.name, "staging-mysql-2");
        let stored: Resource = state
            .list()
            .await
            .unwrap()
            .into_iter()
            .flat_map(|environment| environment.resources)
            .find(|item| item.id == resource.id)
            .unwrap();
        assert_eq!(stored.fd_kind, "MySQL");
        assert_eq!(stored.fd_username, "reader");
        assert_eq!(stored.fd_credential_ref, "env:MYSQL_PASSWORD");
        state
            .update_resource("主环境", 999, request())
            .await
            .unwrap_err();
        let copy = state.copy("主环境", "复制环境".to_string()).await.unwrap();
        assert_eq!(copy.resources.len(), 2);
        assert!(copy.nodes.is_empty());
        assert!(copy.agents.is_empty());
        assert_eq!(copy.config_version, 1);
        assert_eq!(copy.sync_status, "待同步");
        assert_eq!(copy.purpose, "团队日常开发");
        assert_eq!(copy.admission, "手动批准");
        let copied_first = copy
            .resources
            .iter()
            .find(|item| item.id == resource.id)
            .unwrap();
        assert_eq!(copied_first.fd_kind, "MySQL");
        assert_eq!(copied_first.fd_username, "reader");
        assert_eq!(copied_first.fd_credential_ref, "env:MYSQL_PASSWORD");
        let copied_sensitive = copy
            .resources
            .iter()
            .find(|item| item.id == sensitive.id)
            .unwrap();
        assert!(copied_sensitive.fd_sensitive);
        assert!(copied_sensitive.fd_task_grants.is_empty());
        state
            .copy("主环境", "复制环境".to_string())
            .await
            .unwrap_err();
        state.copy("缺失", "其它".to_string()).await.unwrap_err();
        state.copy("主环境", String::new()).await.unwrap_err();
        let renamed = state
            .rename("复制环境", "快照环境".to_string())
            .await
            .unwrap();
        assert_eq!(renamed.name, "快照环境");
        state.rename("缺失", "其它".to_string()).await.unwrap_err();
        state
            .rename("快照环境", "主环境".to_string())
            .await
            .unwrap_err();
        state.rename("快照环境", String::new()).await.unwrap_err();
        assert_eq!(state.list().await.unwrap().len(), 2);
        sqlx::query("UPDATE environments SET sync_status = '已同步' WHERE name = '主环境'")
            .execute(&state.pool)
            .await
            .unwrap();
        state.remove_resource("主环境", resource.id).await.unwrap();
        assert!(matches!(
            state
                .remove_resource("主环境", resource.id)
                .await
                .unwrap_err(),
            AppError::BadRequest(RESOURCE_NOT_FOUND)
        ));
        assert!(matches!(
            state.remove_resource("缺失", 1).await.unwrap_err(),
            AppError::BadRequest(ENVIRONMENT_NOT_FOUND)
        ));
        let main = state
            .list()
            .await
            .unwrap()
            .into_iter()
            .find(|environment| environment.name == "主环境")
            .unwrap();
        assert_eq!(main.sync_status, "待同步");
        assert!(!main.resources.iter().any(|item| item.id == resource.id));
    }

    #[tokio::test]
    async fn config_copy_and_sync_update_visible_state() {
        let state = state().await;
        state.create(create_request("源")).await.unwrap();
        state.create(create_request("目标")).await.unwrap();
        let item = |name: &str| ConfigItem {
            name: name.to_string(),
            value: "value".to_string(),
            secret: false,
        };
        let config = AgentConfig {
            providers: vec![item("openai")],
            skills: vec![item("review")],
            rules: vec![item("style")],
            context: vec![item("repo")],
        };
        let updated = state.update_config("源", config.clone()).await.unwrap();
        assert_eq!(updated.config, config);
        assert_eq!(updated.config_version, 2);
        state
            .update_config("缺失", config.clone())
            .await
            .unwrap_err();
        let copied = state.copy_config("目标", "源".to_string()).await.unwrap();
        assert_eq!(copied.config, config);
        assert_eq!(copied.config_version, 2);
        state
            .copy_config("缺失", "源".to_string())
            .await
            .unwrap_err();
        state
            .copy_config("目标", "缺失".to_string())
            .await
            .unwrap_err();
        assert!(state.sync("目标").await.is_err());
        sqlx::query(
            "INSERT INTO nodes (fingerprint, name, last_seen, environment, agents) VALUES ('fp', 'devbox', 1, '目标', '[{\"id\":\"claude\",\"name\":\"Claude\",\"status\":\"能用\",\"fd_node\":\"devbox\"}]'), ('fp2', 'laptop', 1, '目标', '[{\"id\":\"claude\",\"name\":\"Claude\",\"status\":\"能用\",\"fd_node\":\"laptop\"},{\"id\":\"goose\",\"name\":\"Goose\",\"status\":\"能用\",\"fd_node\":\"laptop\"}]')",
        )
        .execute(&state.pool)
        .await
        .unwrap();
        let synced = state.sync("目标").await.unwrap();
        assert_eq!(synced.sync_status, "已下发");
        assert_eq!(
            synced.nodes,
            vec!["devbox".to_string(), "laptop".to_string()]
        );
        assert_eq!(
            synced.agents,
            vec!["Claude".to_string(), "Goose".to_string()]
        );
        sqlx::query("UPDATE nodes SET agents = 'broken' WHERE fingerprint = 'fp'")
            .execute(&state.pool)
            .await
            .unwrap();
        assert!(state.list().await.is_err());
        sqlx::query("UPDATE nodes SET agents = '[]'")
            .execute(&state.pool)
            .await
            .unwrap();
        let command: (String, String, String) = sqlx::query_as(
            "SELECT node_name, kind, payload FROM node_commands ORDER BY id LIMIT 1",
        )
        .fetch_one(&state.pool)
        .await
        .unwrap();
        assert_eq!(command.0, "devbox");
        assert_eq!(command.1, "配置同步");
        assert!(command.2.contains("\"environment\":\"目标\""));
        assert!(matches!(
            state.sync("缺失").await.unwrap_err(),
            AppError::BadRequest(ENVIRONMENT_NOT_FOUND)
        ));
        sqlx::query("UPDATE node_commands SET status = '失败' WHERE id = 1")
            .execute(&state.pool)
            .await
            .unwrap();
        assert_eq!(state.sync("目标").await.unwrap().sync_status, "已下发");
        let statuses: Vec<String> =
            sqlx::query_scalar("SELECT status FROM node_commands ORDER BY id")
                .fetch_all(&state.pool)
                .await
                .unwrap();
        // One command per connected node each round: the failed first round is
        // superseded and the second round is pending for both nodes.
        assert_eq!(statuses, vec!["已取代", "已取代", "待下发", "待下发"]);
        // Both nodes were seeded with an ancient last_seen, so they project as
        // offline, yet each still gets a command: it is delivered when the
        // node reconnects instead of leaving that machine on stale config.
        let offline: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM nodes WHERE last_seen < ?1")
            .bind(crate::auth::unix_seconds() - 30)
            .fetch_one(&state.pool)
            .await
            .unwrap();
        assert_eq!(offline, 2);

        // A rename follows the queued commands, so a late report still lands.
        // Nodes belong to one environment, so move them to the source first.
        sqlx::query("UPDATE nodes SET environment = '源'")
            .execute(&state.pool)
            .await
            .unwrap();
        state.sync("源").await.unwrap();
        state.rename("源", "源改名".to_string()).await.unwrap();
        let renamed_payloads: Vec<String> = sqlx::query_scalar(
            "SELECT json_extract(payload, '$.environment') FROM node_commands WHERE status = '待下发' AND json_extract(payload, '$.environment') = '源改名'",
        )
        .fetch_all(&state.pool)
        .await
        .unwrap();
        assert_eq!(renamed_payloads.len(), 2);

        // Syncing another environment must not supersede this one's commands.
        let before: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(id), 0) FROM node_commands")
            .fetch_one(&state.pool)
            .await
            .unwrap();
        state.sync("源改名").await.unwrap();
        let envs: Vec<(String, String)> = sqlx::query_as(
            "SELECT json_extract(payload, '$.environment'), status FROM node_commands WHERE id > ?1 ORDER BY id",
        )
        .bind(before)
        .fetch_all(&state.pool)
        .await
        .unwrap();
        assert_eq!(envs[0].0, "源改名");
        assert_eq!(envs[1].0, "源改名");
        let target_statuses: Vec<String> = sqlx::query_scalar(
            "SELECT status FROM node_commands WHERE json_extract(payload, '$.environment') = '目标'",
        )
        .fetch_all(&state.pool)
        .await
        .unwrap();
        assert_eq!(
            target_statuses,
            vec!["已取代", "已取代", "待下发", "待下发"]
        );

        sqlx::query(
            "INSERT INTO config_items (environment, group_name, name, value, secret) VALUES ('目标', 'mystery', 'x', 'y', 0)",
        )
        .execute(&state.pool)
        .await
        .unwrap();
        assert!(state.list().await.is_err());
    }

    #[tokio::test]
    async fn resource_requests_default_mode_and_reject_bad_grants() {
        let parsed: ResourceRequest =
            serde_json::from_str(r#"{"name":"db","address":"mysql://db"}"#).unwrap();
        assert_eq!(parsed.mode, "只读");
        let state = state().await;
        state.create(create_request("主环境")).await.unwrap();
        assert!(state
            .add_resource(
                "主环境",
                ResourceRequest {
                    fd_task_grants: "x".repeat(129),
                    ..request()
                },
            )
            .await
            .is_err());
        assert!(state
            .add_resource(
                "主环境",
                ResourceRequest {
                    fd_task_grants: "#42,#42".to_string(),
                    ..request()
                },
            )
            .await
            .is_err());
    }

    #[tokio::test]
    async fn grants_are_normalized_and_not_copied_with_snapshots() {
        let state = state().await;
        state.create(create_request("主环境")).await.unwrap();
        state
            .add_resource(
                "主环境",
                ResourceRequest {
                    fd_task_grants: " #42 , #43 ".to_string(),
                    ..request()
                },
            )
            .await
            .unwrap();
        let resource = state
            .add_resource(
                "主环境",
                ResourceRequest {
                    fd_sensitive: true,
                    fd_task_grants: "#42".to_string(),
                    ..request()
                },
            )
            .await
            .unwrap();
        assert_eq!(resource.fd_task_grants, "#42");
        state
            .add_resource(
                "主环境",
                ResourceRequest {
                    fd_task_grants: "#42,#42".to_string(),
                    ..request()
                },
            )
            .await
            .unwrap_err();
        state
            .update_resource(
                "主环境",
                resource.id,
                ResourceRequest {
                    fd_sensitive: true,
                    fd_task_grants: "#42,#42".to_string(),
                    ..request()
                },
            )
            .await
            .unwrap_err();
        let updated = state
            .update_resource(
                "主环境",
                resource.id,
                ResourceRequest {
                    fd_sensitive: true,
                    fd_task_grants: "#43".to_string(),
                    ..request()
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.fd_task_grants, "#43");
        let copy = state.copy("主环境", "复制环境".to_string()).await.unwrap();
        assert!(copy
            .resources
            .iter()
            .all(|resource| resource.fd_task_grants.is_empty()));
    }

    #[tokio::test]
    async fn rename_moves_bound_projects() {
        let state = state().await;
        state.create(create_request("主环境")).await.unwrap();
        sqlx::query(
            "INSERT INTO projects (name, environment, archived) VALUES ('Demo', '主环境', 0)",
        )
        .execute(&state.pool)
        .await
        .unwrap();
        state.rename("主环境", "新环境".to_string()).await.unwrap();
        let environment: String =
            sqlx::query_scalar("SELECT environment FROM projects WHERE name = 'Demo'")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(environment, "新环境");
    }

    #[tokio::test]
    async fn secret_config_blocks_environment_copy() {
        let state = state().await;
        state.create(create_request("源")).await.unwrap();
        state.create(create_request("目标")).await.unwrap();
        let config = AgentConfig {
            providers: vec![ConfigItem {
                name: "secret".to_string(),
                value: "do-not-copy".to_string(),
                secret: true,
            }],
            skills: Vec::new(),
            rules: Vec::new(),
            context: Vec::new(),
        };
        state.update_config("源", config).await.unwrap();
        state.copy("源", "复制".to_string()).await.unwrap_err();
        assert!(matches!(
            state
                .copy_config("目标", "源".to_string())
                .await
                .unwrap_err(),
            AppError::BadRequest("secret values are not copied")
        ));
    }

    #[tokio::test]
    async fn delete_removes_resources_and_config_only_when_unused() {
        let state = state().await;
        state.create(create_request("主环境")).await.unwrap();
        let resource = state.add_resource("主环境", request()).await.unwrap();
        state
            .update_config(
                "主环境",
                AgentConfig {
                    providers: vec![ConfigItem {
                        name: "p".to_string(),
                        value: "v".to_string(),
                        secret: false,
                    }],
                    skills: Vec::new(),
                    rules: Vec::new(),
                    context: Vec::new(),
                },
            )
            .await
            .unwrap();
        sqlx::query("INSERT INTO projects (name, environment) VALUES ('demo', '主环境')")
            .execute(&state.pool)
            .await
            .unwrap();
        let blocked = state.delete("主环境").await.unwrap_err();
        assert!(matches!(blocked, AppError::BadRequest(_)));
        sqlx::query("DELETE FROM projects")
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO nodes (fingerprint, name, last_seen, environment, agents) VALUES ('fp-1', 'devbox', 1, '主环境', '[]'), ('fp-2', 'laptop', 1, '别的环境', '[]')",
        )
        .execute(&state.pool)
        .await
        .unwrap();
        for node in ["devbox", "laptop"] {
            let mut connection = state.pool.acquire().await.unwrap();
            crate::commands::enqueue_command(&mut connection, node, "sync", "{}")
                .await
                .unwrap();
        }
        state.delete("主环境").await.unwrap();
        let queued: Vec<String> =
            sqlx::query_scalar("SELECT node_name FROM node_commands ORDER BY id")
                .fetch_all(&state.pool)
                .await
                .unwrap();
        assert_eq!(queued, vec!["laptop".to_string()]);
        assert!(state.list().await.unwrap().is_empty());
        let resources: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM resources WHERE environment = ?1")
                .bind("主环境")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(resources, 0, "resource {} should be gone", resource.id);
        let config: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM config_items WHERE environment = ?1")
                .bind("主环境")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(config, 0);
        assert!(state.delete("主环境").await.is_err());
    }
}
