//! Project objects: sessions belong to zero or one project, which binds the
//! candidate environments, optional Git repository / merge strategy and the
//! defaults used when starting a session.

use crate::api::{bad, AppError};
use crate::history::record_audit;
use crate::status::{OUTCOME_OK, TASK_FAILED, TASK_REVIEW, TASK_RUNNING};
use axum::extract::{Path, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

const PROJECT_NOT_FOUND: &str = "项目不存在";

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct ProjectDefaults {
    #[serde(default)]
    pub agent: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub skills: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub environments: Vec<String>,
    pub git_platform_id: String,
    pub git_repo: String,
    pub base_branch: String,
    pub defaults: ProjectDefaults,
    pub merge_strategy: String,
    pub archived: bool,
    pub running_count: u64,
    pub pending_count: u64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ProjectRequest {
    pub name: String,
    #[serde(default)]
    pub environments: Vec<String>,
    #[serde(default)]
    pub git_platform_id: String,
    #[serde(default)]
    pub git_repo: String,
    #[serde(default)]
    pub base_branch: String,
    #[serde(default)]
    pub defaults: Option<serde_json::Value>,
    #[serde(default)]
    pub merge_strategy: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ArchiveRequest {
    #[serde(default)]
    pub confirm_running: bool,
}

#[derive(Clone)]
pub struct ProjectStore {
    pool: SqlitePool,
}

fn normalize_defaults(value: Option<&serde_json::Value>) -> Result<ProjectDefaults, AppError> {
    let Some(value) = value else {
        return Ok(ProjectDefaults::default());
    };
    if value.is_null() {
        return Ok(ProjectDefaults::default());
    }
    if !value.is_object() {
        return Err(bad("项目默认做法必须是 JSON 对象"));
    }
    let text = |key: &str| -> String {
        value
            .get(key)
            .and_then(|item| item.as_str())
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let skills = match value.get("skills") {
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .filter_map(|item| item.as_str())
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .collect::<Vec<_>>()
            .join(","),
        _ => text("skills"),
    };
    Ok(ProjectDefaults {
        agent: text("agent"),
        provider: text("provider"),
        model: text("model"),
        skills,
    })
}

fn validate_strategy(raw: &str) -> Result<String, AppError> {
    match raw.trim() {
        "" | "pr_manual" => Ok("pr_manual".to_string()),
        "pr_auto" => Ok("pr_auto".to_string()),
        "local_merge" => Ok("local_merge".to_string()),
        _ => Err(bad("合入方式只能是 pr_manual、pr_auto 或 local_merge")),
    }
}

async fn validate_environments(pool: &SqlitePool, raw: &[String]) -> Result<Vec<String>, AppError> {
    let mut out: Vec<String> = Vec::new();
    for env in raw {
        let trimmed = env.trim();
        if trimmed.is_empty() {
            return Err(bad("项目的环境名称不能为空"));
        }
        if !crate::environments::EnvironmentState::exists(pool, trimmed).await? {
            return Err(bad(format!("环境 {trimmed} 不存在")));
        }
        if !out.iter().any(|item| item == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    if out.is_empty() {
        return Err(bad("项目至少绑定 1 个环境"));
    }
    Ok(out)
}

async fn validate_git(
    pool: &SqlitePool,
    platform_id: &str,
    repo: &str,
) -> Result<(String, String), AppError> {
    let platform_id = platform_id.trim();
    let repo = repo.trim();
    if !platform_id.is_empty() {
        let exists: Option<i64> = sqlx::query_scalar("SELECT 1 FROM git_platforms WHERE id = ?1")
            .bind(platform_id)
            .fetch_optional(pool)
            .await?;
        if exists.is_none() {
            return Err(bad("Git 平台不存在"));
        }
    }
    if !repo.is_empty() {
        if platform_id.is_empty() {
            return Err(bad("绑定 Git 仓库前请先选择 Git 平台"));
        }
        if repo.contains(char::is_whitespace)
            || repo.starts_with('/')
            || repo.ends_with('/')
            || repo.split('/').any(|part| part.is_empty())
        {
            return Err(bad("Git 仓库格式应为 owner/repo"));
        }
    }
    Ok((platform_id.to_string(), repo.to_string()))
}

fn defaults_from_raw(raw: &str) -> Result<ProjectDefaults, AppError> {
    let value: serde_json::Value = serde_json::from_str(raw).map_err(crate::api::internal_error)?;
    normalize_defaults(Some(&value))
}

async fn running_count(pool: &SqlitePool, id: &str) -> Result<u64, AppError> {
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM chat_sessions WHERE project_id = ?1 AND status = ?2",
    )
    .bind(id)
    .bind(TASK_RUNNING)
    .fetch_one(pool)
    .await?;
    Ok(count as u64)
}

async fn pending_count(pool: &SqlitePool, id: &str) -> Result<u64, AppError> {
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM chat_sessions WHERE project_id = ?1 AND status IN (?2, ?3, ?4)",
    )
    .bind(id)
    .bind(crate::permissions::SESSION_PENDING_DECISION)
    .bind(TASK_REVIEW)
    .bind(TASK_FAILED)
    .fetch_one(pool)
    .await?;
    Ok(count as u64)
}

fn project_from_row(
    row: &sqlx::sqlite::SqliteRow,
    running: u64,
    pending: u64,
) -> Result<Project, AppError> {
    let environments: String = row.get(2);
    let defaults: String = row.get(6);
    Ok(Project {
        id: row.get(0),
        name: row.get(1),
        environments: serde_json::from_str(&environments).map_err(crate::api::internal_error)?,
        git_platform_id: row.get(3),
        git_repo: row.get(4),
        base_branch: row.get(5),
        defaults: defaults_from_raw(&defaults)?,
        merge_strategy: row.get(7),
        archived: row.get::<i64, _>(8) != 0,
        running_count: running,
        pending_count: pending,
    })
}

pub(crate) fn defaults_summary(defaults: &ProjectDefaults) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !defaults.agent.is_empty() {
        parts.push(format!("agent {}", defaults.agent));
    }
    if !defaults.provider.is_empty() {
        parts.push(format!("提供商 {}", defaults.provider));
    }
    if !defaults.model.is_empty() {
        parts.push(format!("模型 {}", defaults.model));
    }
    if !defaults.skills.is_empty() {
        parts.push(format!("技能 {}", defaults.skills));
    }
    parts.join(" · ")
}

pub(crate) async fn list_project_records(pool: &SqlitePool) -> Result<Vec<Project>, AppError> {
    let rows = sqlx::query(
        "SELECT id, name, environments, git_platform_id, git_repo, base_branch, defaults, merge_strategy, archived FROM projects ORDER BY archived, name",
    )
    .fetch_all(pool)
    .await?;
    let mut out = Vec::new();
    for row in rows {
        let id: String = row.get(0);
        let running = running_count(pool, &id).await?;
        let pending = pending_count(pool, &id).await?;
        out.push(project_from_row(&row, running, pending)?);
    }
    Ok(out)
}

pub(crate) async fn get_project_record(pool: &SqlitePool, id: &str) -> Result<Project, AppError> {
    let row = sqlx::query(
        "SELECT id, name, environments, git_platform_id, git_repo, base_branch, defaults, merge_strategy, archived FROM projects WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    let row = row.ok_or_else(|| bad(PROJECT_NOT_FOUND))?;
    let running = running_count(pool, id).await?;
    let pending = pending_count(pool, id).await?;
    project_from_row(&row, running, pending)
}

impl ProjectStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub(crate) async fn list(&self) -> Result<Vec<Project>, AppError> {
        list_project_records(&self.pool).await
    }

    pub(crate) async fn get(&self, id: &str) -> Result<Project, AppError> {
        get_project_record(&self.pool, id).await
    }

    pub(crate) async fn create(&self, request: ProjectRequest) -> Result<Project, AppError> {
        let name = request.name.trim();
        if name.is_empty() {
            return Err(bad("项目名称不能为空"));
        }
        if name.len() > 128 || name.contains(char::is_control) {
            return Err(bad("名称过长或包含控制字符"));
        }
        let existing: Option<i64> = sqlx::query_scalar("SELECT 1 FROM projects WHERE name = ?1")
            .bind(name)
            .fetch_optional(&self.pool)
            .await?;
        if existing.is_some() {
            return Err(bad(format!("项目 {name} 已存在")));
        }
        let environments = validate_environments(&self.pool, &request.environments).await?;
        let (platform_id, repo) =
            validate_git(&self.pool, &request.git_platform_id, &request.git_repo).await?;
        let base_branch = if request.base_branch.trim().is_empty() {
            "main".to_string()
        } else {
            request.base_branch.trim().to_string()
        };
        let strategy = validate_strategy(&request.merge_strategy)?;
        let defaults = normalize_defaults(request.defaults.as_ref())?;
        let defaults_json = serde_json::to_string(&defaults).map_err(crate::api::internal_error)?;
        let env_json = serde_json::to_string(&environments).map_err(crate::api::internal_error)?;
        let id = crate::auth::random_token();
        let now = crate::auth::unix_seconds();
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO projects (id, name, environments, git_platform_id, git_repo, base_branch, defaults, merge_strategy, archived, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, ?9, ?9)",
        )
        .bind(&id)
        .bind(name)
        .bind(env_json)
        .bind(&platform_id)
        .bind(&repo)
        .bind(&base_branch)
        .bind(&defaults_json)
        .bind(&strategy)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        record_audit(
            &mut tx,
            name,
            "project.create",
            "页面",
            OUTCOME_OK,
            &format!(
                "环境={} 仓库={} 分支={} 合入={}",
                environments.join(","),
                repo,
                base_branch,
                strategy
            ),
        )
        .await?;
        tx.commit().await?;
        self.get(&id).await
    }

    pub(crate) async fn update(
        &self,
        id: &str,
        request: ProjectRequest,
    ) -> Result<Project, AppError> {
        let current = self.get(id).await?;
        let name = request.name.trim();
        if name.is_empty() {
            return Err(bad("项目名称不能为空"));
        }
        if name.len() > 128 || name.contains(char::is_control) {
            return Err(bad("名称过长或包含控制字符"));
        }
        let conflict: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM projects WHERE name = ?1 AND id <> ?2")
                .bind(name)
                .bind(id)
                .fetch_optional(&self.pool)
                .await?;
        if conflict.is_some() {
            return Err(bad(format!("项目 {name} 已存在")));
        }
        let environments = validate_environments(&self.pool, &request.environments).await?;
        let (platform_id, repo) =
            validate_git(&self.pool, &request.git_platform_id, &request.git_repo).await?;
        let base_branch = if request.base_branch.trim().is_empty() {
            "main".to_string()
        } else {
            request.base_branch.trim().to_string()
        };
        let strategy = validate_strategy(&request.merge_strategy)?;
        let defaults = normalize_defaults(request.defaults.as_ref())?;
        let defaults_json = serde_json::to_string(&defaults).map_err(crate::api::internal_error)?;
        let env_json = serde_json::to_string(&environments).map_err(crate::api::internal_error)?;
        let now = crate::auth::unix_seconds();
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "UPDATE projects SET name = ?2, environments = ?3, git_platform_id = ?4, git_repo = ?5, base_branch = ?6, defaults = ?7, merge_strategy = ?8, updated_at = ?9 WHERE id = ?1",
        )
        .bind(id)
        .bind(name)
        .bind(env_json)
        .bind(&platform_id)
        .bind(&repo)
        .bind(&base_branch)
        .bind(&defaults_json)
        .bind(&strategy)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        record_audit(
            &mut tx,
            &current.name,
            "project.update",
            "页面",
            OUTCOME_OK,
            &format!(
                "环境={} 仓库={} 分支={} 合入={}",
                environments.join(","),
                repo,
                base_branch,
                strategy
            ),
        )
        .await?;
        tx.commit().await?;
        self.get(id).await
    }

    pub(crate) async fn archive(
        &self,
        id: &str,
        request: ArchiveRequest,
    ) -> Result<Project, AppError> {
        let current = self.get(id).await?;
        if !request.confirm_running && current.running_count > 0 {
            return Err(bad(format!(
                "该项目有 {} 个会话正在执行，归档不会中断执行，确认归档请传 confirm_running",
                current.running_count
            )));
        }
        let now = crate::auth::unix_seconds();
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE projects SET archived = 1, updated_at = ?2 WHERE id = ?1")
            .bind(id)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        record_audit(
            &mut tx,
            &current.name,
            "project.archive",
            "页面",
            OUTCOME_OK,
            &format!("运行中会话={}", current.running_count),
        )
        .await?;
        tx.commit().await?;
        self.get(id).await
    }

    pub(crate) async fn restore(&self, id: &str) -> Result<Project, AppError> {
        let current = self.get(id).await?;
        let now = crate::auth::unix_seconds();
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE projects SET archived = 0, updated_at = ?2 WHERE id = ?1")
            .bind(id)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        record_audit(
            &mut tx,
            &current.name,
            "project.restore",
            "页面",
            OUTCOME_OK,
            &format!("仓库={} 分支={}", current.git_repo, current.base_branch),
        )
        .await?;
        tx.commit().await?;
        self.get(id).await
    }
}

pub(crate) async fn require_active_project(
    pool: &SqlitePool,
    id: &str,
) -> Result<Project, AppError> {
    let project = get_project_record(pool, id).await?;
    if project.archived {
        return Err(bad("项目已归档，请先恢复项目"));
    }
    Ok(project)
}

pub async fn list_projects(
    State(store): State<ProjectStore>,
) -> Result<Json<Vec<Project>>, AppError> {
    Ok(Json(store.list().await?))
}

pub async fn create_project(
    State(store): State<ProjectStore>,
    Json(request): Json<ProjectRequest>,
) -> Result<Json<Project>, AppError> {
    Ok(Json(store.create(request).await?))
}

pub async fn get_project(
    State(store): State<ProjectStore>,
    Path(id): Path<String>,
) -> Result<Json<Project>, AppError> {
    Ok(Json(store.get(&id).await?))
}

pub async fn update_project(
    State(store): State<ProjectStore>,
    Path(id): Path<String>,
    Json(request): Json<ProjectRequest>,
) -> Result<Json<Project>, AppError> {
    Ok(Json(store.update(&id, request).await?))
}

pub async fn archive_project(
    State(store): State<ProjectStore>,
    Path(id): Path<String>,
    Json(request): Json<ArchiveRequest>,
) -> Result<Json<Project>, AppError> {
    Ok(Json(store.archive(&id, request).await?))
}

pub async fn restore_project(
    State(store): State<ProjectStore>,
    Path(id): Path<String>,
) -> Result<Json<Project>, AppError> {
    Ok(Json(store.restore(&id).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn store() -> ProjectStore {
        let pool = crate::db::open_in_memory().await.unwrap();
        sqlx::query("INSERT INTO environments (name) VALUES ('work'), ('lab')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO git_platforms (id, name, kind, base_url, clone_protocol, created_at, updated_at) VALUES ('gp1', 'GitHub', 'github', 'https://github.com', 'https', 1, 1)")
            .execute(&pool)
            .await
            .unwrap();
        ProjectStore::new(pool)
    }

    fn request(name: &str, envs: &[&str]) -> ProjectRequest {
        ProjectRequest {
            name: name.to_string(),
            environments: envs.iter().map(|env| env.to_string()).collect(),
            git_platform_id: String::new(),
            git_repo: String::new(),
            base_branch: String::new(),
            defaults: None,
            merge_strategy: String::new(),
        }
    }

    #[tokio::test]
    async fn create_update_list_and_validate_projects() {
        let store = store().await;
        let created = store
            .create(request(" Foundry ", &["work", "work", "lab"]))
            .await
            .unwrap();
        assert_eq!(created.name, "Foundry");
        assert_eq!(created.environments, vec!["work", "lab"]);
        assert_eq!(created.base_branch, "main");
        assert_eq!(created.merge_strategy, "pr_manual");
        assert!(!created.archived);
        assert_eq!(created.running_count, 0);

        assert!(store.create(request("Foundry", &["work"])).await.is_err());
        assert!(store.create(request("", &["work"])).await.is_err());
        assert!(store
            .create(request(&"x".repeat(129), &["work"]))
            .await
            .is_err());
        assert!(store.create(request("A", &[])).await.is_err());
        assert!(store.create(request("A", &[" "])).await.is_err());
        assert!(store.create(request("A", &["ghost"])).await.is_err());

        let mut bad = request("B", &["work"]);
        bad.merge_strategy = "squash".to_string();
        assert!(store.create(bad).await.is_err());
        let mut bad_repo = request("B", &["work"]);
        bad_repo.git_repo = "owner/repo".to_string();
        assert!(store.create(bad_repo).await.is_err());
        let mut bad_platform = request("B", &["work"]);
        bad_platform.git_platform_id = "missing".to_string();
        assert!(store.create(bad_platform).await.is_err());
        let mut bad_repo_format = request("B", &["work"]);
        bad_repo_format.git_platform_id = "gp1".to_string();
        bad_repo_format.git_repo = "bad repo".to_string();
        assert!(store.create(bad_repo_format).await.is_err());
        let mut bad_repo_slash = request("B", &["work"]);
        bad_repo_slash.git_platform_id = "gp1".to_string();
        bad_repo_slash.git_repo = "/owner/repo".to_string();
        assert!(store.create(bad_repo_slash).await.is_err());

        let mut good = request("Git project", &["work"]);
        good.git_platform_id = "gp1".to_string();
        good.git_repo = "acme/foundry".to_string();
        good.base_branch = "develop".to_string();
        good.merge_strategy = "pr_auto".to_string();
        good.defaults = Some(serde_json::json!({
            "agent": "opencode",
            "provider": "anthropic",
            "model": "claude",
            "skills": ["a", "b"],
            "ignored": 1,
        }));
        let with_git = store.create(good).await.unwrap();
        assert_eq!(with_git.git_repo, "acme/foundry");
        assert_eq!(with_git.defaults.skills, "a,b");
        assert_eq!(with_git.base_branch, "develop");

        let list = store.list().await.unwrap();
        assert_eq!(list.len(), 2);

        let mut update = request("Renamed", &["lab"]);
        update.defaults = Some(serde_json::json!({"agent": "goose"}));
        update.base_branch = "develop".to_string();
        update.merge_strategy = "local_merge".to_string();
        let updated = store.update(&created.id, update).await.unwrap();
        assert_eq!(updated.name, "Renamed");
        assert_eq!(updated.environments, vec!["lab"]);
        assert_eq!(updated.defaults.agent, "goose");
        assert_eq!(updated.base_branch, "develop");
        assert_eq!(updated.merge_strategy, "local_merge");

        let plain = store
            .update(&created.id, request("Renamed", &["lab"]))
            .await
            .unwrap();
        assert_eq!(plain.base_branch, "main");

        assert!(store
            .update(&created.id, request("", &["work"]))
            .await
            .is_err());
        assert!(store
            .update(&created.id, request(&"x".repeat(129), &["work"]))
            .await
            .is_err());

        assert!(store
            .update(&created.id, request("Git project", &["work"]))
            .await
            .is_err());
        assert!(store.get("missing").await.is_err());
        assert!(store
            .update("missing", request("X", &["work"]))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn defaults_validation_and_summary() {
        assert!(normalize_defaults(Some(&serde_json::json!("text"))).is_err());
        assert_eq!(
            normalize_defaults(Some(&serde_json::Value::Null)).unwrap(),
            ProjectDefaults::default()
        );
        assert_eq!(
            normalize_defaults(None).unwrap(),
            ProjectDefaults::default()
        );
        assert!(defaults_summary(&ProjectDefaults::default()).is_empty());
        let summary = defaults_summary(&ProjectDefaults {
            agent: "opencode".to_string(),
            provider: "anthropic".to_string(),
            model: "claude".to_string(),
            skills: "mdflow".to_string(),
        });
        assert!(summary.contains("agent opencode"));
        assert!(summary.contains("技能 mdflow"));
        let store = store().await;
        let mut bad = request("B", &["work"]);
        bad.defaults = Some(serde_json::json!("nope"));
        assert!(store.create(bad).await.is_err());
    }

    #[tokio::test]
    async fn archive_requires_confirmation_when_sessions_are_running() {
        let store = store().await;
        let created = store.create(request("Foundry", &["work"])).await.unwrap();
        sqlx::query("INSERT INTO chat_sessions (id, title, project_id, status, created_at, updated_at) VALUES ('s1', 't', ?1, '在跑', 1, 1), ('s2', 't2', ?1, '待验收', 1, 1)")
            .bind(&created.id)
            .execute(&store.pool)
            .await
            .unwrap();
        let fetched = store.get(&created.id).await.unwrap();
        assert_eq!(fetched.running_count, 1);

        let error = store
            .archive(
                &created.id,
                ArchiveRequest {
                    confirm_running: false,
                },
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("1 个会话正在执行"));

        let archived = store
            .archive(
                &created.id,
                ArchiveRequest {
                    confirm_running: true,
                },
            )
            .await
            .unwrap();
        assert!(archived.archived);
        let status: String = sqlx::query_scalar("SELECT status FROM chat_sessions WHERE id = 's1'")
            .fetch_one(&store.pool)
            .await
            .unwrap();
        assert_eq!(status, "在跑");

        let sessions = crate::events::list_sessions(&store.pool, false)
            .await
            .unwrap();
        assert!(sessions.is_empty());

        assert!(require_active_project(&store.pool, &created.id)
            .await
            .is_err());
        let restored = store.restore(&created.id).await.unwrap();
        assert!(!restored.archived);
        assert!(require_active_project(&store.pool, &created.id)
            .await
            .is_ok());
        assert_eq!(
            crate::events::list_sessions(&store.pool, false)
                .await
                .unwrap()
                .len(),
            2
        );
    }
}
