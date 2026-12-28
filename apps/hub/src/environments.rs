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
const ENVIRONMENT_ALREADY_EXISTS: &str = "environment already exists";

/// The columns every `Resource` read returns, in the order `resource_from_row`
/// expects. Keeping one list means a new field cannot be silently dropped from
/// only some of the queries.
pub(crate) const RESOURCE_COLUMNS: &str =
    "id, name, address, mcp, mode, fd_sensitive, fd_session_grants, fd_kind, fd_username, fd_credential_hint";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Resource {
    pub id: u64,
    pub name: String,
    pub address: String,
    pub mcp: bool,
    pub mode: String,
    pub fd_sensitive: bool,
    pub fd_session_grants: String,
    pub fd_kind: String,
    pub fd_username: String,
    pub fd_credential_hint: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct EnvironmentResource {
    pub environment: String,
    #[serde(flatten)]
    pub resource: Resource,
}

/// Safe projection for opening a resource workbench: the Hub decrypts the
/// stored credential for its own access path, but only tells the page whether
/// a credential is ready and the masked hint. Plaintext never leaves the Hub.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct WorkbenchAccess {
    pub fd_username: String,
    pub fd_credential_hint: String,
    pub fd_credential_ready: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Environment {
    pub name: String,
    pub purpose: String,
    pub admission: String,
    pub resources: Vec<Resource>,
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
        fd_session_grants: row.get(6),
        fd_kind: row.get(7),
        fd_username: row.get(8),
        fd_credential_hint: row.get(9),
    }
}

