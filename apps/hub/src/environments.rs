use crate::auth::{initialize, AppError};
use axum::extract::State;
use axum::Json;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Resource {
    pub id: u64,
    pub name: String,
    pub address: String,
    pub mcp: bool,
    pub mode: String,
    pub fd_sensitive: bool,
    pub fd_task_grants: String,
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
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ResourceGrantRequest {
    pub task_id: String,
}

fn default_mode() -> String {
    "只读".to_string()
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ConfigCopyRequest {
    pub source: String,
}

#[derive(Clone)]
pub struct EnvironmentState {
    conn: Arc<Mutex<Connection>>,
}

impl EnvironmentState {
    pub fn open(path: &Path) -> Result<Self, AppError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| AppError::Internal(error.to_string()))?;
        }
        let mut conn = Connection::open(path)?;
        initialize(&mut conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    #[cfg(test)]
    pub fn from_connection(conn: Connection) -> Result<Self, AppError> {
        let mut conn = conn;
        initialize(&mut conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>, AppError> {
        self.conn
            .lock()
            .map_err(|error| AppError::Internal(error.to_string()))
    }

    fn exists(conn: &Connection, name: &str) -> Result<bool, AppError> {
        let found: Option<u8> = conn
            .query_row(
                "SELECT 1 FROM environments WHERE name = ?1",
                params![name],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    fn load_config(conn: &Connection, name: &str) -> Result<AgentConfig, AppError> {
        let mut config = AgentConfig::default();
        let mut statement = conn.prepare(
            "SELECT group_name, name, value, secret FROM config_items WHERE environment = ?1 ORDER BY id",
        )?;
        let rows = statement.query_map(params![name], |row| {
            Ok((
                row.get::<_, String>(0)?,
                ConfigItem {
                    name: row.get(1)?,
                    value: row.get(2)?,
                    secret: row.get(3)?,
                },
            ))
        })?;
        for row in rows {
            let (group, item) = row?;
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

    fn load_resources(conn: &Connection, name: &str) -> Result<Vec<Resource>, AppError> {
        let mut statement = conn.prepare(
            "SELECT id, name, address, mcp, mode, fd_sensitive, fd_task_grants FROM resources WHERE environment = ?1 ORDER BY id",
        )?;
        let rows = statement.query_map(params![name], |row| {
            Ok(Resource {
                id: row.get(0)?,
                name: row.get(1)?,
                address: row.get(2)?,
                mcp: row.get(3)?,
                mode: row.get(4)?,
                fd_sensitive: row.get::<_, u8>(5)? == 1,
                fd_task_grants: row.get(6)?,
            })
        })?;
        let mut resources = Vec::new();
        for row in rows {
            resources.push(row?);
        }
        Ok(resources)
    }

    fn load(conn: &Connection, name: &str) -> Result<Environment, AppError> {
        let row = conn.query_row(
            "SELECT name, config_version, sync_status, synced_at, next_resource_id FROM environments WHERE name = ?1",
            params![name],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, u64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, u64>(3)?,
                    row.get::<_, u64>(4)?,
                ))
            },
        )?;
        Ok(Environment {
            name: row.0,
            resources: Self::load_resources(conn, name)?,
            config: Self::load_config(conn, name)?,
            config_version: row.1,
            sync_status: row.2,
            synced_at: row.3,
            next_resource_id: row.4,
            nodes: Vec::new(),
            agents: Vec::new(),
        })
    }

    fn validate_name(name: &str) -> Result<(), AppError> {
        if name.trim().is_empty() {
            return Err(AppError::BadRequest("environment name is required"));
        }
        Ok(())
    }

    fn validate_mode(mode: &str) -> Result<(), AppError> {
        if mode == "只读" || mode == "可写" {
            return Ok(());
        }
        Err(AppError::BadRequest("mode must be read-only or writable"))
    }

    /// Grants are a comma-separated list of task ids. Normalize the list and
    /// reject duplicates so authorization state stays unambiguous.
    fn normalize_grants(raw: &str) -> Result<String, AppError> {
        let mut grants: Vec<&str> = Vec::new();
        for item in raw.split(',').map(str::trim) {
            if item.is_empty() {
                continue;
            }
            if item.len() > 128 || item.contains(char::is_control) {
                return Err(AppError::BadRequest("invalid task id"));
            }
            if grants.contains(&item) {
                return Err(AppError::BadRequest("duplicate task id in grants"));
            }
            grants.push(item);
        }
        Ok(grants.join(","))
    }

    pub fn list(&self) -> Result<Vec<Environment>, AppError> {
        let conn = self.lock()?;
        let mut statement = conn.prepare("SELECT name FROM environments ORDER BY name")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        let mut names = Vec::new();
        for row in rows {
            names.push(row?);
        }
        let mut environments = Vec::new();
        for name in names {
            environments.push(Self::load(&conn, &name)?);
        }
        Ok(environments)
    }

    pub fn create(&self, name: String) -> Result<Environment, AppError> {
        Self::validate_name(&name)?;
        let conn = self.lock()?;
        if Self::exists(&conn, &name)? {
            return Err(AppError::BadRequest("environment already exists"));
        }
        conn.execute(
            "INSERT INTO environments (name, config_version, sync_status, synced_at, next_resource_id) VALUES (?1, 1, '待同步', 0, 1)",
            params![name],
        )?;
        Self::load(&conn, &name)
    }

    pub fn rename(&self, from: &str, to: String) -> Result<Environment, AppError> {
        Self::validate_name(&to)?;
        let mut conn = self.lock()?;
        if !Self::exists(&conn, from)? {
            return Err(AppError::BadRequest("environment not found"));
        }
        if to != from && Self::exists(&conn, &to)? {
            return Err(AppError::BadRequest("environment already exists"));
        }
        let transaction = conn.transaction()?;
        transaction.execute(
            "UPDATE environments SET name = ?2 WHERE name = ?1",
            params![from, to],
        )?;
        transaction.execute(
            "UPDATE resources SET environment = ?2 WHERE environment = ?1",
            params![from, to],
        )?;
        transaction.execute(
            "UPDATE config_items SET environment = ?2 WHERE environment = ?1",
            params![from, to],
        )?;
        transaction.execute(
            "UPDATE projects SET environment = ?2 WHERE environment = ?1",
            params![from, to],
        )?;
        transaction.commit()?;
        Self::load(&conn, &to)
    }

    pub fn copy(&self, from: &str, to: String) -> Result<Environment, AppError> {
        Self::validate_name(&to)?;
        let mut conn = self.lock()?;
        if !Self::exists(&conn, from)? {
            return Err(AppError::BadRequest("environment not found"));
        }
        if Self::exists(&conn, &to)? {
            return Err(AppError::BadRequest("environment already exists"));
        }
        let secret_count: u64 = conn.query_row(
            "SELECT COUNT(*) FROM config_items WHERE environment = ?1 AND secret = 1",
            params![from],
            |row| row.get(0),
        )?;
        if secret_count > 0 {
            return Err(AppError::BadRequest("secret values are not copied"));
        }
        let transaction = conn.transaction()?;
        transaction.execute(
            "INSERT INTO environments (name, config_version, sync_status, synced_at, next_resource_id) SELECT ?2, 1, '待同步', 0, next_resource_id FROM environments WHERE name = ?1",
            params![from, to],
        )?;
        transaction.execute(
            "INSERT INTO resources (environment, id, name, address, mcp, mode, fd_sensitive, fd_task_grants) SELECT ?2, id, name, address, mcp, mode, fd_sensitive, '' FROM resources WHERE environment = ?1",
            params![from, to],
        )?;
        transaction.execute(
            "INSERT INTO config_items (environment, group_name, name, value, secret) SELECT ?2, group_name, name, value, secret FROM config_items WHERE environment = ?1",
            params![from, to],
        )?;
        transaction.commit()?;
        Self::load(&conn, &to)
    }

    pub fn add_resource(
        &self,
        environment: &str,
        request: ResourceRequest,
    ) -> Result<Resource, AppError> {
        Self::validate_name(&request.name)?;
        Self::validate_mode(&request.mode)?;
        let fd_task_grants = Self::normalize_grants(&request.fd_task_grants)?;
        let mut conn = self.lock()?;
        if !Self::exists(&conn, environment)? {
            return Err(AppError::BadRequest("environment not found"));
        }
        let id: u64 = conn.query_row(
            "SELECT next_resource_id FROM environments WHERE name = ?1",
            params![environment],
            |row| row.get(0),
        )?;
        let transaction = conn.transaction()?;
        transaction.execute(
            "INSERT INTO resources (environment, id, name, address, mcp, mode, fd_sensitive, fd_task_grants) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                environment,
                id,
                request.name,
                request.address,
                request.mcp,
                request.mode,
                request.fd_sensitive,
                fd_task_grants
            ],
        )?;
        transaction.execute(
            "UPDATE environments SET next_resource_id = next_resource_id + 1, sync_status = '待同步' WHERE name = ?1",
            params![environment],
        )?;
        transaction.commit()?;
        Ok(Resource {
            id,
            name: request.name,
            address: request.address,
            mcp: request.mcp,
            mode: request.mode,
            fd_sensitive: request.fd_sensitive,
            fd_task_grants,
        })
    }

    pub fn grant_resource(
        &self,
        environment: &str,
        id: u64,
        task_id: &str,
    ) -> Result<Resource, AppError> {
        let task_id = task_id.trim();
        if task_id.is_empty() || task_id.contains(',') {
            return Err(AppError::BadRequest("invalid task id"));
        }
        let mut conn = self.lock()?;
        let transaction = conn.transaction()?;
        let existing: Option<String> = transaction
            .query_row(
                "SELECT fd_task_grants FROM resources WHERE environment = ?1 AND id = ?2",
                params![environment, id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(existing) = existing else {
            return Err(AppError::BadRequest("resource not found"));
        };
        let mut grants: Vec<&str> = existing
            .split(',')
            .map(str::trim)
            .filter(|grant| !grant.is_empty())
            .collect();
        if !grants.contains(&task_id) {
            grants.push(task_id);
        }
        transaction.execute(
            "UPDATE resources SET fd_task_grants = ?3 WHERE environment = ?1 AND id = ?2",
            params![environment, id, grants.join(",")],
        )?;
        transaction.commit()?;
        Self::load(&conn, environment)?
            .resources
            .into_iter()
            .find(|resource| resource.id == id)
            .ok_or(AppError::BadRequest("resource not found"))
    }

    pub fn resource_access(
        &self,
        environment: &str,
        id: u64,
        task_id: &str,
    ) -> Result<bool, AppError> {
        let conn = self.lock()?;
        let row: Option<(u8, String)> = conn
            .query_row(
                "SELECT fd_sensitive, fd_task_grants FROM resources WHERE environment = ?1 AND id = ?2",
                params![environment, id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        match row {
            None => Err(AppError::BadRequest("resource not found")),
            Some((1, grants)) => Ok(grants
                .split(',')
                .any(|granted| granted.trim() == task_id && !task_id.is_empty())),
            Some(_) => Ok(true),
        }
    }

    pub fn update_resource(
        &self,
        environment: &str,
        id: u64,
        request: ResourceRequest,
    ) -> Result<Resource, AppError> {
        Self::validate_name(&request.name)?;
        Self::validate_mode(&request.mode)?;
        let fd_task_grants = Self::normalize_grants(&request.fd_task_grants)?;
        let mut conn = self.lock()?;
        let transaction = conn.transaction()?;
        let updated = transaction.execute(
            "UPDATE resources SET name = ?3, address = ?4, mcp = ?5, mode = ?6, fd_sensitive = ?7, fd_task_grants = ?8 WHERE environment = ?1 AND id = ?2",
            params![
                environment,
                id,
                request.name,
                request.address,
                request.mcp,
                request.mode,
                request.fd_sensitive,
                fd_task_grants
            ],
        )?;
        if updated == 0 {
            return Err(AppError::BadRequest("resource not found"));
        }
        transaction.execute(
            "UPDATE environments SET sync_status = '待同步' WHERE name = ?1",
            params![environment],
        )?;
        transaction.commit()?;
        Ok(Resource {
            id,
            name: request.name,
            address: request.address,
            mcp: request.mcp,
            mode: request.mode,
            fd_sensitive: request.fd_sensitive,
            fd_task_grants,
        })
    }

    fn write_config(
        conn: &Connection,
        environment: &str,
        config: &AgentConfig,
    ) -> Result<(), AppError> {
        conn.execute(
            "DELETE FROM config_items WHERE environment = ?1",
            params![environment],
        )?;
        for (group, items) in [
            ("provider", &config.providers),
            ("skill", &config.skills),
            ("rule", &config.rules),
            ("context", &config.context),
        ] {
            for item in items {
                conn.execute(
                    "INSERT INTO config_items (environment, group_name, name, value, secret) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![environment, group, item.name, item.value, item.secret],
                )?;
            }
        }
        Ok(())
    }

    pub fn update_config(
        &self,
        environment: &str,
        config: AgentConfig,
    ) -> Result<Environment, AppError> {
        let mut conn = self.lock()?;
        if !Self::exists(&conn, environment)? {
            return Err(AppError::BadRequest("environment not found"));
        }
        let transaction = conn.transaction()?;
        Self::write_config(&transaction, environment, &config)?;
        transaction.execute(
            "UPDATE environments SET config_version = config_version + 1, sync_status = '待同步' WHERE name = ?1",
            params![environment],
        )?;
        transaction.commit()?;
        Self::load(&conn, environment)
    }

    pub fn copy_config(&self, environment: &str, source: String) -> Result<Environment, AppError> {
        let mut conn = self.lock()?;
        if !Self::exists(&conn, &source)? {
            return Err(AppError::BadRequest("source environment not found"));
        }
        if !Self::exists(&conn, environment)? {
            return Err(AppError::BadRequest("environment not found"));
        }
        let config = Self::load_config(&conn, &source)?;
        let transaction = conn.transaction()?;
        Self::write_config(&transaction, environment, &config)?;
        transaction.execute(
            "UPDATE environments SET config_version = config_version + 1, sync_status = '待同步' WHERE name = ?1",
            params![environment],
        )?;
        transaction.commit()?;
        Self::load(&conn, environment)
    }

    pub fn sync(&self, environment: &str) -> Result<Environment, AppError> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|error| AppError::Internal(error.to_string()))?
            .as_secs();
        let conn = self.lock()?;
        let updated = conn.execute(
            "UPDATE environments SET sync_status = '已同步', synced_at = ?2 WHERE name = ?1",
            params![environment, now],
        )?;
        if updated == 0 {
            return Err(AppError::BadRequest("environment not found"));
        }
        Self::load(&conn, environment)
    }
}

pub async fn list(
    State(state): State<EnvironmentState>,
) -> Result<Json<Vec<Environment>>, AppError> {
    Ok(Json(state.list()?))
}

pub async fn create(
    State(state): State<EnvironmentState>,
    Json(request): Json<EnvironmentCreateRequest>,
) -> Result<Json<Environment>, AppError> {
    Ok(Json(state.create(request.name)?))
}

pub async fn rename(
    State(state): State<EnvironmentState>,
    axum::extract::Path(name): axum::extract::Path<String>,
    Json(request): Json<EnvironmentRenameRequest>,
) -> Result<Json<Environment>, AppError> {
    Ok(Json(state.rename(&name, request.name)?))
}

pub async fn copy(
    State(state): State<EnvironmentState>,
    axum::extract::Path(name): axum::extract::Path<String>,
    Json(request): Json<EnvironmentCopyRequest>,
) -> Result<Json<Environment>, AppError> {
    Ok(Json(state.copy(&name, request.name)?))
}

pub async fn add_resource(
    State(state): State<EnvironmentState>,
    axum::extract::Path(name): axum::extract::Path<String>,
    Json(request): Json<ResourceRequest>,
) -> Result<Json<Resource>, AppError> {
    Ok(Json(state.add_resource(&name, request)?))
}

pub async fn update_resource(
    State(state): State<EnvironmentState>,
    axum::extract::Path((name, id)): axum::extract::Path<(String, u64)>,
    Json(request): Json<ResourceRequest>,
) -> Result<Json<Resource>, AppError> {
    Ok(Json(state.update_resource(&name, id, request)?))
}

pub async fn grant_resource(
    State(state): State<EnvironmentState>,
    axum::extract::Path((name, id)): axum::extract::Path<(String, u64)>,
    Json(request): Json<ResourceGrantRequest>,
) -> Result<Json<Resource>, AppError> {
    Ok(Json(state.grant_resource(&name, id, &request.task_id)?))
}

pub async fn resource_access(
    State(state): State<EnvironmentState>,
    axum::extract::Path((name, id)): axum::extract::Path<(String, u64)>,
    axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>,
) -> Result<Json<serde_json::Value>, AppError> {
    let task_id = query.get("task").map(String::as_str).unwrap_or("");
    let allowed = state.resource_access(&name, id, task_id)?;
    Ok(Json(serde_json::json!({ "allowed": allowed })))
}

pub async fn update_config(
    State(state): State<EnvironmentState>,
    axum::extract::Path(name): axum::extract::Path<String>,
    Json(request): Json<AgentConfig>,
) -> Result<Json<Environment>, AppError> {
    Ok(Json(state.update_config(&name, request)?))
}

pub async fn copy_config(
    State(state): State<EnvironmentState>,
    axum::extract::Path(name): axum::extract::Path<String>,
    Json(request): Json<ConfigCopyRequest>,
) -> Result<Json<Environment>, AppError> {
    Ok(Json(state.copy_config(&name, request.source)?))
}

pub async fn sync(
    State(state): State<EnvironmentState>,
    axum::extract::Path(name): axum::extract::Path<String>,
) -> Result<Json<Environment>, AppError> {
    Ok(Json(state.sync(&name)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> EnvironmentState {
        EnvironmentState::from_connection(Connection::open_in_memory().unwrap()).unwrap()
    }

    fn request() -> ResourceRequest {
        ResourceRequest {
            name: "staging-mysql".to_string(),
            address: "mysql://db".to_string(),
            mcp: true,
            mode: "只读".to_string(),
            fd_sensitive: false,
            fd_task_grants: String::new(),
        }
    }

    #[test]
    fn environment_crud_and_snapshot_copy_keep_boundaries() {
        let state = state();
        state.create("主环境".to_string()).unwrap();
        state.create("主环境".to_string()).unwrap_err();
        state.create(String::new()).unwrap_err();
        let resource = state.add_resource("主环境", request()).unwrap();
        assert_eq!(resource.id, 1);
        assert!(!resource.fd_sensitive);
        assert!(state.resource_access("主环境", 1, "#42").unwrap());
        let sensitive = state
            .add_resource(
                "主环境",
                ResourceRequest {
                    fd_sensitive: true,
                    ..request()
                },
            )
            .unwrap();
        assert!(!state
            .resource_access("主环境", sensitive.id, "#42")
            .unwrap());
        let granted = state.grant_resource("主环境", sensitive.id, "#42").unwrap();
        assert_eq!(granted.fd_task_grants, "#42");
        assert!(state
            .resource_access("主环境", sensitive.id, "#42")
            .unwrap());
        assert!(!state
            .resource_access("主环境", sensitive.id, "#43")
            .unwrap());
        let second = state.grant_resource("主环境", sensitive.id, "#43").unwrap();
        assert_eq!(second.fd_task_grants, "#42,#43");
        assert!(state
            .resource_access("主环境", sensitive.id, "#42")
            .unwrap());
        assert!(state
            .resource_access("主环境", sensitive.id, "#43")
            .unwrap());
        assert!(!state
            .resource_access("主环境", sensitive.id, "#44")
            .unwrap());
        let deduped = state.grant_resource("主环境", sensitive.id, "#42").unwrap();
        assert_eq!(deduped.fd_task_grants, "#42,#43");
        assert!(state
            .grant_resource("主环境", sensitive.id, "#45,#46")
            .is_err());
        assert!(state.grant_resource("主环境", 999, "#42").is_err());
        assert!(state.grant_resource("主环境", sensitive.id, "").is_err());
        assert!(state.resource_access("主环境", 999, "#42").is_err());
        state
            .add_resource(
                "主环境",
                ResourceRequest {
                    name: String::new(),
                    ..request()
                },
            )
            .unwrap_err();
        state
            .add_resource(
                "主环境",
                ResourceRequest {
                    mode: "危险".to_string(),
                    ..request()
                },
            )
            .unwrap_err();
        state.add_resource("缺失", request()).unwrap_err();
        let updated = state
            .update_resource(
                "主环境",
                resource.id,
                ResourceRequest {
                    name: "staging-mysql-2".to_string(),
                    ..request()
                },
            )
            .unwrap();
        assert_eq!(updated.name, "staging-mysql-2");
        state.update_resource("主环境", 999, request()).unwrap_err();
        let copy = state.copy("主环境", "复制环境".to_string()).unwrap();
        assert_eq!(copy.resources.len(), 2);
        assert!(copy.nodes.is_empty());
        assert!(copy.agents.is_empty());
        assert_eq!(copy.config_version, 1);
        assert_eq!(copy.sync_status, "待同步");
        state.copy("主环境", "复制环境".to_string()).unwrap_err();
        state.copy("缺失", "其它".to_string()).unwrap_err();
        state.copy("主环境", String::new()).unwrap_err();
        let renamed = state.rename("复制环境", "快照环境".to_string()).unwrap();
        assert_eq!(renamed.name, "快照环境");
        state.rename("缺失", "其它".to_string()).unwrap_err();
        state.rename("快照环境", "主环境".to_string()).unwrap_err();
        state.rename("快照环境", String::new()).unwrap_err();
        assert_eq!(state.list().unwrap().len(), 2);
    }

    #[test]
    fn config_copy_and_sync_update_visible_state() {
        let state = state();
        state.create("源".to_string()).unwrap();
        state.create("目标".to_string()).unwrap();
        let config = AgentConfig {
            providers: vec![ConfigItem {
                name: "openai".to_string(),
                value: "https://example.invalid".to_string(),
                secret: false,
            }],
            skills: Vec::new(),
            rules: Vec::new(),
            context: Vec::new(),
        };
        let updated = state.update_config("源", config.clone()).unwrap();
        assert_eq!(updated.config, config);
        assert_eq!(updated.config_version, 2);
        state.update_config("缺失", config.clone()).unwrap_err();
        let copied = state.copy_config("目标", "源".to_string()).unwrap();
        assert_eq!(copied.config, config);
        assert_eq!(copied.config_version, 2);
        state.copy_config("缺失", "源".to_string()).unwrap_err();
        state.copy_config("目标", "缺失".to_string()).unwrap_err();
        let synced = state.sync("目标").unwrap();
        assert_eq!(synced.sync_status, "已同步");
        assert!(synced.synced_at > 0);
        state.sync("缺失").unwrap_err();
    }

    #[test]
    fn grants_are_normalized_and_not_copied_with_snapshots() {
        let state = state();
        state.create("主环境".to_string()).unwrap();
        state
            .add_resource(
                "主环境",
                ResourceRequest {
                    fd_task_grants: " #42 , #43 ".to_string(),
                    ..request()
                },
            )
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
            .unwrap();
        assert_eq!(updated.fd_task_grants, "#43");
        let copy = state.copy("主环境", "复制环境".to_string()).unwrap();
        assert!(copy
            .resources
            .iter()
            .all(|resource| resource.fd_task_grants.is_empty()));
    }

    #[test]
    fn rename_moves_bound_projects() {
        let state = state();
        state.create("主环境".to_string()).unwrap();
        {
            let conn = state.lock().unwrap();
            conn.execute(
                "INSERT INTO projects (name, environment, archived) VALUES ('Demo', '主环境', 0)",
                [],
            )
            .unwrap();
        }
        state.rename("主环境", "新环境".to_string()).unwrap();
        let conn = state.lock().unwrap();
        let environment: String = conn
            .query_row(
                "SELECT environment FROM projects WHERE name = 'Demo'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(environment, "新环境");
    }

    #[test]
    fn secret_config_blocks_environment_copy() {
        let state = state();
        state.create("源".to_string()).unwrap();
        state.create("目标".to_string()).unwrap();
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
        state.update_config("源", config).unwrap();
        state.copy("源", "复制".to_string()).unwrap_err();
    }
}
