//! Global objects and settings of the chat-first model: tags, model providers
//! (with encrypted credentials), skills, user preferences, approval rules and
//! Hub settings (default environment and remembered session choices).

use crate::api::AppError;
use crate::crypto::{credential_hint, CredentialCipher};
use axum::extract::{Path, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

const TAG_NAME_REQUIRED: &str = "标签名称不能为空";
const PROVIDER_NAME_REQUIRED: &str = "提供商名称不能为空";
const SKILL_NAME_REQUIRED: &str = "技能名称不能为空";
const SKILL_BODY_REQUIRED: &str = "技能内容不能为空";
const PREFERENCE_TEXT_REQUIRED: &str = "偏好内容不能为空";
const RULE_ACTION_REQUIRED: &str = "批准规则的动作不能为空";

fn bad(message: impl Into<String>) -> AppError {
    AppError::InvalidRequest(message.into())
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Tag {
    pub name: String,
    pub environments: Vec<String>,
    pub node_selector: String,
    pub defaults: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct TagRequest {
    pub name: String,
    #[serde(default)]
    pub environments: Vec<String>,
    #[serde(default)]
    pub node_selector: String,
    #[serde(default)]
    pub defaults: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Provider {
    pub name: String,
    pub endpoint: String,
    pub default_model: String,
    pub models: Vec<String>,
    pub credential_hint: String,
    pub has_credential: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ProviderRequest {
    pub name: String,
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub default_model: String,
    #[serde(default)]
    pub models: Vec<String>,
    /// Write-only: never returned by any read endpoint.
    #[serde(default)]
    pub credential: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    pub body: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SkillRequest {
    pub name: String,
    #[serde(default)]
    pub body: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Preference {
    pub id: u64,
    pub tag: String,
    pub text: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct PreferenceRequest {
    #[serde(default)]
    pub tag: String,
    pub text: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ApprovalRule {
    pub id: u64,
    pub environment: String,
    pub action: String,
    pub condition: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ApprovalRuleRequest {
    pub environment: String,
    pub action: String,
    #[serde(default)]
    pub condition: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

fn default_enabled() -> bool {
    true
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct LastSessionChoices {
    #[serde(default)]
    pub agent: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub tag: String,
    #[serde(default)]
    pub node: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct HubSettings {
    pub default_environment: String,
    pub last_choices: LastSessionChoices,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SettingsUpdateRequest {
    #[serde(default)]
    pub default_environment: Option<String>,
}

#[derive(Clone)]
pub struct ObjectStore {
    pool: SqlitePool,
    cipher: CredentialCipher,
}

pub(crate) fn normalize_tag_name(raw: &str) -> String {
    raw.trim().trim_start_matches('#').trim().to_string()
}

fn validate_plain_name(raw: &str, required: &'static str) -> Result<String, AppError> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(AppError::BadRequest(required));
    }
    if name.len() > 128 || name.contains(char::is_control) {
        return Err(bad("名称过长或包含控制字符"));
    }
    Ok(name.to_string())
}

fn validate_models(models: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for model in models {
        let trimmed = model.trim();
        if !trimmed.is_empty() && !out.contains(&trimmed.to_string()) {
            out.push(trimmed.to_string());
        }
    }
    out
}

async fn environment_exists(pool: &SqlitePool, name: &str) -> Result<bool, AppError> {
    let found: Option<i64> = sqlx::query_scalar("SELECT 1 FROM environments WHERE name = ?1")
        .bind(name)
        .fetch_optional(pool)
        .await?;
    Ok(found.is_some())
}

pub(crate) fn tag_from_row(row: &sqlx::sqlite::SqliteRow) -> Result<Tag, AppError> {
    let environments: String = row.get(1);
    Ok(Tag {
        name: row.get(0),
        environments: serde_json::from_str(&environments).map_err(crate::api::internal_error)?,
        node_selector: row.get(2),
        defaults: row.get(3),
    })
}

pub(crate) fn provider_from_row(row: &sqlx::sqlite::SqliteRow) -> Result<Provider, AppError> {
    let models: String = row.get(3);
    let hint: String = row.get(4);
    Ok(Provider {
        name: row.get(0),
        endpoint: row.get(1),
        default_model: row.get(2),
        models: serde_json::from_str(&models).map_err(crate::api::internal_error)?,
        credential_hint: hint.clone(),
        has_credential: !hint.is_empty(),
    })
}

impl ObjectStore {
    pub fn from_pool_in_dir(
        pool: SqlitePool,
        data_dir: &std::path::Path,
    ) -> Result<Self, AppError> {
        let cipher = CredentialCipher::from_data_dir(data_dir)?;
        Ok(Self { pool, cipher })
    }

    #[cfg(test)]
    pub fn with_cipher(pool: SqlitePool, cipher: CredentialCipher) -> Self {
        Self { pool, cipher }
    }

    pub(crate) async fn list_tags(&self) -> Result<Vec<Tag>, AppError> {
        let rows = sqlx::query(
            "SELECT name, environments, node_selector, defaults FROM tags ORDER BY name",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(tag_from_row).collect()
    }

    pub(crate) async fn create_tag(&self, request: TagRequest) -> Result<Tag, AppError> {
        let name = normalize_tag_name(&request.name);
        if name.is_empty() {
            return Err(AppError::BadRequest(TAG_NAME_REQUIRED));
        }
        if name.len() > 64 || name.contains(char::is_control) {
            return Err(bad("标签名称过长或包含控制字符"));
        }
        let existing: Option<i64> = sqlx::query_scalar("SELECT 1 FROM tags WHERE name = ?1")
            .bind(&name)
            .fetch_optional(&self.pool)
            .await?;
        if existing.is_some() {
            return Err(bad(format!("标签 {name} 已存在")));
        }
        let mut envs: Vec<String> = Vec::new();
        for env in &request.environments {
            let trimmed = env.trim();
            if trimmed.is_empty() {
                return Err(bad("标签的环境名称不能为空"));
            }
            if !environment_exists(&self.pool, trimmed).await? {
                return Err(bad(format!("环境 {trimmed} 不存在")));
            }
            if !envs.contains(&trimmed.to_string()) {
                envs.push(trimmed.to_string());
            }
        }
        let body = serde_json::to_string(&envs).map_err(crate::api::internal_error)?;
        sqlx::query("INSERT INTO tags (name, environments, node_selector, defaults) VALUES (?1, ?2, ?3, ?4)")
            .bind(&name)
            .bind(body)
            .bind(request.node_selector.trim())
            .bind(request.defaults.trim())
            .execute(&self.pool)
            .await?;
        self.get_tag(&name).await
    }

    async fn get_tag(&self, name: &str) -> Result<Tag, AppError> {
        let row = sqlx::query(
            "SELECT name, environments, node_selector, defaults FROM tags WHERE name = ?1",
        )
        .bind(name)
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref()
            .map(tag_from_row)
            .transpose()?
            .ok_or_else(|| bad(format!("标签 {name} 不存在")))
    }

    pub(crate) async fn update_tag(
        &self,
        name: &str,
        request: TagRequest,
    ) -> Result<Tag, AppError> {
        let normalized = normalize_tag_name(name);
        let mut updated = self.get_tag(&normalized).await?;
        let mut envs: Vec<String> = Vec::new();
        for env in &request.environments {
            let trimmed = env.trim();
            if trimmed.is_empty() {
                return Err(bad("标签的环境名称不能为空"));
            }
            if !environment_exists(&self.pool, trimmed).await? {
                return Err(bad(format!("环境 {trimmed} 不存在")));
            }
            if !envs.contains(&trimmed.to_string()) {
                envs.push(trimmed.to_string());
            }
        }
        updated.environments = envs;
        updated.node_selector = request.node_selector.trim().to_string();
        updated.defaults = request.defaults.trim().to_string();
        let body = serde_json::to_string(&updated.environments).map_err(crate::api::internal_error)?;
        sqlx::query(
            "UPDATE tags SET environments = ?2, node_selector = ?3, defaults = ?4 WHERE name = ?1",
        )
        .bind(&normalized)
        .bind(body)
        .bind(&updated.node_selector)
        .bind(&updated.defaults)
        .execute(&self.pool)
        .await?;
        self.get_tag(&normalized).await
    }

    pub(crate) async fn delete_tag(&self, name: &str) -> Result<(), AppError> {
        let normalized = normalize_tag_name(name);
        let removed = sqlx::query("DELETE FROM tags WHERE name = ?1")
            .bind(&normalized)
            .execute(&self.pool)
            .await?
            .rows_affected();
        if removed == 0 {
            return Err(bad(format!("标签 {normalized} 不存在")));
        }
        Ok(())
    }

    pub(crate) async fn list_providers(&self) -> Result<Vec<Provider>, AppError> {
        let rows = sqlx::query("SELECT name, endpoint, default_model, models, credential_hint FROM providers ORDER BY name")
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(provider_from_row).collect()
    }

    async fn get_provider(&self, name: &str) -> Result<Provider, AppError> {
        let row = sqlx::query("SELECT name, endpoint, default_model, models, credential_hint FROM providers WHERE name = ?1")
            .bind(name)
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref()
            .map(provider_from_row)
            .transpose()?
            .ok_or_else(|| bad(format!("提供商 {name} 不存在")))
    }

    pub(crate) async fn create_provider(
        &self,
        request: ProviderRequest,
    ) -> Result<Provider, AppError> {
        let name = validate_plain_name(&request.name, PROVIDER_NAME_REQUIRED)?;
        let endpoint = request.endpoint.trim();
        if endpoint.is_empty() {
            return Err(bad("提供商端点不能为空"));
        }
        let existing: Option<i64> = sqlx::query_scalar("SELECT 1 FROM providers WHERE name = ?1")
            .bind(&name)
            .fetch_optional(&self.pool)
            .await?;
        if existing.is_some() {
            return Err(bad(format!("提供商 {name} 已存在")));
        }
        let (encrypted, hint) = self.seal_credential(request.credential.as_deref())?;
        let models = validate_models(&request.models);
        let models_json = serde_json::to_string(&models).map_err(crate::api::internal_error)?;
        sqlx::query("INSERT INTO providers (name, endpoint, default_model, models, credential_enc, credential_hint) VALUES (?1, ?2, ?3, ?4, ?5, ?6)")
            .bind(&name)
            .bind(endpoint)
            .bind(request.default_model.trim())
            .bind(models_json)
            .bind(encrypted)
            .bind(hint)
            .execute(&self.pool)
            .await?;
        self.get_provider(&name).await
    }

    fn seal_credential(&self, credential: Option<&str>) -> Result<(String, String), AppError> {
        match credential.map(str::trim).filter(|value| !value.is_empty()) {
            Some(value) => {
                let sealed = self.cipher.encrypt(value)?;
                Ok((sealed, credential_hint(value)))
            }
            None => Ok((String::new(), String::new())),
        }
    }

    pub(crate) async fn update_provider(
        &self,
        name: &str,
        request: ProviderRequest,
    ) -> Result<Provider, AppError> {
        self.get_provider(name).await?;
        let endpoint = request.endpoint.trim();
        if endpoint.is_empty() {
            return Err(bad("提供商端点不能为空"));
        }
        let models = validate_models(&request.models);
        let models_json = serde_json::to_string(&models).map_err(crate::api::internal_error)?;
        match request.credential.as_deref().map(str::trim) {
            // None or an empty string keeps the stored credential so editing
            // endpoint/models from a masked page never wipes the secret.
            None | Some("") => {
                sqlx::query("UPDATE providers SET endpoint = ?2, default_model = ?3, models = ?4 WHERE name = ?1")
                    .bind(name)
                    .bind(endpoint)
                    .bind(request.default_model.trim())
                    .bind(models_json)
                    .execute(&self.pool)
                    .await?;
            }
            Some(value) => {
                let (sealed, hint) = self.seal_credential(Some(value))?;
                sqlx::query("UPDATE providers SET endpoint = ?2, default_model = ?3, models = ?4, credential_enc = ?5, credential_hint = ?6 WHERE name = ?1")
                    .bind(name)
                    .bind(endpoint)
                    .bind(request.default_model.trim())
                    .bind(models_json)
                    .bind(sealed)
                    .bind(hint)
                    .execute(&self.pool)
                    .await?;
            }
        }
        self.get_provider(name).await
    }

    pub(crate) async fn delete_provider(&self, name: &str) -> Result<(), AppError> {
        let removed = sqlx::query("DELETE FROM providers WHERE name = ?1")
            .bind(name)
            .execute(&self.pool)
            .await?
            .rows_affected();
        if removed == 0 {
            return Err(bad(format!("提供商 {name} 不存在")));
        }
        Ok(())
    }

    pub(crate) async fn list_skills(&self) -> Result<Vec<Skill>, AppError> {
        Ok(
            sqlx::query_as::<_, (String, String)>("SELECT name, body FROM skills ORDER BY name")
                .fetch_all(&self.pool)
                .await?
                .into_iter()
                .map(|(name, body)| Skill { name, body })
                .collect(),
        )
    }

    pub(crate) async fn create_skill(&self, request: SkillRequest) -> Result<Skill, AppError> {
        let name = validate_plain_name(&request.name, SKILL_NAME_REQUIRED)?;
        let body = request.body.trim();
        if body.is_empty() {
            return Err(AppError::BadRequest(SKILL_BODY_REQUIRED));
        }
        let existing: Option<i64> = sqlx::query_scalar("SELECT 1 FROM skills WHERE name = ?1")
            .bind(&name)
            .fetch_optional(&self.pool)
            .await?;
        if existing.is_some() {
            return Err(bad(format!("技能 {name} 已存在")));
        }
        sqlx::query("INSERT INTO skills (name, body) VALUES (?1, ?2)")
            .bind(&name)
            .bind(body)
            .execute(&self.pool)
            .await?;
        Ok(Skill {
            name,
            body: body.to_string(),
        })
    }

    pub(crate) async fn update_skill(
        &self,
        name: &str,
        request: SkillRequest,
    ) -> Result<Skill, AppError> {
        let body = request.body.trim();
        if body.is_empty() {
            return Err(AppError::BadRequest(SKILL_BODY_REQUIRED));
        }
        let updated = sqlx::query("UPDATE skills SET body = ?2 WHERE name = ?1")
            .bind(name)
            .bind(body)
            .execute(&self.pool)
            .await?
            .rows_affected();
        if updated == 0 {
            return Err(bad(format!("技能 {name} 不存在")));
        }
        Ok(Skill {
            name: name.to_string(),
            body: body.to_string(),
        })
    }

    pub(crate) async fn delete_skill(&self, name: &str) -> Result<(), AppError> {
        let removed = sqlx::query("DELETE FROM skills WHERE name = ?1")
            .bind(name)
            .execute(&self.pool)
            .await?
            .rows_affected();
        if removed == 0 {
            return Err(bad(format!("技能 {name} 不存在")));
        }
        Ok(())
    }

    pub(crate) async fn list_preferences(&self) -> Result<Vec<Preference>, AppError> {
        let rows = sqlx::query("SELECT id, tag, text FROM preferences ORDER BY id")
            .fetch_all(&self.pool)
            .await?;
        Ok(rows
            .into_iter()
            .map(|row| Preference {
                id: row.get::<i64, _>(0) as u64,
                tag: row.get(1),
                text: row.get(2),
            })
            .collect())
    }

    pub(crate) async fn create_preference(
        &self,
        request: PreferenceRequest,
    ) -> Result<Preference, AppError> {
        let text = request.text.trim();
        if text.is_empty() {
            return Err(AppError::BadRequest(PREFERENCE_TEXT_REQUIRED));
        }
        let id: i64 =
            sqlx::query_scalar("INSERT INTO preferences (tag, text) VALUES (?1, ?2) RETURNING id")
                .bind(request.tag.trim())
                .bind(text)
                .fetch_one(&self.pool)
                .await?;
        Ok(Preference {
            id: id as u64,
            tag: request.tag.trim().to_string(),
            text: text.to_string(),
        })
    }

    pub(crate) async fn update_preference(
        &self,
        id: u64,
        request: PreferenceRequest,
    ) -> Result<Preference, AppError> {
        let text = request.text.trim();
        if text.is_empty() {
            return Err(AppError::BadRequest(PREFERENCE_TEXT_REQUIRED));
        }
        let updated = sqlx::query("UPDATE preferences SET tag = ?2, text = ?3 WHERE id = ?1")
            .bind(id as i64)
            .bind(request.tag.trim())
            .bind(text)
            .execute(&self.pool)
            .await?
            .rows_affected();
        if updated == 0 {
            return Err(bad(format!("偏好 {id} 不存在")));
        }
        Ok(Preference {
            id,
            tag: request.tag.trim().to_string(),
            text: text.to_string(),
        })
    }

    pub(crate) async fn delete_preference(&self, id: u64) -> Result<(), AppError> {
        let removed = sqlx::query("DELETE FROM preferences WHERE id = ?1")
            .bind(id as i64)
            .execute(&self.pool)
            .await?
            .rows_affected();
        if removed == 0 {
            return Err(bad(format!("偏好 {id} 不存在")));
        }
        Ok(())
    }

    pub(crate) async fn list_approval_rules(
        &self,
        environment: Option<&str>,
    ) -> Result<Vec<ApprovalRule>, AppError> {
        let rows = match environment {
            Some(env) => {
                sqlx::query("SELECT id, environment, action, condition, enabled FROM approval_rules WHERE environment = ?1 ORDER BY id")
                    .bind(env)
                    .fetch_all(&self.pool)
                    .await?
            }
            None => {
                sqlx::query("SELECT id, environment, action, condition, enabled FROM approval_rules ORDER BY id")
                    .fetch_all(&self.pool)
                    .await?
            }
        };
        Ok(rows
            .into_iter()
            .map(|row| ApprovalRule {
                id: row.get::<i64, _>(0) as u64,
                environment: row.get(1),
                action: row.get(2),
                condition: row.get(3),
                enabled: row.get::<i64, _>(4) != 0,
            })
            .collect())
    }

    pub(crate) async fn create_approval_rule(
        &self,
        request: ApprovalRuleRequest,
    ) -> Result<ApprovalRule, AppError> {
        let env = request.environment.trim();
        let action = request.action.trim();
        if action.is_empty() {
            return Err(AppError::BadRequest(RULE_ACTION_REQUIRED));
        }
        if !environment_exists(&self.pool, env).await? {
            return Err(bad(format!("环境 {env} 不存在")));
        }
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO approval_rules (environment, action, condition, enabled) VALUES (?1, ?2, ?3, ?4) RETURNING id",
        )
        .bind(env)
        .bind(action)
        .bind(request.condition.trim())
        .bind(request.enabled)
        .fetch_one(&self.pool)
        .await?;
        Ok(ApprovalRule {
            id: id as u64,
            environment: env.to_string(),
            action: action.to_string(),
            condition: request.condition.trim().to_string(),
            enabled: request.enabled,
        })
    }

    pub(crate) async fn delete_approval_rule(&self, id: u64) -> Result<(), AppError> {
        let removed = sqlx::query("DELETE FROM approval_rules WHERE id = ?1")
            .bind(id as i64)
            .execute(&self.pool)
            .await?
            .rows_affected();
        if removed == 0 {
            return Err(bad(format!("批准规则 {id} 不存在")));
        }
        Ok(())
    }

    pub(crate) async fn settings(&self) -> Result<HubSettings, AppError> {
        read_settings(&self.pool).await
    }

    pub(crate) async fn update_settings(
        &self,
        request: SettingsUpdateRequest,
    ) -> Result<HubSettings, AppError> {
        if let Some(env) = request.default_environment {
            let env = env.trim();
            if !env.is_empty() && !environment_exists(&self.pool, env).await? {
                return Err(bad(format!("环境 {env} 不存在")));
            }
            sqlx::query(
                "INSERT INTO settings (key, value) VALUES ('default_environment', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            )
            .bind(env)
            .execute(&self.pool)
            .await?;
        }
        self.settings().await
    }

    pub(crate) fn cipher(&self) -> CredentialCipher {
        self.cipher.clone()
    }

    #[cfg(test)]
    pub(crate) async fn raw_provider_credential(
        &self,
        name: &str,
    ) -> Result<Option<String>, AppError> {
        let enc: Option<String> =
            sqlx::query_scalar("SELECT credential_enc FROM providers WHERE name = ?1")
                .bind(name)
                .fetch_optional(&self.pool)
                .await?;
        let encrypted = enc.unwrap_or_default();
        if encrypted.is_empty() {
            Ok(None)
        } else {
            self.cipher.decrypt(&encrypted).map(Some)
        }
    }
}

pub(crate) async fn read_settings(pool: &SqlitePool) -> Result<HubSettings, AppError> {
    let stored_env: Option<String> =
        sqlx::query_scalar("SELECT value FROM settings WHERE key = 'default_environment'")
            .fetch_optional(pool)
            .await?;
    let mut default_environment = stored_env.unwrap_or_default();
    if !default_environment.is_empty()
        && !crate::environments::EnvironmentState::exists(pool, &default_environment).await?
    {
        default_environment.clear();
    }
    if default_environment.is_empty() {
        let environments: Vec<String> =
            sqlx::query_scalar("SELECT name FROM environments ORDER BY name LIMIT 2")
                .fetch_all(pool)
                .await?;
        if environments.len() == 1 {
            default_environment = environments.into_iter().next().unwrap_or_default();
        }
    }
    let last_raw: Option<String> =
        sqlx::query_scalar("SELECT value FROM settings WHERE key = 'session_last_choices'")
            .fetch_optional(pool)
            .await?;
    let last_choices = match last_raw {
        Some(raw) => serde_json::from_str(&raw).map_err(crate::api::internal_error)?,
        None => LastSessionChoices::default(),
    };
    Ok(HubSettings {
        default_environment,
        last_choices,
    })
}

pub(crate) async fn list_tag_records(pool: &SqlitePool) -> Result<Vec<Tag>, AppError> {
    let rows =
        sqlx::query("SELECT name, environments, node_selector, defaults FROM tags ORDER BY name")
            .fetch_all(pool)
            .await?;
    rows.iter().map(tag_from_row).collect()
}

pub(crate) async fn list_provider_records(pool: &SqlitePool) -> Result<Vec<Provider>, AppError> {
    let rows = sqlx::query(
        "SELECT name, endpoint, default_model, models, credential_hint FROM providers ORDER BY name",
    )
    .fetch_all(pool)
    .await?;
    rows.iter().map(provider_from_row).collect()
}

pub(crate) async fn hub_settings(pool: &SqlitePool) -> Result<HubSettings, AppError> {
    read_settings(pool).await
}

pub async fn list_tags(State(store): State<ObjectStore>) -> Result<Json<Vec<Tag>>, AppError> {
    Ok(Json(store.list_tags().await?))
}

pub async fn create_tag(
    State(store): State<ObjectStore>,
    Json(request): Json<TagRequest>,
) -> Result<Json<Tag>, AppError> {
    Ok(Json(store.create_tag(request).await?))
}

pub async fn update_tag(
    State(store): State<ObjectStore>,
    Path(name): Path<String>,
    Json(request): Json<TagRequest>,
) -> Result<Json<Tag>, AppError> {
    Ok(Json(store.update_tag(&name, request).await?))
}

pub async fn delete_tag(
    State(store): State<ObjectStore>,
    Path(name): Path<String>,
) -> Result<Json<crate::api::OkResponse>, AppError> {
    store.delete_tag(&name).await?;
    Ok(Json(crate::api::OkResponse { ok: true }))
}

pub async fn list_providers(
    State(store): State<ObjectStore>,
) -> Result<Json<Vec<Provider>>, AppError> {
    Ok(Json(store.list_providers().await?))
}

pub async fn create_provider(
    State(store): State<ObjectStore>,
    Json(request): Json<ProviderRequest>,
) -> Result<Json<Provider>, AppError> {
    Ok(Json(store.create_provider(request).await?))
}

pub async fn update_provider(
    State(store): State<ObjectStore>,
    Path(name): Path<String>,
    Json(request): Json<ProviderRequest>,
) -> Result<Json<Provider>, AppError> {
    Ok(Json(store.update_provider(&name, request).await?))
}

pub async fn delete_provider(
    State(store): State<ObjectStore>,
    Path(name): Path<String>,
) -> Result<Json<crate::api::OkResponse>, AppError> {
    store.delete_provider(&name).await?;
    Ok(Json(crate::api::OkResponse { ok: true }))
}

pub async fn list_skills(State(store): State<ObjectStore>) -> Result<Json<Vec<Skill>>, AppError> {
    Ok(Json(store.list_skills().await?))
}

pub async fn create_skill(
    State(store): State<ObjectStore>,
    Json(request): Json<SkillRequest>,
) -> Result<Json<Skill>, AppError> {
    Ok(Json(store.create_skill(request).await?))
}

pub async fn update_skill(
    State(store): State<ObjectStore>,
    Path(name): Path<String>,
    Json(request): Json<SkillRequest>,
) -> Result<Json<Skill>, AppError> {
    Ok(Json(store.update_skill(&name, request).await?))
}

pub async fn delete_skill(
    State(store): State<ObjectStore>,
    Path(name): Path<String>,
) -> Result<Json<crate::api::OkResponse>, AppError> {
    store.delete_skill(&name).await?;
    Ok(Json(crate::api::OkResponse { ok: true }))
}

pub async fn list_preferences(
    State(store): State<ObjectStore>,
) -> Result<Json<Vec<Preference>>, AppError> {
    Ok(Json(store.list_preferences().await?))
}

pub async fn create_preference(
    State(store): State<ObjectStore>,
    Json(request): Json<PreferenceRequest>,
) -> Result<Json<Preference>, AppError> {
    Ok(Json(store.create_preference(request).await?))
}

pub async fn update_preference(
    State(store): State<ObjectStore>,
    Path(id): Path<u64>,
    Json(request): Json<PreferenceRequest>,
) -> Result<Json<Preference>, AppError> {
    Ok(Json(store.update_preference(id, request).await?))
}

pub async fn delete_preference(
    State(store): State<ObjectStore>,
    Path(id): Path<u64>,
) -> Result<Json<crate::api::OkResponse>, AppError> {
    store.delete_preference(id).await?;
    Ok(Json(crate::api::OkResponse { ok: true }))
}

#[derive(Debug, Deserialize)]
pub struct ApprovalRuleQuery {
    pub environment: Option<String>,
}

pub async fn list_approval_rules(
    State(store): State<ObjectStore>,
    axum::extract::Query(query): axum::extract::Query<ApprovalRuleQuery>,
) -> Result<Json<Vec<ApprovalRule>>, AppError> {
    Ok(Json(
        store
            .list_approval_rules(query.environment.as_deref())
            .await?,
    ))
}

pub async fn create_approval_rule(
    State(store): State<ObjectStore>,
    Json(request): Json<ApprovalRuleRequest>,
) -> Result<Json<ApprovalRule>, AppError> {
    Ok(Json(store.create_approval_rule(request).await?))
}

pub async fn delete_approval_rule(
    State(store): State<ObjectStore>,
    Path(id): Path<u64>,
) -> Result<Json<crate::api::OkResponse>, AppError> {
    store.delete_approval_rule(id).await?;
    Ok(Json(crate::api::OkResponse { ok: true }))
}

pub async fn get_settings(State(store): State<ObjectStore>) -> Result<Json<HubSettings>, AppError> {
    Ok(Json(store.settings().await?))
}

pub async fn update_settings(
    State(store): State<ObjectStore>,
    Json(request): Json<SettingsUpdateRequest>,
) -> Result<Json<HubSettings>, AppError> {
    Ok(Json(store.update_settings(request).await?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    async fn store() -> ObjectStore {
        let pool = crate::db::open_in_memory().await.unwrap();
        let cipher = CredentialCipher::new(&[9u8; 32]).unwrap();
        ObjectStore::with_cipher(pool, cipher)
    }

    async fn add_env(store: &ObjectStore, name: &str) {
        sqlx::query("INSERT INTO environments (name) VALUES (?1)")
            .bind(name)
            .execute(&store.pool)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn tag_crud_validates_names_uniqueness_and_environments() {
        let store = store().await;
        add_env(&store, "work").await;
        add_env(&store, "lab").await;
        let tag = store
            .create_tag(TagRequest {
                name: " #foundry ".to_string(),
                environments: vec!["work".to_string(), "work".to_string()],
                node_selector: "gpu".to_string(),
                defaults: "opencode".to_string(),
            })
            .await
            .unwrap();
        assert_eq!(tag.name, "foundry");
        assert_eq!(tag.environments, vec!["work".to_string()]);
        assert_eq!(store.list_tags().await.unwrap().len(), 1);

        assert!(store
            .create_tag(TagRequest {
                name: "foundry".to_string(),
                environments: Vec::new(),
                node_selector: String::new(),
                defaults: String::new(),
            })
            .await
            .is_err());
        assert!(store
            .create_tag(TagRequest {
                name: "#".to_string(),
                environments: Vec::new(),
                node_selector: String::new(),
                defaults: String::new(),
            })
            .await
            .is_err());
        assert!(store
            .update_tag(
                "foundry",
                TagRequest {
                    name: "x".to_string(),
                    environments: vec![" ".to_string()],
                    node_selector: String::new(),
                    defaults: String::new(),
                },
            )
            .await
            .is_err());
        assert!(store
            .create_tag(TagRequest {
                name: "a".repeat(65),
                environments: Vec::new(),
                node_selector: String::new(),
                defaults: String::new(),
            })
            .await
            .is_err());
        assert!(store
            .create_tag(TagRequest {
                name: "missing".to_string(),
                environments: vec!["nope".to_string()],
                node_selector: String::new(),
                defaults: String::new(),
            })
            .await
            .is_err());
        assert!(store
            .create_tag(TagRequest {
                name: "empty-env".to_string(),
                environments: vec!["".to_string()],
                node_selector: String::new(),
                defaults: String::new(),
            })
            .await
            .is_err());

        let updated = store
            .update_tag(
                "foundry",
                TagRequest {
                    name: "ignored".to_string(),
                    environments: vec!["lab".to_string(), "lab".to_string()],
                    node_selector: " arm ".to_string(),
                    defaults: " goose ".to_string(),
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.environments, vec!["lab".to_string()]);
        assert_eq!(updated.node_selector, "arm");
        assert_eq!(updated.defaults, "goose");
        assert!(store
            .update_tag(
                "missing",
                TagRequest {
                    name: "x".to_string(),
                    environments: Vec::new(),
                    node_selector: String::new(),
                    defaults: String::new(),
                },
            )
            .await
            .is_err());
        assert!(store
            .update_tag(
                "foundry",
                TagRequest {
                    name: "x".to_string(),
                    environments: vec!["nope".to_string()],
                    node_selector: String::new(),
                    defaults: String::new(),
                },
            )
            .await
            .is_err());
        assert!(store.delete_tag("missing").await.is_err());
        store.delete_tag("#foundry").await.unwrap();
        assert!(store.list_tags().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn provider_credentials_are_encrypted_and_masked() {
        let store = store().await;
        let secret = "sk-ant-super-secret-123456";
        let provider = store
            .create_provider(ProviderRequest {
                name: "Anthropic".to_string(),
                endpoint: "api.anthropic.com".to_string(),
                default_model: "claude-sonnet-4.5".to_string(),
                models: vec!["claude-sonnet-4.5".to_string(), "".to_string()],
                credential: Some(secret.to_string()),
            })
            .await
            .unwrap();
        assert!(provider.has_credential);
        assert_eq!(provider.credential_hint, "sk-… 已保存");
        assert_eq!(provider.models, vec!["claude-sonnet-4.5".to_string()]);

        let raw: String =
            sqlx::query_scalar("SELECT credential_enc FROM providers WHERE name = 'Anthropic'")
                .fetch_one(&store.pool)
                .await
                .unwrap();
        assert!(raw.starts_with("v1:"));
        assert!(!raw.contains(secret));
        let listed = serde_json::to_string(&store.list_providers().await.unwrap()).unwrap();
        assert!(!listed.contains(secret));
        assert_eq!(
            store
                .raw_provider_credential("Anthropic")
                .await
                .unwrap()
                .as_deref(),
            Some(secret)
        );

        // Editing without a credential keeps the saved secret.
        let updated = store
            .update_provider(
                "Anthropic",
                ProviderRequest {
                    name: "Anthropic".to_string(),
                    endpoint: "https://api.anthropic.com".to_string(),
                    default_model: "claude-opus-4".to_string(),
                    models: vec!["claude-opus-4".to_string()],
                    credential: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.default_model, "claude-opus-4");
        assert_eq!(
            store
                .raw_provider_credential("Anthropic")
                .await
                .unwrap()
                .as_deref(),
            Some(secret)
        );
        store
            .update_provider(
                "Anthropic",
                ProviderRequest {
                    name: "Anthropic".to_string(),
                    endpoint: "api.anthropic.com".to_string(),
                    default_model: String::new(),
                    models: Vec::new(),
                    credential: Some("   ".to_string()),
                },
            )
            .await
            .unwrap();
        assert_eq!(
            store
                .raw_provider_credential("Anthropic")
                .await
                .unwrap()
                .as_deref(),
            Some(secret)
        );

        let replaced = store
            .update_provider(
                "Anthropic",
                ProviderRequest {
                    name: "Anthropic".to_string(),
                    endpoint: "api.anthropic.com".to_string(),
                    default_model: String::new(),
                    models: Vec::new(),
                    credential: Some("sk-new-secret".to_string()),
                },
            )
            .await
            .unwrap();
        assert_eq!(replaced.credential_hint, "sk-… 已保存");
        assert_eq!(
            store
                .raw_provider_credential("Anthropic")
                .await
                .unwrap()
                .as_deref(),
            Some("sk-new-secret")
        );

        assert!(store
            .create_provider(ProviderRequest {
                name: "Anthropic".to_string(),
                endpoint: "x".to_string(),
                default_model: String::new(),
                models: Vec::new(),
                credential: None,
            })
            .await
            .is_err());
        assert!(store
            .create_provider(ProviderRequest {
                name: "".to_string(),
                endpoint: "x".to_string(),
                default_model: String::new(),
                models: Vec::new(),
                credential: None,
            })
            .await
            .is_err());
        assert!(store
            .create_provider(ProviderRequest {
                name: "Bad".to_string(),
                endpoint: " ".to_string(),
                default_model: String::new(),
                models: Vec::new(),
                credential: None,
            })
            .await
            .is_err());
        assert!(
            !store
                .create_provider(ProviderRequest {
                    name: "NoCred".to_string(),
                    endpoint: "localhost:11434".to_string(),
                    default_model: "qwen".to_string(),
                    models: vec!["qwen".to_string()],
                    credential: None,
                })
                .await
                .unwrap()
                .has_credential
        );
        assert!(store
            .create_provider(ProviderRequest {
                name: "a".repeat(129),
                endpoint: "e".to_string(),
                default_model: String::new(),
                models: Vec::new(),
                credential: None,
            })
            .await
            .is_err());
        assert_eq!(store.raw_provider_credential("NoCred").await.unwrap(), None);
        assert_eq!(
            store.raw_provider_credential("Missing").await.unwrap(),
            None
        );
        assert!(store
            .update_provider(
                "Missing",
                ProviderRequest {
                    name: "x".to_string(),
                    endpoint: "x".to_string(),
                    default_model: String::new(),
                    models: Vec::new(),
                    credential: Some("new".to_string()),
                },
            )
            .await
            .is_err());
        assert!(store
            .update_provider(
                "Anthropic",
                ProviderRequest {
                    name: "x".to_string(),
                    endpoint: "".to_string(),
                    default_model: String::new(),
                    models: Vec::new(),
                    credential: None,
                },
            )
            .await
            .is_err());
        assert!(store.delete_provider("Missing").await.is_err());
        store.delete_provider("Anthropic").await.unwrap();
    }

    #[tokio::test]
    async fn skills_preferences_and_rules_crud_and_validation() {
        let store = store().await;
        add_env(&store, "work").await;
        let skill = store
            .create_skill(SkillRequest {
                name: "rust-review".to_string(),
                body: "按仓库约定审 Rust 改动".to_string(),
            })
            .await
            .unwrap();
        assert_eq!(skill.name, "rust-review");
        assert_eq!(store.list_skills().await.unwrap().len(), 1);
        assert!(store
            .create_skill(SkillRequest {
                name: "rust-review".to_string(),
                body: "x".to_string(),
            })
            .await
            .is_err());
        assert!(store
            .create_skill(SkillRequest {
                name: "".to_string(),
                body: "x".to_string(),
            })
            .await
            .is_err());
        assert!(store
            .create_skill(SkillRequest {
                name: "empty".to_string(),
                body: " ".to_string(),
            })
            .await
            .is_err());
        let updated = store
            .update_skill(
                "rust-review",
                SkillRequest {
                    name: "ignored".to_string(),
                    body: "新正文".to_string(),
                },
            )
            .await
            .unwrap();
        assert_eq!(updated.body, "新正文");
        assert!(store
            .update_skill(
                "missing",
                SkillRequest {
                    name: "m".to_string(),
                    body: "b".to_string(),
                },
            )
            .await
            .is_err());
        assert!(store
            .update_skill(
                "rust-review",
                SkillRequest {
                    name: "r".to_string(),
                    body: " ".to_string(),
                },
            )
            .await
            .is_err());
        assert!(store.delete_skill("missing").await.is_err());
        store.delete_skill("rust-review").await.unwrap();

        let pref = store
            .create_preference(PreferenceRequest {
                tag: " bun ".to_string(),
                text: " 前端命令用 bun ".to_string(),
            })
            .await
            .unwrap();
        assert_eq!(pref.tag, "bun");
        assert_eq!(pref.text, "前端命令用 bun");
        assert_eq!(store.list_preferences().await.unwrap().len(), 1);
        let edited = store
            .update_preference(
                pref.id,
                PreferenceRequest {
                    tag: "提交".to_string(),
                    text: "英文 ASCII".to_string(),
                },
            )
            .await
            .unwrap();
        assert_eq!(edited.text, "英文 ASCII");
        assert!(store
            .create_preference(PreferenceRequest {
                tag: String::new(),
                text: "".to_string(),
            })
            .await
            .is_err());
        assert!(store
            .update_preference(
                999,
                PreferenceRequest {
                    tag: String::new(),
                    text: "x".to_string(),
                },
            )
            .await
            .is_err());
        assert!(store
            .update_preference(
                pref.id,
                PreferenceRequest {
                    tag: String::new(),
                    text: "".to_string(),
                },
            )
            .await
            .is_err());
        assert!(store.delete_preference(999).await.is_err());
        store.delete_preference(pref.id).await.unwrap();

        let rule = store
            .create_approval_rule(ApprovalRuleRequest {
                environment: "work".to_string(),
                action: "push / 合入".to_string(),
                condition: "需要人工确认".to_string(),
                enabled: true,
            })
            .await
            .unwrap();
        assert_eq!(store.list_approval_rules(None).await.unwrap().len(), 1);
        assert_eq!(
            store.list_approval_rules(Some("work")).await.unwrap().len(),
            1
        );
        assert!(store
            .list_approval_rules(Some("other"))
            .await
            .unwrap()
            .is_empty());
        assert!(store
            .create_approval_rule(ApprovalRuleRequest {
                environment: "missing".to_string(),
                action: "push".to_string(),
                condition: String::new(),
                enabled: true,
            })
            .await
            .is_err());
        assert!(store
            .create_approval_rule(ApprovalRuleRequest {
                environment: "work".to_string(),
                action: " ".to_string(),
                condition: String::new(),
                enabled: true,
            })
            .await
            .is_err());
        assert!(store.delete_approval_rule(999).await.is_err());
        store.delete_approval_rule(rule.id).await.unwrap();
        assert!(rule.enabled);
    }

    #[tokio::test]
    async fn settings_default_environment_and_reopen_persistence() {
        let dir = crate::db::temp_dir("objects-reopen");
        let path = dir.join("foundry.db");
        let pool = crate::db::open(&path).await.unwrap();
        let cipher = CredentialCipher::new(&[3u8; 32]).unwrap();
        let store = ObjectStore::with_cipher(pool.clone(), cipher.clone());
        assert_eq!(store.settings().await.unwrap().default_environment, "");
        add_env(&store, "only").await;
        assert_eq!(store.settings().await.unwrap().default_environment, "only");
        sqlx::query("INSERT INTO settings (key, value) VALUES ('session_last_choices', '{\"agent\":\"goose\"}')")
            .execute(&store.pool).await.unwrap();
        assert_eq!(store.settings().await.unwrap().last_choices.agent, "goose");
        sqlx::query("UPDATE settings SET value = 'not-json' WHERE key = 'session_last_choices'")
            .execute(&store.pool)
            .await
            .unwrap();
        assert!(store.settings().await.is_err());
        sqlx::query("DELETE FROM settings WHERE key = 'session_last_choices'")
            .execute(&store.pool)
            .await
            .unwrap();
        add_env(&store, "second").await;
        assert_eq!(store.settings().await.unwrap().default_environment, "");
        store
            .create_provider(ProviderRequest {
                name: "P".to_string(),
                endpoint: "e".to_string(),
                default_model: "m".to_string(),
                models: vec!["m".to_string()],
                credential: Some("persisted-secret".to_string()),
            })
            .await
            .unwrap();
        store
            .create_tag(TagRequest {
                name: "t".to_string(),
                environments: vec!["only".to_string()],
                node_selector: String::new(),
                defaults: String::new(),
            })
            .await
            .unwrap();
        assert!(store
            .update_settings(SettingsUpdateRequest {
                default_environment: Some("missing".to_string()),
            })
            .await
            .is_err());
        store
            .update_settings(SettingsUpdateRequest {
                default_environment: Some("second".to_string()),
            })
            .await
            .unwrap();
        store
            .update_settings(SettingsUpdateRequest {
                default_environment: None,
            })
            .await
            .unwrap();
        pool.close().await;

        let pool = crate::db::open(&path).await.unwrap();
        let reopened = ObjectStore::with_cipher(pool.clone(), cipher);
        assert_eq!(
            reopened.settings().await.unwrap().default_environment,
            "second"
        );
        assert_eq!(reopened.list_tags().await.unwrap().len(), 1);
        assert_eq!(
            reopened
                .raw_provider_credential("P")
                .await
                .unwrap()
                .as_deref(),
            Some("persisted-secret")
        );
        pool.close().await;
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn http_handlers_cover_all_global_object_routes() {
        use axum::body::Body;
        use axum::http::Request;
        use axum::routing::get;
        use axum::Router;
        use tower::ServiceExt;

        let store = store().await;
        add_env(&store, "work").await;
        let app = Router::new()
            .route("/api/tags", get(list_tags).post(create_tag))
            .route(
                "/api/tags/:name",
                axum::routing::put(update_tag).delete(delete_tag),
            )
            .route("/api/providers", get(list_providers).post(create_provider))
            .route(
                "/api/providers/:name",
                axum::routing::put(update_provider).delete(delete_provider),
            )
            .route("/api/skills", get(list_skills).post(create_skill))
            .route(
                "/api/skills/:name",
                axum::routing::put(update_skill).delete(delete_skill),
            )
            .route(
                "/api/preferences",
                get(list_preferences).post(create_preference),
            )
            .route(
                "/api/preferences/:id",
                axum::routing::put(update_preference).delete(delete_preference),
            )
            .route(
                "/api/approval-rules",
                get(list_approval_rules).post(create_approval_rule),
            )
            .route(
                "/api/approval-rules/:id",
                axum::routing::delete(delete_approval_rule),
            )
            .route("/api/settings", get(get_settings).put(update_settings))
            .with_state(store);

        async fn call(
            app: &Router,
            method: &str,
            uri: &str,
            body: Option<serde_json::Value>,
        ) -> (u16, String) {
            let builder = Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json");
            let body = match body {
                Some(value) => Body::from(value.to_string()),
                None => Body::empty(),
            };
            let response = app
                .clone()
                .oneshot(builder.body(body).unwrap())
                .await
                .unwrap();
            let status = response.status().as_u16();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            (status, String::from_utf8(bytes.to_vec()).unwrap())
        }

        let (status, body) = call(
            &app,
            "POST",
            "/api/tags",
            Some(json!({"name":"#a","environments":["work"]})),
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(call(&app, "GET", "/api/tags", None).await.0, 200);
        assert_eq!(
            call(
                &app,
                "PUT",
                "/api/tags/a",
                Some(json!({"name":"a","environments":[],"node_selector":"","defaults":""}))
            )
            .await
            .0,
            200
        );
        assert_eq!(call(&app, "DELETE", "/api/tags/a", None).await.0, 200);

        let (status, body) = call(
            &app,
            "POST",
            "/api/providers",
            Some(json!({"name":"p","endpoint":"e","credential":"sk-top-secret"})),
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert!(!body.contains("sk-top-secret"));
        let (_, listed) = call(&app, "GET", "/api/providers", None).await;
        assert!(!listed.contains("sk-top-secret"));
        assert_eq!(
            call(
                &app,
                "PUT",
                "/api/providers/p",
                Some(json!({"name":"p","endpoint":"e2"}))
            )
            .await
            .0,
            200
        );
        assert_eq!(call(&app, "DELETE", "/api/providers/p", None).await.0, 200);

        assert_eq!(
            call(
                &app,
                "POST",
                "/api/skills",
                Some(json!({"name":"s","body":"b"}))
            )
            .await
            .0,
            200
        );
        assert_eq!(call(&app, "GET", "/api/skills", None).await.0, 200);
        assert_eq!(
            call(
                &app,
                "PUT",
                "/api/skills/s",
                Some(json!({"name":"s","body":"b2"}))
            )
            .await
            .0,
            200
        );
        assert_eq!(call(&app, "DELETE", "/api/skills/s", None).await.0, 200);

        let (_, pref_body) = call(
            &app,
            "POST",
            "/api/preferences",
            Some(json!({"tag":"t","text":"short"})),
        )
        .await;
        let pref: serde_json::Value = serde_json::from_str(&pref_body).unwrap();
        let id = pref["id"].as_u64().unwrap();
        assert_eq!(call(&app, "GET", "/api/preferences", None).await.0, 200);
        assert_eq!(
            call(
                &app,
                "PUT",
                &format!("/api/preferences/{id}"),
                Some(json!({"tag":"t2","text":"next"}))
            )
            .await
            .0,
            200
        );
        assert_eq!(
            call(&app, "DELETE", &format!("/api/preferences/{id}"), None)
                .await
                .0,
            200
        );

        assert_eq!(
            call(
                &app,
                "POST",
                "/api/approval-rules",
                Some(json!({"environment":"work","action":"push"}))
            )
            .await
            .0,
            200
        );
        let (_, rules_body) = call(&app, "GET", "/api/approval-rules?environment=work", None).await;
        let rules: Vec<serde_json::Value> = serde_json::from_str(&rules_body).unwrap();
        let rule_id = rules[0]["id"].as_u64().unwrap();
        assert_eq!(
            call(
                &app,
                "DELETE",
                &format!("/api/approval-rules/{rule_id}"),
                None
            )
            .await
            .0,
            200
        );

        let (status, settings) = call(&app, "GET", "/api/settings", None).await;
        assert_eq!(status, 200);
        assert!(settings.contains("last_choices"));
        assert_eq!(
            call(
                &app,
                "PUT",
                "/api/settings",
                Some(json!({"default_environment":"work"}))
            )
            .await
            .0,
            200
        );
    }
}

#[cfg(test)]
mod extra_tests {
    #[tokio::test]
    async fn from_pool_in_dir_uses_master_key_file() {
        let dir = crate::db::temp_dir("objects-from-pool");
        let pool = crate::db::open(&dir.join("foundry.db")).await.unwrap();
        let store = super::ObjectStore::from_pool_in_dir(pool.clone(), &dir).unwrap();
        let provider = store
            .create_provider(super::ProviderRequest {
                name: "p".to_string(),
                endpoint: "https://api.example.com".to_string(),
                default_model: String::new(),
                models: Vec::new(),
                credential: Some("sk-test-123".to_string()),
            })
            .await
            .unwrap();
        assert!(provider.has_credential);
        pool.close().await;
        std::fs::remove_dir_all(dir).unwrap();
    }
}
