use crate::api::AppError;
use crate::crypto::{credential_hint, CredentialCipher};
use axum::extract::State;
use axum::Json;
use serde::{Deserialize, Serialize};
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, SqlitePool};
use std::collections::BTreeMap;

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
pub(crate) const RESOURCE_NOT_AVAILABLE: &str = "resource is not available in this environment";
const ENVIRONMENT_ALREADY_EXISTS: &str = "environment already exists";

/// The columns every `Resource` read returns, in the order `resource_from_row`
/// expects. Keeping one list means a new field cannot be silently dropped from
/// only some of the queries.
pub(crate) const RESOURCE_COLUMNS: &str =
    "id, environment, name, address, mcp, mode, fd_sensitive, fd_session_grants, fd_kind, fd_username, fd_credential_hint, fd_config, fd_node";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Resource {
    pub id: u64,
    /// Empty means global (available in every environment); otherwise the
    /// environment that owns the resource.
    pub environment: String,
    pub name: String,
    pub address: String,
    pub mcp: bool,
    pub mode: String,
    pub fd_sensitive: bool,
    pub fd_session_grants: String,
    pub fd_kind: String,
    pub fd_username: String,
    pub fd_credential_hint: String,
    #[serde(default = "default_config")]
    pub fd_config: serde_json::Value,
    #[serde(default)]
    pub fd_node: String,
}

/// One candidate resource on the environment page, with the current
/// enable/disable state. Missing exclusion rows mean enabled, so a newly
/// registered global resource is available everywhere by default.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AvailableResource {
    pub resource: Resource,
    pub enabled: bool,
}