/// The nodes and agent names per environment, keyed by environment name. Both
/// part of each pair are ordered lists ready for the environment projection.
type Fleets = BTreeMap<String, (Vec<String>, Vec<String>)>;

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

    async fn load_resources(pool: &SqlitePool, name: &str) -> Result<Vec<Resource>, AppError> {
        let rows = sqlx::query(&format!(
            "SELECT {RESOURCE_COLUMNS} FROM resources WHERE environment = ?1 ORDER BY id"
        ))
        .bind(name)
        .fetch_all(pool)
        .await?;
        Ok(rows.iter().map(resource_from_row).collect())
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
        Ok(Environment {
            name: row.get(0),
            next_resource_id: row.get::<i64, _>(1) as u64,
            purpose: row.get(2),
            admission: row.get(3),
            resources: Self::load_resources(pool, name).await?,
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

    pub async fn add_resource(
        &self,
        environment: &str,
        request: ResourceRequest,
    ) -> Result<Resource, AppError> {
        Self::validate_name(&request.name, RESOURCE_NAME_REQUIRED)?;
        Self::validate_mode(&request.mode)?;
        let fd_session_grants = Self::normalize_grants(&request.fd_session_grants)?;
        if !Self::exists(&self.pool, environment).await? {
            return Err(AppError::InvalidRequest(ENVIRONMENT_NOT_FOUND.to_string()));
        }
        let mut transaction = self.pool.begin().await?;
        // Allocate the id inside the write transaction: a separate read lets
        // two concurrent requests pick the same id and the loser hit the key.
        let id: i64 = sqlx::query_scalar(
            "UPDATE environments SET next_resource_id = next_resource_id + 1 WHERE name = ?1 RETURNING next_resource_id - 1",
        )
        .bind(environment)
        .fetch_optional(&mut *transaction)
        .await?
        .ok_or(AppError::InvalidRequest(ENVIRONMENT_NOT_FOUND.to_string()))?;
        let (credential_enc, credential_hint) = self.seal_credential(&request.fd_credential_ref)?;
        let row = sqlx::query(&format!(
            "INSERT INTO resources (environment, id, name, address, mcp, mode, fd_sensitive, fd_session_grants, fd_kind, fd_username, fd_credential_enc, fd_credential_hint) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) RETURNING {RESOURCE_COLUMNS}",
        ))
        .bind(environment)
        .bind(id)
        .bind(&request.name)
        .bind(&request.address)
        .bind(request.mcp)
        .bind(&request.mode)
        .bind(request.fd_sensitive)
        .bind(&fd_session_grants)
        .bind(&request.fd_kind)
        .bind(&request.fd_username)
        .bind(&credential_enc)
        .bind(&credential_hint)
        .fetch_one(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(resource_from_row(&row))
    }

    /// Lists resources across environments, optionally narrowed to one
    /// environment. The resource page and workbench read this projection.
    pub async fn list_resources(
        &self,
        environment: Option<&str>,
    ) -> Result<Vec<EnvironmentResource>, AppError> {
        let rows = sqlx::query(&format!(
            "SELECT {RESOURCE_COLUMNS}, environment FROM resources ORDER BY environment, id",
        ))
        .fetch_all(&self.pool)
        .await?;
        let mut resources = Vec::new();
        for row in rows {
            let env: String = row.get(10);
            if environment.is_some_and(|wanted| wanted != env) {
                continue;
            }
            resources.push(EnvironmentResource {
                environment: env,
                resource: resource_from_row(&row),
            });
        }
        Ok(resources)
    }

    pub async fn grant_resource(
        &self,
        environment: &str,
        id: u64,
        session_id: &str,
    ) -> Result<Resource, AppError> {
        let session_id = Self::valid_session_id(session_id)?;
        let mut transaction = self.pool.begin().await?;
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT fd_session_grants FROM resources WHERE environment = ?1 AND id = ?2",
        )
        .bind(environment)
        .bind(id as i64)
        .fetch_optional(&mut *transaction)
        .await?;
        let Some(existing) = existing else {
            return Err(AppError::InvalidRequest(RESOURCE_NOT_FOUND.to_string()));
        };
        let mut grants: Vec<&str> = Self::grant_list(&existing);
        if !grants.contains(&session_id) {
            grants.push(session_id);
        }
        let row = sqlx::query(&format!(
            "UPDATE resources SET fd_session_grants = ?3 WHERE environment = ?1 AND id = ?2 RETURNING {RESOURCE_COLUMNS}",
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
        session_id: &str,
    ) -> Result<bool, AppError> {
        // An id that could never be stored as a grant (empty, too long,
        // separators, control characters) matches nothing; it is not an error
        // because the query string is free-form input.
        let session_id = Self::valid_session_id(session_id).ok();
        let row = sqlx::query(
            "SELECT fd_sensitive, fd_session_grants FROM resources WHERE environment = ?1 AND id = ?2",
        )
        .bind(environment)
        .bind(id as i64)
        .fetch_optional(&self.pool)
        .await?;
        match row {
            None => Err(AppError::InvalidRequest(RESOURCE_NOT_FOUND.to_string())),
            Some(row) => {
                let sensitive: i64 = row.get(0);
                let grants: String = row.get(1);
                if sensitive == 1 {
                    Ok(session_id
                        .is_some_and(|session_id| Self::grant_list(&grants).contains(&session_id)))
                } else {
                    Ok(true)
                }
            }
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
        let row = sqlx::query(
            "SELECT fd_username, fd_credential_enc, fd_credential_hint FROM resources WHERE environment = ?1 AND id = ?2",
        )
        .bind(environment)
        .bind(id as i64)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Err(AppError::InvalidRequest(RESOURCE_NOT_FOUND.to_string()));
        };
        let fd_username: String = row.get(0);
        let encrypted: String = row.get(1);
        let fd_credential_hint: String = row.get(2);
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
        })
    }

    pub async fn update_resource(
        &self,
        environment: &str,
        id: u64,
        request: ResourceRequest,
    ) -> Result<Resource, AppError> {
        Self::validate_name(&request.name, RESOURCE_NAME_REQUIRED)?;
        Self::validate_mode(&request.mode)?;
        let fd_session_grants = Self::normalize_grants(&request.fd_session_grants)?;
        let mut transaction = self.pool.begin().await?;
        let (credential_enc, credential_hint) = if request.fd_credential_ref.trim().is_empty() {
            let existing = sqlx::query(
                "SELECT fd_credential_enc, fd_credential_hint FROM resources WHERE environment = ?1 AND id = ?2",
            )
            .bind(environment)
            .bind(id as i64)
            .fetch_optional(&mut *transaction)
            .await?
            .ok_or(AppError::InvalidRequest(RESOURCE_NOT_FOUND.to_string()))?;
            (existing.get::<String, _>(0), existing.get::<String, _>(1))
        } else {
            self.seal_credential(&request.fd_credential_ref)?
        };
        let row = sqlx::query(&format!(
            "UPDATE resources SET name = ?3, address = ?4, mcp = ?5, mode = ?6, fd_sensitive = ?7, fd_session_grants = ?8, fd_kind = ?9, fd_username = ?10, fd_credential_enc = ?11, fd_credential_hint = ?12 WHERE environment = ?1 AND id = ?2 RETURNING {RESOURCE_COLUMNS}",
        ))
        .bind(environment)
        .bind(id as i64)
        .bind(&request.name)
        .bind(&request.address)
        .bind(request.mcp)
        .bind(&request.mode)
        .bind(request.fd_sensitive)
        .bind(&fd_session_grants)
        .bind(&request.fd_kind)
        .bind(&request.fd_username)
        .bind(&credential_enc)
        .bind(&credential_hint)
        .fetch_optional(&mut *transaction)
        .await?
        .ok_or(AppError::InvalidRequest(RESOURCE_NOT_FOUND.to_string()))?;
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

    pub async fn remove_resource(&self, environment: &str, id: u64) -> Result<(), AppError> {
        if !Self::exists(&self.pool, environment).await? {
            return Err(AppError::InvalidRequest(ENVIRONMENT_NOT_FOUND.to_string()));
        }
        let mut transaction = self.pool.begin().await?;
        let removed = sqlx::query("DELETE FROM resources WHERE environment = ?1 AND id = ?2")
            .bind(environment)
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

pub async fn list_resources(
    State(state): State<EnvironmentState>,
    axum::extract::Query(query): axum::extract::Query<std::collections::BTreeMap<String, String>>,
) -> Result<Json<Vec<EnvironmentResource>>, AppError> {
    let environment = query.get("environment").map(String::as_str);
    Ok(Json(state.list_resources(environment).await?))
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
            name: "staging-mysql".to_string(),
            address: "mysql://db".to_string(),
            mcp: true,
            mode: "只读".to_string(),
            fd_sensitive: false,
            fd_session_grants: String::new(),
            fd_kind: "MySQL".to_string(),
            fd_username: "reader".to_string(),
            fd_credential_ref: "env:MYSQL_PASSWORD".to_string(),
        }
    }

    #[tokio::test]
    async fn resource_credentials_are_encrypted_and_kept_when_omitted() {
        let state = state().await;
        state.create(create_request("work")).await.unwrap();
        let created = state.add_resource("work", request()).await.unwrap();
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
                "work",
                created.id,
                ResourceRequest {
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
            .add_resource(
                "work",
                ResourceRequest {
                    name: "no-secret".to_string(),
                    fd_username: String::new(),
                    fd_credential_ref: String::new(),
                    ..request()
                },
            )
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
        let error = no_cipher.add_resource("work", request()).await.unwrap_err();
        assert!(error
            .to_string()
            .contains("credential encryption is not configured"));
    }

    #[tokio::test]
    async fn list_resources_projects_environment_and_filters() {
        let state = state().await;
        state.create(create_request("work")).await.unwrap();
        state.create(create_request("lab")).await.unwrap();
        state.add_resource("work", request()).await.unwrap();
        state.add_resource("lab", request()).await.unwrap();
        let all = state.list_resources(None).await.unwrap();
        assert_eq!(
            all.iter()
                .map(|item| item.environment.as_str())
                .collect::<Vec<_>>(),
            vec!["lab", "work"]
        );
        assert_eq!(all[0].resource.name, "staging-mysql");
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

        let resource = state.add_resource("主环境", request()).await.unwrap();
        assert_eq!(resource.id, 1);
        assert_eq!(resource.fd_kind, "MySQL");
        assert_eq!(resource.fd_username, "reader");
        assert_eq!(resource.fd_credential_hint, "env… 已保存");
        assert!(state.resource_access("主环境", 1, "s1").await.unwrap());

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
            .add_resource(
                "主环境",
                ResourceRequest {
                    name: "".to_string(),
                    ..request()
                }
            )
            .await
            .is_err());
        assert!(state
            .add_resource(
                "主环境",
                ResourceRequest {
                    mode: "危险".to_string(),
                    ..request()
                }
            )
            .await
            .is_err());
        assert!(state.add_resource("缺失", request()).await.is_err());
        assert!(state
            .add_resource(
                "主环境",
                ResourceRequest {
                    fd_session_grants: "a,a".to_string(),
                    ..request()
                }
            )
            .await
            .is_err());

        let updated = state
            .update_resource(
                "主环境",
                resource.id,
                ResourceRequest {
                    name: "db-2".to_string(),
                    ..request()
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.name, "db-2");
        assert!(state
            .update_resource("主环境", 999, request())
            .await
            .is_err());
        assert!(state
            .update_resource(
                "主环境",
                resource.id,
                ResourceRequest {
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
        assert!(state.remove_resource("缺失", 1).await.is_err());
        assert!(state.remove_resource("别的环境", 99).await.is_err());
        state.remove_resource("别的环境", 1).await.unwrap_err();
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
            .add_resource(
                "主环境",
                ResourceRequest {
                    fd_sensitive: true,
                    fd_session_grants: " s1 , s2 ".to_string(),
                    ..request()
                },
            )
            .await
            .unwrap();
        assert_eq!(resource.fd_session_grants, "s1,s2");
        assert!(resource.mcp);
        state.remove_resource("主环境", resource.id).await.unwrap();
        assert!(state.remove_resource("主环境", resource.id).await.is_err());
    }
}