/// Safe projection for opening a resource workbench: the Hub decrypts the
/// stored credential for its own access path, but only tells the page whether
/// a credential is ready and the masked hint. Plaintext never leaves the Hub.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct WorkbenchAccess {
    pub fd_username: String,
    pub fd_credential_hint: String,
    pub fd_credential_ready: bool,
    pub fd_kind: String,
    pub fd_config: serde_json::Value,
    pub fd_node: String,
    pub fd_node_online: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Environment {
    pub name: String,
    pub purpose: String,
    pub admission: String,
    /// Effective resources for sessions and the workbench (global + owned,
    /// minus explicit exclusions).
    pub resources: Vec<Resource>,
    /// Every candidate resource (global + owned) with its enabled flag for
    /// the environment settings page.
    pub available_resources: Vec<AvailableResource>,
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
pub struct EnvironmentRenameRequest {
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ResourceRequest {
    #[serde(default)]
    pub environment: String,
    pub name: String,
    pub address: String,
    #[serde(default)]
    pub mcp: bool,
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default)]
    pub fd_sensitive: bool,
    #[serde(default)]
    pub fd_session_grants: String,
    #[serde(default)]
    pub fd_kind: String,
    #[serde(default)]
    pub fd_username: String,
    #[serde(default)]
    pub fd_credential_ref: String,
    #[serde(default = "default_config")]
    pub fd_config: serde_json::Value,
    #[serde(default)]
    pub fd_node: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AvailableResourcesRequest {
    pub resource_ids: Vec<u64>,
}

fn default_config() -> serde_json::Value {
    serde_json::json!({})
}

fn default_mode() -> String {
    MODE_READ_ONLY.to_string()
}

/// Builds a `Resource` from a row selecting `RESOURCE_COLUMNS`. Every read of a
/// resource goes through here so a new field is added in one place.
fn resource_from_row(row: &SqliteRow) -> Resource {
    Resource {
        id: row.get::<i64, _>(0) as u64,
        environment: row.get(1),
        name: row.get(2),
        address: row.get(3),
        mcp: row.get::<i64, _>(4) != 0,
        mode: row.get(5),
        fd_sensitive: row.get::<i64, _>(6) == 1,
        fd_session_grants: row.get(7),
        fd_kind: row.get(8),
        fd_username: row.get(9),
        fd_credential_hint: row.get(10),
        fd_config: serde_json::from_str(&row.get::<String, _>(11))
            .unwrap_or_else(|_| default_config()),
        fd_node: row.get(12),
    }
}

/// The nodes and agent names per environment, keyed by environment name. Both
/// part of each pair are ordered lists ready for the environment projection.
type Fleets = BTreeMap<String, (Vec<String>, Vec<String>)>;

/// Validates the resource kind and normalizes the SQL dialect. Keeping one
/// canonical kind is what makes the workbench panels and node connectors agree
/// on the same value.
pub(crate) fn normalize_resource_kind(
    kind: &str,
    config: &mut serde_json::Value,
) -> Result<String, AppError> {
    let mut object = match config {
        serde_json::Value::Object(map) => map.clone(),
        serde_json::Value::Null => serde_json::Map::new(),
        _ => {
            return Err(AppError::InvalidRequest(
                "fd_config must be a JSON object".to_string(),
            ))
        }
    };
    let trimmed = kind.trim();
    let normalized = match trimmed {
        "" | "SQL" => protocol::RESOURCE_KIND_SQL,
        "SSH" => protocol::RESOURCE_KIND_SSH,
        "SFTP" => protocol::RESOURCE_KIND_SFTP,
        "S3" => protocol::RESOURCE_KIND_S3,
        "REDIS" => protocol::RESOURCE_KIND_REDIS,
        other => {
            return Err(AppError::InvalidRequest(format!(
                "unsupported resource kind: {other}"
            )))
        }
    };
    if normalized == protocol::RESOURCE_KIND_SQL {
        let dialect = object
            .get("dialect")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim()
            .to_lowercase();
        let dialect = match dialect.as_str() {
            "" => "auto",
            "auto" | "mysql" | "mariadb" | "postgres" | "sqlite" | "clickhouse" | "mssql" => {
                dialect.as_str()
            }
            "postgresql" => "postgres",
            other => {
                return Err(AppError::InvalidRequest(format!(
                    "unsupported SQL dialect: {other}"
                )))
            }
        };
        object.insert(
            "dialect".to_string(),
            serde_json::Value::String(dialect.to_string()),
        );
    }
    *config = serde_json::Value::Object(object);
    Ok(normalized.to_string())
}

fn validate_resource_fields(
    kind: &str,
    address: &str,
    config: &serde_json::Value,
) -> Result<(), AppError> {
    let dialect = config
        .get("dialect")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let has_sqlite_path = !config
        .get("path")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .trim()
        .is_empty()
        || !config
            .get("database")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim()
            .is_empty();
    if address.trim().is_empty()
        && !(kind == protocol::RESOURCE_KIND_SQL && dialect == "sqlite" && has_sqlite_path)
    {
        return Err(AppError::InvalidRequest(
            "resource address is required".to_string(),
        ));
    }
    if kind == protocol::RESOURCE_KIND_SQL && dialect == "sqlite" && !has_sqlite_path {
        return Err(AppError::InvalidRequest(
            "SQLite requires a path".to_string(),
        ));
    }
    if kind == protocol::RESOURCE_KIND_S3
        && config
            .get("bucket")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim()
            .is_empty()
    {
        return Err(AppError::InvalidRequest("S3 requires a bucket".to_string()));
    }
    Ok(())
}

#[derive(Clone)]
pub struct EnvironmentState {
    pool: SqlitePool,
    cipher: Option<CredentialCipher>,
}

impl EnvironmentState {
    pub fn from_pool(pool: SqlitePool) -> Self {
        Self { pool, cipher: None }
    }

    pub fn with_cipher(mut self, cipher: CredentialCipher) -> Self {
        self.cipher = Some(cipher);
        self
    }

    fn cipher(&self) -> Result<&CredentialCipher, AppError> {
        self.cipher
            .as_ref()
            .ok_or_else(|| crate::api::internal_error("credential encryption is not configured"))
    }

    fn seal_credential(&self, input: &str) -> Result<(String, String), AppError> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Ok((String::new(), String::new()));
        }
        let cipher = self.cipher()?;
        Ok((cipher.encrypt(trimmed)?, credential_hint(trimmed)))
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

    /// Effective resources for an environment: global resources plus those
    /// owned by the environment, minus explicit exclusions.
    async fn load_resources(pool: &SqlitePool, name: &str) -> Result<Vec<Resource>, AppError> {
        let rows = sqlx::query(&format!(
            "SELECT {RESOURCE_COLUMNS} FROM resources WHERE (environment = '' OR environment = ?1) AND NOT EXISTS (SELECT 1 FROM environment_resources er WHERE er.environment = ?1 AND er.resource_id = resources.id AND er.enabled = 0) ORDER BY id"
        ))
        .bind(name)
        .fetch_all(pool)
        .await?;
        Ok(rows.iter().map(resource_from_row).collect())
    }

    /// Candidate resources for an environment before exclusions are applied.
    async fn candidate_resources(pool: &SqlitePool, name: &str) -> Result<Vec<Resource>, AppError> {
        let rows = sqlx::query(&format!(
            "SELECT {RESOURCE_COLUMNS} FROM resources WHERE (environment = '' OR environment = ?1) ORDER BY id"
        ))
        .bind(name)
        .fetch_all(pool)
        .await?;
        Ok(rows.iter().map(resource_from_row).collect())
    }

    async fn disabled_ids(pool: &SqlitePool, name: &str) -> Result<Vec<u64>, AppError> {
        let rows: Vec<i64> = sqlx::query_scalar(
            "SELECT resource_id FROM environment_resources WHERE environment = ?1 AND enabled = 0",
        )
        .bind(name)
        .fetch_all(pool)
        .await?;
        Ok(rows.into_iter().map(|id| id.max(0) as u64).collect())
    }

    async fn is_candidate(pool: &SqlitePool, environment: &str, id: u64) -> Result<bool, AppError> {
        let found: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM resources WHERE id = ?1 AND (environment = '' OR environment = ?2)",
        )
        .bind(id as i64)
        .bind(environment)
        .fetch_optional(pool)
        .await?;
        Ok(found.is_some())
    }

    async fn is_disabled(pool: &SqlitePool, environment: &str, id: u64) -> Result<bool, AppError> {
        let found: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM environment_resources WHERE environment = ?1 AND resource_id = ?2 AND enabled = 0",
        )
        .bind(environment)
        .bind(id as i64)
        .fetch_optional(pool)
        .await?;
        Ok(found.is_some())
    }

    /// Rejects a resource that is unknown, owned by another environment, or
    /// explicitly disabled in this environment.
    async fn ensure_resource_available(&self, environment: &str, id: u64) -> Result<(), AppError> {
        if !Self::is_candidate(&self.pool, environment, id).await? {
            return Err(AppError::InvalidRequest(RESOURCE_NOT_FOUND.to_string()));
        }
        if Self::is_disabled(&self.pool, environment, id).await? {
            return Err(AppError::InvalidRequest(RESOURCE_NOT_AVAILABLE.to_string()));
        }
        Ok(())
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
            "SELECT name, next_resource_id, purpose, admission FROM environments WHERE name = ?1",
        )
        .bind(name)
        .fetch_one(pool)
        .await?;
        let disabled = Self::disabled_ids(pool, name).await?;
        let available_resources = Self::candidate_resources(pool, name)
            .await?
            .into_iter()
            .map(|resource| AvailableResource {
                enabled: !disabled.contains(&resource.id),
                resource,
            })
            .collect();
        Ok(Environment {
            name: row.get(0),
            next_resource_id: row.get::<i64, _>(1) as u64,
            purpose: row.get(2),
            admission: row.get(3),
            resources: Self::load_resources(pool, name).await?,
            available_resources,
            nodes,
            agents,
        })
    }

    /// Names are required, and the message names the thing the caller was
    /// creating so a resource error cannot read as an environment error.
    fn validate_name(name: &str, required: &'static str) -> Result<(), AppError> {
        if name.trim().is_empty() {
            return Err(AppError::InvalidRequest(required.to_string()));
        }
        Ok(())
    }

    fn validate_admission(admission: &str) -> Result<(), AppError> {
        if admission == ADMISSION_ONE_TIME_TOKEN || admission == ADMISSION_MANUAL_APPROVAL {
            return Ok(());
        }
        Err(AppError::InvalidRequest(
            "admission must be a one-time token or manual approval".to_string(),
        ))
    }

    fn validate_mode(mode: &str) -> Result<(), AppError> {
        if mode == MODE_READ_ONLY || mode == MODE_WRITABLE {
            return Ok(());
        }
        Err(AppError::InvalidRequest(
            "mode must be read-only or writable".to_string(),
        ))
    }

    /// Parse a stored or submitted grant list: comma-separated session ids with
    /// surrounding whitespace dropped and empty items ignored. Every place that
    /// reads grants goes through this so the semantics stay identical.
    pub(crate) fn grant_list(raw: &str) -> Vec<&str> {
        raw.split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .collect()
    }

    /// A session id is a non-empty token of at most 128 bytes without separators
    /// or control characters. Every path that accepts or checks one uses this
    /// rule so a grant stored by one endpoint cannot be rejected by another.
    fn valid_session_id(session_id: &str) -> Result<&str, AppError> {
        let session_id = session_id.trim();
        if session_id.is_empty()
            || session_id.len() > 128
            || session_id.contains(',')
            || session_id.contains(char::is_control)
        {
            return Err(AppError::InvalidRequest("invalid session id".to_string()));
        }
        Ok(session_id)
    }

    /// Grants are a comma-separated list of session ids. Normalize the list and
    /// reject duplicates so authorization state stays unambiguous.
    fn normalize_grants(raw: &str) -> Result<String, AppError> {
        let mut grants: Vec<&str> = Vec::new();
        for item in Self::grant_list(raw) {
            let item = Self::valid_session_id(item)?;
            if grants.contains(&item) {
                return Err(AppError::InvalidRequest(
                    "duplicate session id in grants".to_string(),
                ));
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
            return Err(AppError::InvalidRequest(
                ENVIRONMENT_ALREADY_EXISTS.to_string(),
            ));
        }
        sqlx::query(
            "INSERT INTO environments (name, next_resource_id, purpose, admission) VALUES (?1, 1, ?2, ?3)",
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
            return Err(AppError::InvalidRequest(ENVIRONMENT_NOT_FOUND.to_string()));
        }
        if to != from && Self::exists(&self.pool, &to).await? {
            return Err(AppError::InvalidRequest(
                ENVIRONMENT_ALREADY_EXISTS.to_string(),
            ));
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
        sqlx::query("UPDATE environment_resources SET environment = ?2 WHERE environment = ?1")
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
        sqlx::query("UPDATE approval_rules SET environment = ?2 WHERE environment = ?1")
            .bind(from)
            .bind(&to)
            .execute(&mut *transaction)
            .await?;
        sqlx::query("UPDATE admission_tokens SET environment = ?2 WHERE environment = ?1")
            .bind(from)
            .bind(&to)
            .execute(&mut *transaction)
            .await?;
        // Sessions and the default environment also name this environment;
        // leaving them on `from` would orphan them after the rename.
        sqlx::query("UPDATE chat_sessions SET environment = ?2 WHERE environment = ?1")
            .bind(from)
            .bind(&to)
            .execute(&mut *transaction)
            .await?;
        sqlx::query(
            "UPDATE settings SET value = ?2 WHERE key = 'default_environment' AND value = ?1",
        )
        .bind(from)
        .bind(&to)
        .execute(&mut *transaction)
        .await?;
        let rows: Vec<(String, String)> = sqlx::query_as("SELECT id, environments FROM projects")
            .fetch_all(&mut *transaction)
            .await?;
        for (id, raw) in rows {
            let mut envs: Vec<String> = serde_json::from_str(&raw).map_err(|error| {
                AppError::Internal(format!("invalid project environments: {error}"))
            })?;
            let mut changed = false;
            for item in &mut envs {
                if item == from {
                    *item = to.clone();
                    changed = true;
                }
            }
            if changed {
                let body = serde_json::Value::from(envs).to_string();
                sqlx::query("UPDATE projects SET environments = ?1 WHERE id = ?2")
                    .bind(body)
                    .bind(id)
                    .execute(&mut *transaction)
                    .await?;
            }
        }
        transaction.commit().await?;
        Self::load(&self.pool, &to).await
    }

    async fn validate_resource_node(&self, environment: &str, node: &str) -> Result<(), AppError> {
        if node.trim().is_empty() {
            return Ok(());
        }
        let known: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM nodes WHERE name = ?1 AND environment = ?2")
                .bind(node)
                .bind(environment)
                .fetch_optional(&self.pool)
                .await?;
        if known.is_none() {
            return Err(AppError::InvalidRequest(
                "bound node does not belong to the environment".to_string(),
            ));
        }
        Ok(())
    }

    /// A resource is either global (`environment` empty, no node binding) or
    /// belongs to an existing environment; a node binding must name a node of
    /// that environment.
    async fn validate_resource_scope(&self, environment: &str, node: &str) -> Result<(), AppError> {
        if environment.is_empty() {
            if !node.trim().is_empty() {
                return Err(AppError::InvalidRequest(
                    "global resources cannot bind a node".to_string(),
                ));
            }
            return Ok(());
        }
        if !Self::exists(&self.pool, environment).await? {
            return Err(AppError::InvalidRequest(ENVIRONMENT_NOT_FOUND.to_string()));
        }
        self.validate_resource_node(environment, node).await
    }

    pub async fn add_resource(&self, request: ResourceRequest) -> Result<Resource, AppError> {
        Self::validate_name(&request.name, RESOURCE_NAME_REQUIRED)?;
        Self::validate_mode(&request.mode)?;
        let fd_session_grants = Self::normalize_grants(&request.fd_session_grants)?;
        let environment = request.environment.trim().to_string();
        self.validate_resource_scope(&environment, &request.fd_node)
            .await?;
        let mut fd_config = request.fd_config.clone();
        let fd_kind = normalize_resource_kind(&request.fd_kind, &mut fd_config)?;
        validate_resource_fields(&fd_kind, &request.address, &fd_config)?;
        let fd_config_text =
            serde_json::to_string(&fd_config).map_err(crate::api::internal_error)?;
        let (credential_enc, credential_hint) = self.seal_credential(&request.fd_credential_ref)?;
        let row = sqlx::query(&format!(
            "INSERT INTO resources (environment, name, address, mcp, mode, fd_sensitive, fd_session_grants, fd_kind, fd_username, fd_credential_enc, fd_credential_hint, fd_config, fd_node) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13) RETURNING {RESOURCE_COLUMNS}",
        ))
        .bind(&environment)
        .bind(&request.name)
        .bind(&request.address)
        .bind(request.mcp)
        .bind(&request.mode)
        .bind(request.fd_sensitive)
        .bind(&fd_session_grants)
        .bind(&fd_kind)
        .bind(&request.fd_username)
        .bind(&credential_enc)
        .bind(&credential_hint)
        .bind(&fd_config_text)
        .bind(&request.fd_node)
        .fetch_one(&self.pool)
        .await?;
        Ok(resource_from_row(&row))
    }

    /// Lists resources optionally narrowed to one scope. An empty string
    /// selects global resources.
    pub async fn list_resources(
        &self,
        environment: Option<&str>,
    ) -> Result<Vec<Resource>, AppError> {
        let rows = sqlx::query(&format!(
            "SELECT {RESOURCE_COLUMNS} FROM resources ORDER BY environment, id",
        ))
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(resource_from_row)
            .filter(|resource| environment.is_none_or(|wanted| wanted == resource.environment))
            .collect())
    }

    /// Candidate resources of an environment with their enabled flags.
    pub async fn available_resources(
        &self,
        environment: &str,
    ) -> Result<Vec<AvailableResource>, AppError> {
        if !Self::exists(&self.pool, environment).await? {
            return Err(AppError::InvalidRequest(ENVIRONMENT_NOT_FOUND.to_string()));
        }
        let disabled = Self::disabled_ids(&self.pool, environment).await?;
        Ok(Self::candidate_resources(&self.pool, environment)
            .await?
            .into_iter()
            .map(|resource| AvailableResource {
                enabled: !disabled.contains(&resource.id),
                resource,
            })
            .collect())
    }

    /// Persists the environment page checklist. Every candidate missing from
    /// the list is stored as an explicit exclusion, so newly registered global
    /// resources stay enabled by default.
    pub async fn set_available_resources(
        &self,
        environment: &str,
        resource_ids: Vec<u64>,
    ) -> Result<Vec<AvailableResource>, AppError> {
        let candidates = self.available_resources(environment).await?;
        for id in &resource_ids {
            if !candidates.iter().any(|item| item.resource.id == *id) {
                return Err(AppError::InvalidRequest(RESOURCE_NOT_FOUND.to_string()));
            }
        }
        let mut transaction = self.pool.begin().await?;
        sqlx::query("DELETE FROM environment_resources WHERE environment = ?1")
            .bind(environment)
            .execute(&mut *transaction)
            .await?;
        for candidate in &candidates {
            sqlx::query(
                "INSERT INTO environment_resources (environment, resource_id, enabled) VALUES (?1, ?2, ?3)",
            )
            .bind(environment)
            .bind(candidate.resource.id as i64)
            .bind(resource_ids.contains(&candidate.resource.id))
            .execute(&mut *transaction)
            .await?;
        }
        transaction.commit().await?;
        self.available_resources(environment).await
    }

    pub async fn grant_resource(
        &self,
        environment: &str,
        id: u64,
        session_id: &str,
    ) -> Result<Resource, AppError> {
        let session_id = Self::valid_session_id(session_id)?;
        self.ensure_resource_available(environment, id).await?;
        let mut transaction = self.pool.begin().await?;
        let existing: String =
            sqlx::query_scalar("SELECT fd_session_grants FROM resources WHERE id = ?1")
                .bind(id as i64)
                .fetch_one(&mut *transaction)
                .await?;
        let mut grants: Vec<&str> = Self::grant_list(&existing);
        if !grants.contains(&session_id) {
            grants.push(session_id);
        }
        let row = sqlx::query(&format!(
            "UPDATE resources SET fd_session_grants = ?2 WHERE id = ?1 RETURNING {RESOURCE_COLUMNS}",
        ))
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
        session_id: &str,
    ) -> Result<bool, AppError> {
        // An id that could never be stored as a grant (empty, too long,
        // separators, control characters) matches nothing; it is not an error
        // because the query string is free-form input.
        let session_id = Self::valid_session_id(session_id).ok();
        self.ensure_resource_available(environment, id).await?;
        let row =
            sqlx::query("SELECT fd_sensitive, fd_session_grants FROM resources WHERE id = ?1")
                .bind(id as i64)
                .fetch_one(&self.pool)
                .await?;
        let sensitive: i64 = row.get(0);
        let grants: String = row.get(1);
        if sensitive == 1 {
            Ok(
                session_id
                    .is_some_and(|session_id| Self::grant_list(&grants).contains(&session_id)),
            )
        } else {
            Ok(true)
        }
    }

    /// Decrypts the stored credential for the workbench access path. The
    /// plaintext stays inside the Hub; callers only learn whether it is ready
    /// along with the username and masked hint.
    pub async fn workbench_access(
        &self,
        environment: &str,
        id: u64,
    ) -> Result<WorkbenchAccess, AppError> {
        self.ensure_resource_available(environment, id).await?;
        let row = sqlx::query(
            "SELECT fd_username, fd_credential_enc, fd_credential_hint, fd_kind, fd_config, fd_node FROM resources WHERE id = ?1",
        )
        .bind(id as i64)
        .fetch_one(&self.pool)
        .await?;
        let fd_username: String = row.get(0);
        let encrypted: String = row.get(1);
        let fd_credential_hint: String = row.get(2);
        let fd_kind: String = row.get(3);
        let fd_config: serde_json::Value =
            serde_json::from_str(&row.get::<String, _>(4)).unwrap_or_else(|_| default_config());
        let fd_node: String = row.get(5);
        let fd_node_online = if fd_node.is_empty() {
            false
        } else {
            let last_seen: Option<i64> = sqlx::query_scalar(
                "SELECT last_seen FROM nodes WHERE name = ?1 AND environment = ?2",
            )
            .bind(&fd_node)
            .bind(environment)
            .fetch_optional(&self.pool)
            .await?;
            last_seen.is_some_and(|seen| {
                let now = crate::auth::unix_seconds() as u64;
                now.saturating_sub(seen.max(0) as u64) < crate::runtime::OFFLINE_AFTER.as_secs()
            })
        };
        let fd_credential_ready = if encrypted.is_empty() {
            false
        } else {
            let decrypted = self.cipher()?.decrypt(&encrypted)?;
            !decrypted.trim().is_empty()
        };
        Ok(WorkbenchAccess {
            fd_username,
            fd_credential_hint,
            fd_credential_ready,
            fd_kind,
            fd_config,
            fd_node,
            fd_node_online,
        })
    }

    /// Returns the resource plus its decrypted credential for the Hub access
    /// path. The credential is sent only through the node tunnel and never
    /// serialized into a `Resource` or workbench projection.
    pub async fn workbench_resource(
        &self,
        environment: &str,
        id: u64,
    ) -> Result<(Resource, String), AppError> {
        self.ensure_resource_available(environment, id).await?;
        let row = sqlx::query(&format!(
            "SELECT {RESOURCE_COLUMNS}, fd_credential_enc FROM resources WHERE id = ?1",
        ))
        .bind(id as i64)
        .fetch_one(&self.pool)
        .await?;
        let resource = resource_from_row(&row);
        let encrypted: String = row.get(13);
        let credential = if encrypted.is_empty() {
            String::new()
        } else {
            self.cipher()?.decrypt(&encrypted)?
        };
        Ok((resource, credential))
    }

    pub async fn update_resource(
        &self,
        id: u64,
        request: ResourceRequest,
    ) -> Result<Resource, AppError> {
        Self::validate_name(&request.name, RESOURCE_NAME_REQUIRED)?;
        Self::validate_mode(&request.mode)?;
        let fd_session_grants = Self::normalize_grants(&request.fd_session_grants)?;
        let environment = request.environment.trim().to_string();
        self.validate_resource_scope(&environment, &request.fd_node)
            .await?;
        let mut fd_config = request.fd_config.clone();
        let fd_kind = normalize_resource_kind(&request.fd_kind, &mut fd_config)?;
        validate_resource_fields(&fd_kind, &request.address, &fd_config)?;
        let fd_config_text =
            serde_json::to_string(&fd_config).map_err(crate::api::internal_error)?;
        let mut transaction = self.pool.begin().await?;
        let existing = sqlx::query(
            "SELECT environment, fd_credential_enc, fd_credential_hint FROM resources WHERE id = ?1",
        )
        .bind(id as i64)
        .fetch_optional(&mut *transaction)
        .await?
        .ok_or(AppError::InvalidRequest(RESOURCE_NOT_FOUND.to_string()))?;
        let previous_environment: String = existing.get(0);
        let (credential_enc, credential_hint) = if request.fd_credential_ref.trim().is_empty() {
            (existing.get::<String, _>(1), existing.get::<String, _>(2))
        } else {
            self.seal_credential(&request.fd_credential_ref)?
        };
        let row = sqlx::query(&format!(
            "UPDATE resources SET environment = ?2, name = ?3, address = ?4, mcp = ?5, mode = ?6, fd_sensitive = ?7, fd_session_grants = ?8, fd_kind = ?9, fd_username = ?10, fd_credential_enc = ?11, fd_credential_hint = ?12, fd_config = ?13, fd_node = ?14 WHERE id = ?1 RETURNING {RESOURCE_COLUMNS}",
        ))
        .bind(id as i64)
        .bind(&environment)
        .bind(&request.name)
        .bind(&request.address)
        .bind(request.mcp)
        .bind(&request.mode)
        .bind(request.fd_sensitive)
        .bind(&fd_session_grants)
        .bind(&fd_kind)
        .bind(&request.fd_username)
        .bind(&credential_enc)
        .bind(&credential_hint)
        .bind(&fd_config_text)
        .bind(&request.fd_node)
        .fetch_optional(&mut *transaction)
        .await?
        .ok_or(AppError::InvalidRequest(RESOURCE_NOT_FOUND.to_string()))?;
        if previous_environment != environment {
            sqlx::query("DELETE FROM environment_resources WHERE resource_id = ?1")
                .bind(id as i64)
                .execute(&mut *transaction)
                .await?;
        }
        transaction.commit().await?;
        Ok(resource_from_row(&row))
    }

    /// Deletes an environment together with its resources, nodes and tokens.
    pub async fn delete(&self, environment: &str) -> Result<(), AppError> {
        if !Self::exists(&self.pool, environment).await? {
            return Err(AppError::InvalidRequest(ENVIRONMENT_NOT_FOUND.to_string()));
        }
        let mut transaction = self.pool.begin().await?;
        sqlx::query("DELETE FROM approval_rules WHERE environment = ?1")
            .bind(environment)
            .execute(&mut *transaction)
            .await?;
        sqlx::query("DELETE FROM environment_resources WHERE environment = ?1")
            .bind(environment)
            .execute(&mut *transaction)
            .await?;
        sqlx::query("DELETE FROM resources WHERE environment = ?1")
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
        // Sessions in a deleted environment cannot resolve their landing
        // environment any more; remove their events and permission requests
        // with them instead of leaving orphans behind.
        sqlx::query(
            "DELETE FROM session_events WHERE session_id IN (SELECT id FROM chat_sessions WHERE environment = ?1)",
        )
        .bind(environment)
        .execute(&mut *transaction)
        .await?;
        sqlx::query(
            "DELETE FROM permission_requests WHERE session_id IN (SELECT id FROM chat_sessions WHERE environment = ?1)",
        )
        .bind(environment)
        .execute(&mut *transaction)
        .await?;
        sqlx::query("DELETE FROM chat_sessions WHERE environment = ?1")
            .bind(environment)
            .execute(&mut *transaction)
            .await?;
        sqlx::query(
            "UPDATE settings SET value = '' WHERE key = 'default_environment' AND value = ?1",
        )
        .bind(environment)
        .execute(&mut *transaction)
        .await?;
        let rows: Vec<(String, String, String)> =
            sqlx::query_as("SELECT id, name, environments FROM projects")
                .fetch_all(&mut *transaction)
                .await?;
        for (id, name, raw) in rows {
            let mut envs: Vec<String> = serde_json::from_str(&raw).map_err(|error| {
                AppError::Internal(format!("invalid project environments: {error}"))
            })?;
            let before = envs.len();
            envs.retain(|item| item != environment);
            if envs.len() != before {
                if envs.is_empty() {
                    return Err(AppError::InvalidRequest(format!(
                        "请先为项目 {name} 绑定其它环境"
                    )));
                }
                let body = serde_json::Value::from(envs).to_string();
                sqlx::query("UPDATE projects SET environments = ?1 WHERE id = ?2")
                    .bind(body)
                    .bind(id)
                    .execute(&mut *transaction)
                    .await?;
            }
        }
        sqlx::query("DELETE FROM environments WHERE name = ?1")
            .bind(environment)
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        Ok(())
    }

    pub async fn remove_resource(&self, id: u64) -> Result<(), AppError> {
        let mut transaction = self.pool.begin().await?;
        sqlx::query("DELETE FROM environment_resources WHERE resource_id = ?1")
            .bind(id as i64)
            .execute(&mut *transaction)
            .await?;
        let removed = sqlx::query("DELETE FROM resources WHERE id = ?1")
            .bind(id as i64)
            .execute(&mut *transaction)
            .await?
            .rows_affected();
        if removed == 0 {
            return Err(AppError::InvalidRequest(RESOURCE_NOT_FOUND.to_string()));
        }
        transaction.commit().await?;
        Ok(())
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

pub async fn add_resource(
    State(state): State<EnvironmentState>,
    Json(request): Json<ResourceRequest>,
) -> Result<Json<Resource>, AppError> {
    Ok(Json(state.add_resource(request).await?))
}

pub async fn update_resource(
    State(state): State<EnvironmentState>,
    axum::extract::Path(id): axum::extract::Path<u64>,
    Json(request): Json<ResourceRequest>,
) -> Result<Json<Resource>, AppError> {
    Ok(Json(state.update_resource(id, request).await?))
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
    axum::extract::Path(id): axum::extract::Path<u64>,
) -> Result<Json<crate::api::OkResponse>, AppError> {
    state.remove_resource(id).await?;
    Ok(Json(crate::api::OkResponse { ok: true }))
}

pub async fn list_resources(
    State(state): State<EnvironmentState>,
    axum::extract::Query(query): axum::extract::Query<std::collections::BTreeMap<String, String>>,
) -> Result<Json<Vec<Resource>>, AppError> {
    let environment = query.get("environment").map(String::as_str);
    Ok(Json(state.list_resources(environment).await?))
}

pub async fn available_resources(
    State(state): State<EnvironmentState>,
    axum::extract::Path(name): axum::extract::Path<String>,
) -> Result<Json<Vec<AvailableResource>>, AppError> {
    Ok(Json(state.available_resources(&name).await?))
}

pub async fn set_available_resources(
    State(state): State<EnvironmentState>,
    axum::extract::Path(name): axum::extract::Path<String>,
    Json(request): Json<AvailableResourcesRequest>,
) -> Result<Json<Vec<AvailableResource>>, AppError> {
    Ok(Json(
        state
            .set_available_resources(&name, request.resource_ids)
            .await?,
    ))
}

pub async fn resource_access(
    State(state): State<EnvironmentState>,
    axum::extract::Path((name, id)): axum::extract::Path<(String, u64)>,
    axum::extract::Query(query): axum::extract::Query<std::collections::BTreeMap<String, String>>,
) -> Result<Json<serde_json::Value>, AppError> {
    let session_id = query.get("session").map(String::as_str).unwrap_or("");
    let allowed = state.resource_access(&name, id, session_id).await?;
    Ok(Json(serde_json::json!({ "allowed": allowed })))
}

pub async fn resource_workbench_access(
    State(state): State<EnvironmentState>,
    axum::extract::Path((name, id)): axum::extract::Path<(String, u64)>,
) -> Result<Json<WorkbenchAccess>, AppError> {
    Ok(Json(state.workbench_access(&name, id).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn state() -> EnvironmentState {
        EnvironmentState::from_pool(crate::db::open_in_memory().await.unwrap())
            .with_cipher(CredentialCipher::new(&[7u8; 32]).unwrap())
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
            environment: String::new(),
            name: "staging-mysql".to_string(),
            address: "mysql://db".to_string(),
            mcp: true,
            mode: "只读".to_string(),
            fd_sensitive: false,
            fd_session_grants: String::new(),
            fd_kind: "SQL".to_string(),
            fd_username: "reader".to_string(),
            fd_credential_ref: "env:MYSQL_PASSWORD".to_string(),
            fd_config: serde_json::json!({"dialect": "mysql"}),
            fd_node: String::new(),
        }
    }

    fn request_in(environment: &str) -> ResourceRequest {
        ResourceRequest {
            environment: environment.to_string(),
            ..request()
        }
    }

    #[test]
    fn sqlite_resources_allow_an_empty_address_with_a_path() {
        let sqlite = serde_json::json!({"dialect": "sqlite", "path": "/tmp/app.db"});
        assert!(validate_resource_fields("SQL", "", &sqlite).is_ok());
        assert!(
            validate_resource_fields("SQL", "", &serde_json::json!({"dialect": "sqlite"})).is_err()
        );
        assert!(validate_resource_fields("S3", "", &serde_json::json!({"bucket": "b"})).is_err());
    }

    #[tokio::test]
    async fn resource_credentials_are_encrypted_and_kept_when_omitted() {
        let state = state().await;
        state.create(create_request("work")).await.unwrap();
        let created = state.add_resource(request_in("work")).await.unwrap();
        assert_eq!(created.fd_credential_hint, "env… 已保存");
        let encrypted: String = sqlx::query_scalar(
            "SELECT fd_credential_enc FROM resources WHERE environment = 'work' AND id = ?1",
        )
        .bind(created.id as i64)
        .fetch_one(&state.pool)
        .await
        .unwrap();
        assert!(encrypted.starts_with("v1:"));
        assert!(!encrypted.contains("env:MYSQL_PASSWORD"));

        let updated = state
            .update_resource(
                created.id,
                ResourceRequest {
                    environment: "work".to_string(),
                    fd_credential_ref: String::new(),
                    ..request()
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.fd_credential_hint, "env… 已保存");

        let access = state.workbench_access("work", created.id).await.unwrap();
        assert_eq!(access.fd_username, "reader");
        assert_eq!(access.fd_credential_hint, "env… 已保存");
        assert!(access.fd_credential_ready);
        let encoded = serde_json::to_string(&access).unwrap();
        assert!(!encoded.contains("env:MYSQL_PASSWORD"));
        assert!(!encoded.contains("MYSQL_PASSWORD"));

        let plain = state
            .add_resource(ResourceRequest {
                environment: "work".to_string(),
                name: "no-secret".to_string(),
                fd_username: String::new(),
                fd_credential_ref: String::new(),
                ..request()
            })
            .await
            .unwrap();
        let access = state.workbench_access("work", plain.id).await.unwrap();
        assert!(!access.fd_credential_ready);
        assert_eq!(access.fd_username, "");
        assert!(state.workbench_access("work", 999).await.is_err());
        let no_cipher = EnvironmentState::from_pool(state.pool.clone());
        let error = no_cipher
            .workbench_access("work", created.id)
            .await
            .unwrap_err();
        assert!(error
            .to_string()
            .contains("credential encryption is not configured"));

        let no_cipher = EnvironmentState::from_pool(crate::db::open_in_memory().await.unwrap());
        no_cipher.create(create_request("work")).await.unwrap();
        let error = no_cipher
            .add_resource(request_in("work"))
            .await
            .unwrap_err();
        assert!(error
            .to_string()
            .contains("credential encryption is not configured"));
    }

    #[tokio::test]
    async fn list_resources_projects_environment_and_filters() {
        let state = state().await;
        state.create(create_request("work")).await.unwrap();
        state.create(create_request("lab")).await.unwrap();
        state.add_resource(request_in("work")).await.unwrap();
        state.add_resource(request_in("lab")).await.unwrap();
        let all = state.list_resources(None).await.unwrap();
        assert_eq!(
            all.iter()
                .map(|item| item.environment.as_str())
                .collect::<Vec<_>>(),
            vec!["lab", "work"]
        );
        assert_eq!(all[0].name, "staging-mysql");
        let work = state.list_resources(Some("work")).await.unwrap();
        assert_eq!(work.len(), 1);
        assert_eq!(work[0].environment, "work");
        assert!(state
            .list_resources(Some("missing"))
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn environment_crud_and_session_grants_keep_boundaries() {
        let state = state().await;
        let created = state
            .create(EnvironmentCreateRequest {
                name: "主环境".to_string(),
                purpose: "日常开发".to_string(),
                admission: "手动批准".to_string(),
            })
            .await
            .unwrap();
        assert_eq!(created.purpose, "日常开发");
        assert_eq!(created.admission, "手动批准");
        assert_eq!(created.next_resource_id, 1);
        assert!(state.create(create_request("主环境")).await.is_err());
        assert!(state.create(create_request("")).await.is_err());
        let bad_admission = EnvironmentCreateRequest {
            admission: "谁都能进".to_string(),
            ..create_request("坏环境")
        };
        assert!(state.create(bad_admission).await.is_err());

        let resource = state.add_resource(request_in("主环境")).await.unwrap();
        assert_eq!(resource.id, 1);
        assert_eq!(resource.fd_kind, "SQL");
        assert_eq!(resource.fd_username, "reader");
        assert_eq!(resource.fd_credential_hint, "env… 已保存");
        assert!(state.resource_access("主环境", 1, "s1").await.unwrap());

        let sensitive = state
            .add_resource(ResourceRequest {
                environment: "主环境".to_string(),
                fd_sensitive: true,
                ..request()
            })
            .await
            .unwrap();
        assert!(!state
            .resource_access("主环境", sensitive.id, "s1")
            .await
            .unwrap());
        let granted = state
            .grant_resource("主环境", sensitive.id, "s1")
            .await
            .unwrap();
        assert_eq!(granted.fd_session_grants, "s1");
        assert!(state
            .resource_access("主环境", sensitive.id, "s1")
            .await
            .unwrap());
        assert!(!state
            .resource_access("主环境", sensitive.id, "s2")
            .await
            .unwrap());
        let second = state
            .grant_resource("主环境", sensitive.id, "s2")
            .await
            .unwrap();
        assert_eq!(second.fd_session_grants, "s1,s2");
        assert!(!state
            .resource_access("主环境", sensitive.id, "s3")
            .await
            .unwrap());
        let deduped = state
            .grant_resource("主环境", sensitive.id, "s1")
            .await
            .unwrap();
        assert_eq!(deduped.fd_session_grants, "s1,s2");
        assert!(state
            .grant_resource("主环境", sensitive.id, "s3,s4")
            .await
            .is_err());
        assert!(state.grant_resource("主环境", 999, "s1").await.is_err());
        assert!(state
            .grant_resource("主环境", sensitive.id, "")
            .await
            .is_err());
        assert!(state
            .grant_resource("主环境", sensitive.id, &"x".repeat(129))
            .await
            .is_err());
        assert!(state.resource_access("主环境", 999, "s1").await.is_err());
        assert!(!state
            .resource_access("主环境", sensitive.id, &"x".repeat(129))
            .await
            .unwrap());

        assert!(state
            .add_resource(ResourceRequest {
                environment: "主环境".to_string(),
                name: "".to_string(),
                ..request()
            })
            .await
            .is_err());
        assert!(state
            .add_resource(ResourceRequest {
                environment: "主环境".to_string(),
                mode: "危险".to_string(),
                ..request()
            })
            .await
            .is_err());
        assert!(state.add_resource(request_in("缺失")).await.is_err());
        assert!(state
            .add_resource(ResourceRequest {
                environment: "主环境".to_string(),
                fd_session_grants: "a,a".to_string(),
                ..request()
            })
            .await
            .is_err());

        let updated = state
            .update_resource(
                resource.id,
                ResourceRequest {
                    environment: "主环境".to_string(),
                    name: "db-2".to_string(),
                    ..request()
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.name, "db-2");
        assert!(state.update_resource(999, request()).await.is_err());
        assert!(state
            .update_resource(
                resource.id,
                ResourceRequest {
                    environment: "主环境".to_string(),
                    fd_session_grants: "a,a".to_string(),
                    ..request()
                }
            )
            .await
            .is_err());

        let renamed = state.rename("主环境", "新环境".to_string()).await.unwrap();
        assert_eq!(renamed.name, "新环境");
        assert_eq!(renamed.resources.len(), 2);
        assert!(state.rename("缺失", "其它".to_string()).await.is_err());
        state.create(create_request("冲突")).await.unwrap();
        assert!(state.rename("新环境", "冲突".to_string()).await.is_err());
        assert!(state.rename("冲突", "x".to_string()).await.is_ok());
        assert!(state.rename("新环境", "".to_string()).await.is_err());

        sqlx::query("INSERT INTO nodes (fingerprint, name, last_seen, environment, agents) VALUES ('fp', 'devbox', 1, '新环境', '[{\"id\":\"opencode\",\"name\":\"opencode\",\"status\":\"能用\",\"fd_node\":\"devbox\"}]'), ('fp2', 'other', 1, '别的环境', '[]')")
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO nodes (fingerprint, name, last_seen, environment, agents) VALUES ('fp3', 'devbox2', 1, '新环境', '[{\"id\":\"opencode\",\"name\":\"opencode\",\"status\":\"能用\",\"fd_node\":\"devbox2\"}]')")
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query(r#"INSERT INTO projects (id, name, environments, created_at, updated_at) VALUES ('p1', 't1', '["新环境","其它"]', 1, 1), ('p2', 't2', 'not-json', 1, 1), ('p3', 't3', '["别的环境"]', 1, 1)"#)
            .execute(&state.pool)
            .await
            .unwrap();
        assert!(state.rename("新环境", "改名后".to_string()).await.is_err());
        sqlx::query("UPDATE projects SET environments = '[\"新环境\"]' WHERE id = 'p2'")
            .execute(&state.pool)
            .await
            .unwrap();
        let renamed = state.rename("新环境", "改名后".to_string()).await.unwrap();
        assert_eq!(renamed.name, "改名后");
        let listed = state.list().await.unwrap();
        let main = listed.iter().find(|e| e.name == "改名后").unwrap();
        assert_eq!(
            main.nodes,
            vec!["devbox".to_string(), "devbox2".to_string()]
        );
        assert_eq!(main.agents, vec!["opencode".to_string()]);
        let project_envs: Vec<String> =
            sqlx::query_scalar("SELECT environments FROM projects ORDER BY id")
                .fetch_all(&state.pool)
                .await
                .unwrap();
        assert_eq!(project_envs[0], "[\"改名后\",\"其它\"]");
        assert_eq!(project_envs[2], "[\"别的环境\"]");
        sqlx::query("DELETE FROM projects")
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("UPDATE nodes SET agents = 'broken' WHERE fingerprint = 'fp'")
            .execute(&state.pool)
            .await
            .unwrap();
        assert!(state.list().await.is_err());
        sqlx::query("UPDATE nodes SET agents = '[]'")
            .execute(&state.pool)
            .await
            .unwrap();

        sqlx::query("INSERT INTO admission_tokens (token, environment, revoked, used) VALUES ('tok', '改名后', 0, 0)")
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO node_commands (node_name, kind, payload, status, created_at, updated_at) VALUES ('devbox', 'x', '{}', '待下发', 1, 1), ('other', 'x', '{}', '待下发', 1, 1)")
            .execute(&state.pool)
            .await
            .unwrap();
        state.delete("改名后").await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT node_name FROM node_commands")
                .fetch_all(&state.pool)
                .await
                .unwrap(),
            vec!["other".to_string()]
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM resources WHERE environment = '改名后'"
            )
            .fetch_one(&state.pool)
            .await
            .unwrap(),
            0
        );
        assert!(state.delete("改名后").await.is_err());
        assert!(state.remove_resource(99).await.is_err());
        state.remove_resource(1).await.unwrap_err();
        state.create(create_request("别的环境")).await.unwrap();
        state.delete("别的环境").await.unwrap();
    }

    #[tokio::test]
    async fn rename_and_delete_propagate_to_sessions_settings_and_projects() {
        let state = state().await;
        state.create(create_request("work")).await.unwrap();
        state.create(create_request("lab")).await.unwrap();
        sqlx::query("INSERT INTO settings (key, value) VALUES ('default_environment', 'work')")
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO projects (id, name, environments, created_at, updated_at) VALUES ('p1', 'gpu', '[\"work\",\"lab\"]', 1, 1)")
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO chat_sessions (id, title, environment, status, created_at, updated_at) VALUES ('s1', '会话', 'work', '在跑', 1, 1)")
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO session_events (session_id, kind, body, created_at) VALUES ('s1', 'user', '你好', 1)")
            .execute(&state.pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO permission_requests (request_id, node_name, session_id, title, created_at, updated_at) VALUES ('r1', 'devbox', 's1', '写文件', 1, 1)")
            .execute(&state.pool)
            .await
            .unwrap();

        state.rename("work", "main".to_string()).await.unwrap();
        let env: String =
            sqlx::query_scalar("SELECT environment FROM chat_sessions WHERE id = 's1'")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(env, "main");
        let default: String =
            sqlx::query_scalar("SELECT value FROM settings WHERE key = 'default_environment'")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(default, "main");
        let project_envs: String =
            sqlx::query_scalar("SELECT environments FROM projects WHERE id = 'p1'")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(project_envs, "[\"main\",\"lab\"]");
        assert_eq!(
            crate::objects::read_settings(&state.pool)
                .await
                .unwrap()
                .default_environment,
            "main"
        );

        state.delete("main").await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM chat_sessions")
                .fetch_one(&state.pool)
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM session_events")
                .fetch_one(&state.pool)
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM permission_requests")
                .fetch_one(&state.pool)
                .await
                .unwrap(),
            0
        );
        let project_envs: String =
            sqlx::query_scalar("SELECT environments FROM projects WHERE id = 'p1'")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(project_envs, "[\"lab\"]");
        let settings = crate::objects::read_settings(&state.pool).await.unwrap();
        assert_eq!(settings.default_environment, "lab");
    }

    #[tokio::test]
    async fn delete_rejects_corrupt_project_environments_and_sole_environment_binding() {
        let state = state().await;
        state.create(create_request("work")).await.unwrap();
        state.create(create_request("lab")).await.unwrap();
        sqlx::query("INSERT INTO projects (id, name, environments, created_at, updated_at) VALUES ('kp', 'keep', '[\"lab\"]', 1, 1)")
            .execute(&state.pool)
            .await
            .unwrap();
        state.delete("work").await.unwrap();
        let kept: String = sqlx::query_scalar("SELECT environments FROM projects WHERE id = 'kp'")
            .fetch_one(&state.pool)
            .await
            .unwrap();
        assert_eq!(kept, "[\"lab\"]");

        let error = state.delete("lab").await.unwrap_err().to_string();
        assert!(error.contains("请先为项目 keep 绑定其它环境"), "{error}");
        sqlx::query("DELETE FROM projects WHERE id = 'kp'")
            .execute(&state.pool)
            .await
            .unwrap();

        sqlx::query("INSERT INTO projects (id, name, environments, created_at, updated_at) VALUES ('bp', 'broken', 'not-json', 1, 1)")
            .execute(&state.pool)
            .await
            .unwrap();
        let error = state.delete("lab").await.unwrap_err().to_string();
        assert!(error.contains("invalid project environments"), "{error}");
    }

    #[tokio::test]
    async fn resource_request_defaults_mode_and_normalizes_grants() {
        let parsed: ResourceRequest =
            serde_json::from_str(r#"{"name":"db","address":"mysql://db"}"#).unwrap();
        assert_eq!(parsed.mode, "只读");
        let state = state().await;
        state.create(create_request("主环境")).await.unwrap();
        let resource = state
            .add_resource(ResourceRequest {
                environment: "主环境".to_string(),
                fd_sensitive: true,
                fd_session_grants: " s1 , s2 ".to_string(),
                ..request()
            })
            .await
            .unwrap();
        assert_eq!(resource.fd_session_grants, "s1,s2");
        assert!(resource.mcp);
        state.remove_resource(resource.id).await.unwrap();
        assert!(state.remove_resource(resource.id).await.is_err());
    }

    #[tokio::test]
    async fn global_resources_are_available_everywhere_until_excluded() {
        let state = state().await;
        state.create(create_request("work")).await.unwrap();
        state.create(create_request("lab")).await.unwrap();
        let global = state
            .add_resource(ResourceRequest {
                name: "shared-db".to_string(),
                ..request()
            })
            .await
            .unwrap();
        assert_eq!(global.environment, "");
        let scoped = state.add_resource(request_in("work")).await.unwrap();

        let work = state.available_resources("work").await.unwrap();
        assert_eq!(work.len(), 2);
        assert!(work.iter().all(|item| item.enabled));
        let lab = state.available_resources("lab").await.unwrap();
        assert_eq!(lab.len(), 1);
        assert_eq!(lab[0].resource.id, global.id);

        let updated = state
            .set_available_resources("work", vec![scoped.id])
            .await
            .unwrap();
        assert!(
            !updated
                .iter()
                .find(|item| item.resource.id == global.id)
                .unwrap()
                .enabled
        );
        assert!(
            updated
                .iter()
                .find(|item| item.resource.id == scoped.id)
                .unwrap()
                .enabled
        );
        assert!(state.workbench_access("work", global.id).await.is_err());
        assert!(state.workbench_access("lab", global.id).await.is_ok());
        assert!(state.workbench_access("work", scoped.id).await.is_ok());
        assert!(state.workbench_access("lab", scoped.id).await.is_err());
        let error = state
            .resource_access("work", global.id, "s1")
            .await
            .unwrap_err();
        assert!(error.to_string().contains(RESOURCE_NOT_AVAILABLE));

        let another = state
            .add_resource(ResourceRequest {
                name: "another".to_string(),
                ..request()
            })
            .await
            .unwrap();
        let env = state.list().await.unwrap();
        let work_env = env.iter().find(|item| item.name == "work").unwrap();
        assert!(work_env.resources.iter().any(|item| item.id == another.id));
        assert!(!work_env.resources.iter().any(|item| item.id == global.id));
        assert_eq!(work_env.available_resources.len(), 3);

        let all: Vec<u64> = state
            .available_resources("work")
            .await
            .unwrap()
            .iter()
            .map(|item| item.resource.id)
            .collect();
        let enabled = state.set_available_resources("work", all).await.unwrap();
        assert!(enabled.iter().all(|item| item.enabled));
        assert!(state.workbench_access("work", global.id).await.is_ok());
    }

    #[tokio::test]
    async fn available_resources_validate_environment_and_candidates() {
        let state = state().await;
        state.create(create_request("work")).await.unwrap();
        state.create(create_request("lab")).await.unwrap();
        let lab_only = state.add_resource(request_in("lab")).await.unwrap();
        assert!(state.available_resources("missing").await.is_err());
        assert!(state
            .set_available_resources("missing", vec![])
            .await
            .is_err());
        let error = state
            .set_available_resources("work", vec![lab_only.id])
            .await
            .unwrap_err();
        assert!(error.to_string().contains(RESOURCE_NOT_FOUND));
        let error = state
            .set_available_resources("work", vec![999])
            .await
            .unwrap_err();
        assert!(error.to_string().contains(RESOURCE_NOT_FOUND));
    }

    #[tokio::test]
    async fn resource_scope_validation_and_rename_keeps_exclusions() {
        let state = state().await;
        state.create(create_request("work")).await.unwrap();
        sqlx::query("INSERT INTO nodes (fingerprint, name, last_seen, environment, agents) VALUES ('fp', 'devbox', 1, 'work', '[]')")
            .execute(&state.pool)
            .await
            .unwrap();

        let error = state
            .add_resource(ResourceRequest {
                fd_node: "devbox".to_string(),
                ..request()
            })
            .await
            .unwrap_err();
        assert!(error
            .to_string()
            .contains("global resources cannot bind a node"));
        let error = state
            .add_resource(ResourceRequest {
                environment: "missing".to_string(),
                ..request()
            })
            .await
            .unwrap_err();
        assert!(error.to_string().contains(ENVIRONMENT_NOT_FOUND));
        let error = state
            .add_resource(ResourceRequest {
                environment: "work".to_string(),
                fd_node: "nope".to_string(),
                ..request()
            })
            .await
            .unwrap_err();
        assert!(error
            .to_string()
            .contains("bound node does not belong to the environment"));

        let scoped = state
            .add_resource(ResourceRequest {
                environment: "work".to_string(),
                fd_node: "devbox".to_string(),
                ..request()
            })
            .await
            .unwrap();
        assert_eq!(scoped.fd_node, "devbox");
        state.set_available_resources("work", vec![]).await.unwrap();
        assert!(!state.available_resources("work").await.unwrap()[0].enabled);
        let moved = state
            .update_resource(
                scoped.id,
                ResourceRequest {
                    environment: String::new(),
                    ..request()
                },
            )
            .await
            .unwrap();
        assert_eq!(moved.environment, "");
        assert!(state.available_resources("work").await.unwrap()[0].enabled);

        state.set_available_resources("work", vec![]).await.unwrap();
        state.rename("work", "main".to_string()).await.unwrap();
        let exclusions: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM environment_resources WHERE environment = 'main' AND enabled = 0",
        )
        .fetch_one(&state.pool)
        .await
        .unwrap();
        assert_eq!(exclusions, 1);
        state.delete("main").await.unwrap();
        let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM environment_resources")
            .fetch_one(&state.pool)
            .await
            .unwrap();
        assert_eq!(remaining, 0);
        let globals: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM resources WHERE environment = ''")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(globals, 1);
    }

    #[tokio::test]
    async fn resource_validation_covers_kind_dialect_fields_and_corrupt_rows() {
        let state = state().await;
        state.create(create_request("work")).await.unwrap();

        // Unsupported kinds and config shapes are rejected.
        assert!(state
            .add_resource(ResourceRequest {
                fd_kind: "Mongo".to_string(),
                ..request()
            })
            .await
            .is_err());
        assert!(state
            .add_resource(ResourceRequest {
                fd_config: serde_json::json!("nope"),
                ..request()
            })
            .await
            .is_err());
        assert!(state
            .add_resource(ResourceRequest {
                fd_config: serde_json::Value::Null,
                ..request()
            })
            .await
            .is_ok());
        assert!(state
            .add_resource(ResourceRequest {
                fd_config: serde_json::json!({"dialect": "oracle"}),
                ..request()
            })
            .await
            .is_err());
        let postgres = state
            .add_resource(ResourceRequest {
                fd_config: serde_json::json!({"dialect": "postgresql"}),
                ..request()
            })
            .await
            .unwrap();
        assert_eq!(postgres.fd_config["dialect"], "postgres");

        // Required address / SQLite path / S3 bucket checks.
        assert!(state
            .add_resource(ResourceRequest {
                address: "   ".to_string(),
                ..request()
            })
            .await
            .is_err());
        assert!(state
            .add_resource(ResourceRequest {
                fd_config: serde_json::json!({"dialect": "sqlite"}),
                ..request()
            })
            .await
            .is_err());
        assert!(state
            .add_resource(ResourceRequest {
                fd_config: serde_json::json!({"dialect": "sqlite", "database": "db.sqlite"}),
                ..request()
            })
            .await
            .is_ok());
        assert!(state
            .add_resource(ResourceRequest {
                fd_kind: "S3".to_string(),
                fd_config: serde_json::json!({}),
                ..request()
            })
            .await
            .is_err());

        // Corrupt stored JSON falls back to an empty config on read.
        sqlx::query("UPDATE resources SET fd_config = 'not json' WHERE id = ?1")
            .bind(postgres.id as i64)
            .execute(&state.pool)
            .await
            .unwrap();
        let listed = state.list_resources(Some("")).await.unwrap();
        assert!(listed
            .iter()
            .any(|item| item.id == postgres.id && item.fd_config == serde_json::json!({})));
    }

    #[tokio::test]
    async fn workbench_access_reports_bound_node_online_and_empty_credentials() {
        let state = state().await;
        state.create(create_request("work")).await.unwrap();
        sqlx::query(
            "INSERT INTO nodes (fingerprint, name, last_seen, environment, agents) VALUES ('fp-on', 'on', ?1, 'work', '[]')",
        )
        .bind(crate::auth::unix_seconds())
        .execute(&state.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO nodes (fingerprint, name, last_seen, environment, agents) VALUES ('fp-off', 'off', 1, 'work', '[]')",
        )
        .execute(&state.pool)
        .await
        .unwrap();
        let online = state
            .add_resource(ResourceRequest {
                environment: "work".to_string(),
                fd_node: "on".to_string(),
                fd_credential_ref: String::new(),
                ..request()
            })
            .await
            .unwrap();
        let offline = state
            .add_resource(ResourceRequest {
                environment: "work".to_string(),
                fd_node: "off".to_string(),
                ..request()
            })
            .await
            .unwrap();
        let access = state.workbench_access("work", online.id).await.unwrap();
        assert!(access.fd_node_online);
        assert!(!access.fd_credential_ready);
        let access = state.workbench_access("work", offline.id).await.unwrap();
        assert!(!access.fd_node_online);
        let (_, credential) = state.workbench_resource("work", online.id).await.unwrap();
        assert_eq!(credential, "");
    }
}
