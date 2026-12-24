use crate::api::{AppError, OkResponse};
use crate::environments::ENVIRONMENT_NOT_FOUND;
use crate::history::{notify, record_audit};
use crate::status::{
    OUTCOME_OK, TASK_DECISION_APPROVE, TASK_DECISION_REJECT, TASK_DONE, TASK_FAILED,
    TASK_PENDING_ACCEPTANCE, TASK_PENDING_DECISION, TASK_RUNNING, TASK_TODO,
};
use axum::extract::{Path as AxumPath, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use std::collections::HashMap;

/// The task projection and the row mapper read columns by position, so the
/// column list lives in exactly one place.
const PROJECT_NOT_FOUND: &str = "project not found";
const TASK_NOT_FOUND: &str = "task not found";
const PROJECT_NAME_REQUIRED: &str = "project name is required";
const PROJECT_ALREADY_EXISTS: &str = "project already exists";

const TASK_COLUMNS: &str = "id, title, status, meta, why, fd_acceptance, fd_step, fd_review, fd_bugs, fd_report, fd_git_ref, fd_events, project";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Project {
    pub name: String,
    pub environment: String,
    pub archived: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ProjectStats {
    pub running: u64,
    pub pending_decision: u64,
    pub pending_acceptance: u64,
    pub recent_failed: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ProjectTask {
    pub id: String,
    pub title: String,
    pub status: String,
    pub meta: String,
    pub why: String,
    pub fd_acceptance: String,
    pub fd_step: String,
    pub fd_review: String,
    pub fd_bugs: String,
    pub fd_report: String,
    pub fd_git_ref: String,
    pub fd_events: String,
    pub project: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ProjectOverview {
    pub projects: Vec<Project>,
    pub stats: ProjectStats,
    pub tasks: Vec<ProjectTask>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ProjectCreateRequest {
    pub name: String,
    pub environment: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ProjectRenameRequest {
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ProjectArchiveRequest {
    pub archived: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct TaskCreateRequest {
    pub title: String,
    #[serde(default)]
    pub meta: String,
    #[serde(default)]
    pub acceptance: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct TaskActionRequest {
    pub action: String,
    #[serde(default)]
    pub node: String,
    #[serde(default)]
    pub meta: String,
    #[serde(default)]
    pub acceptance: String,
}

#[derive(Clone)]
pub struct ProjectState {
    pool: SqlitePool,
}

impl ProjectState {
    pub fn from_pool(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn exists(&self, name: &str) -> Result<bool, AppError> {
        let found: Option<i64> = sqlx::query_scalar("SELECT 1 FROM projects WHERE name = ?1")
            .bind(name)
            .fetch_optional(&self.pool)
            .await?;
        Ok(found.is_some())
    }

    fn task_from_row(row: &sqlx::sqlite::SqliteRow) -> ProjectTask {
        ProjectTask {
            id: row.get(0),
            title: row.get(1),
            status: row.get(2),
            meta: row.get(3),
            why: row.get(4),
            fd_acceptance: row.get(5),
            fd_step: row.get(6),
            fd_review: row.get(7),
            fd_bugs: row.get(8),
            fd_report: row.get(9),
            fd_git_ref: row.get(10),
            fd_events: row.get(11),
            project: row.get(12),
        }
    }

    /// Task mutations are addressed as `/api/projects/{name}/tasks/{id}`; the
    /// path project must own the task, otherwise project B could act on A's.
    /// The successful path is one query: the task row already carries its
    /// project, so no separate ownership lookup is needed.
    pub async fn task_owned(&self, project: &str, task_id: &str) -> Result<ProjectTask, AppError> {
        match self.task(task_id).await {
            Ok(task) if task.project == project => Ok(task),
            Ok(_) => match self.exists(project).await? {
                true => Err(AppError::BadRequest("task does not belong to this project")),
                false => Err(AppError::BadRequest(PROJECT_NOT_FOUND)),
            },
            Err(_) => match self.exists(project).await? {
                true => Err(AppError::BadRequest(TASK_NOT_FOUND)),
                false => Err(AppError::BadRequest(PROJECT_NOT_FOUND)),
            },
        }
    }

    pub async fn task(&self, task_id: &str) -> Result<ProjectTask, AppError> {
        let row = sqlx::query(&format!(
            "SELECT {TASK_COLUMNS} FROM project_tasks WHERE id = ?1"
        ))
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(AppError::BadRequest(TASK_NOT_FOUND))?;
        Ok(Self::task_from_row(&row))
    }

    pub async fn create_task(
        &self,
        project: &str,
        request: TaskCreateRequest,
    ) -> Result<ProjectTask, AppError> {
        if !self.exists(project).await? {
            return Err(AppError::BadRequest(PROJECT_NOT_FOUND));
        }
        let title = request.title.trim();
        if title.is_empty() {
            return Err(AppError::BadRequest("task title is required"));
        }
        // Allocate and insert in one statement: a separate MAX() read lets two
        // concurrent creates pick the same id, and the loser hits the primary key.
        let id: String = sqlx::query_scalar(
            &format!("INSERT INTO project_tasks (id, title, status, meta, why, fd_acceptance, fd_step, fd_review, fd_bugs, fd_report, fd_git_ref, fd_events, project) SELECT '#' || (COALESCE(MAX(CAST(SUBSTR(id, 2) AS INTEGER)), 0) + 1), ?1, '{TASK_TODO}', ?2, '', ?3, '', '', '', '', '', '创建 · 待派发', ?4 FROM project_tasks WHERE id LIKE '#%' RETURNING id"),
        )
        .bind(title)
        .bind(request.meta.trim())
        .bind(request.acceptance.trim())
        .bind(project)
        .fetch_one(&self.pool)
        .await?;
        self.task(&id).await
    }

    pub async fn task_action(
        &self,
        task_id: &str,
        request: TaskActionRequest,
    ) -> Result<ProjectTask, AppError> {
        let current = self.task(task_id).await?;
        // The match decides everything the action changes, so no later branch
        // has to re-compare the action string.
        let (status, event, constraint) = match request.action.as_str() {
            "换节点重派" => {
                let node = request.node.trim();
                if node.is_empty() {
                    return Err(AppError::BadRequest("node is required"));
                }
                (
                    TASK_TODO,
                    format!("重派 · {node}"),
                    Some(format!("约束 {node}")),
                )
            }
            "改任务再跑" => (TASK_RUNNING, "改任务再跑".to_string(), None),
            "合入" => (TASK_DONE, "合入".to_string(), None),
            _ => return Err(AppError::BadRequest("invalid task action")),
        };
        let meta = if let Some(constraint) = constraint {
            constraint
        } else if request.meta.trim().is_empty() {
            current.meta.clone()
        } else {
            request.meta.trim().to_string()
        };
        let acceptance = if request.acceptance.trim().is_empty() {
            current.fd_acceptance.clone()
        } else {
            request.acceptance.trim().to_string()
        };
        let events = if current.fd_events.is_empty() {
            event
        } else {
            format!("{} · {event}", current.fd_events)
        };
        sqlx::query("UPDATE project_tasks SET status = ?1, meta = ?2, fd_acceptance = ?3, fd_events = ?4 WHERE id = ?5")
            .bind(status)
            .bind(meta)
            .bind(acceptance)
            .bind(events)
            .bind(task_id)
            .execute(&self.pool)
            .await?;
        self.task(task_id).await
    }

    /// Records a task decision as a notification and an audit entry. The task
    /// is loaded once; its projection fields double as the notification
    /// context, so no second lookup by id is needed.
    pub async fn decide_task(
        &self,
        project: &str,
        task_id: &str,
        decision: &str,
        reason: &str,
    ) -> Result<OkResponse, AppError> {
        let task = self.task_owned(project, task_id).await?;
        let valid = matches!(
            decision,
            TASK_DECISION_APPROVE | TASK_DECISION_REJECT | TASK_DONE | TASK_FAILED
        );
        if !valid {
            return Err(AppError::BadRequest("invalid task decision"));
        }
        let mut tx = self.pool.begin().await?;
        let title = format!("任务 {} {decision}", task.id);
        notify(
            &mut tx,
            decision,
            &title,
            reason,
            &task.id,
            Some(&Self::task_context(&task)),
        )
        .await?;
        record_audit(
            &mut tx,
            &task.id,
            &format!("task/{decision}"),
            "页面",
            OUTCOME_OK,
        )
        .await?;
        tx.commit().await?;
        Ok(OkResponse { ok: true })
    }

    pub async fn overview_data(&self) -> Result<ProjectOverview, AppError> {
        let projects = sqlx::query(
            "SELECT name, environment, archived FROM projects WHERE archived = 0 ORDER BY rowid",
        )
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(|row| Project {
            name: row.get(0),
            environment: row.get(1),
            archived: row.get::<i64, _>(2) != 0,
        })
        .collect();
        // One grouped query instead of one round trip per status.
        let counts: Vec<(String, i64)> =
            sqlx::query_as("SELECT status, COUNT(*) FROM project_tasks GROUP BY status")
                .fetch_all(&self.pool)
                .await?;
        let count = |status: &str| -> u64 {
            counts
                .iter()
                .find(|(value, _)| value == status)
                .map_or(0, |(_, count)| *count as u64)
        };
        let stats = ProjectStats {
            running: count(TASK_RUNNING),
            pending_decision: count(TASK_PENDING_DECISION),
            pending_acceptance: count(TASK_PENDING_ACCEPTANCE),
            recent_failed: count(TASK_FAILED),
        };
        let tasks = sqlx::query(&format!(
            "SELECT {TASK_COLUMNS} FROM project_tasks ORDER BY rowid"
        ))
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(Self::task_from_row)
        .collect();
        Ok(ProjectOverview {
            projects,
            stats,
            tasks,
        })
    }

    pub fn task_context(task: &ProjectTask) -> HashMap<String, String> {
        HashMap::from([
            ("step".to_string(), task.fd_step.clone()),
            ("review".to_string(), task.fd_review.clone()),
            ("bugs".to_string(), task.fd_bugs.clone()),
            ("report".to_string(), task.fd_report.clone()),
            ("gitRef".to_string(), task.fd_git_ref.clone()),
        ])
    }

    pub async fn create(&self, request: ProjectCreateRequest) -> Result<Project, AppError> {
        let name = request.name.trim();
        if name.is_empty() {
            return Err(AppError::BadRequest(PROJECT_NAME_REQUIRED));
        }
        if self.exists(name).await? {
            return Err(AppError::BadRequest(PROJECT_ALREADY_EXISTS));
        }
        let environment = request.environment.trim();
        let environment_exists: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM environments WHERE name = ?1")
                .bind(environment)
                .fetch_optional(&self.pool)
                .await?;
        if environment_exists.is_none() {
            return Err(AppError::BadRequest(ENVIRONMENT_NOT_FOUND));
        }
        sqlx::query("INSERT INTO projects (name, environment, archived) VALUES (?1, ?2, 0)")
            .bind(name)
            .bind(environment)
            .execute(&self.pool)
            .await?;
        Ok(Project {
            name: name.to_string(),
            environment: environment.to_string(),
            archived: false,
        })
    }

    pub async fn rename(
        &self,
        name: &str,
        request: ProjectRenameRequest,
    ) -> Result<Project, AppError> {
        let next = request.name.trim();
        if next.is_empty() {
            return Err(AppError::BadRequest(PROJECT_NAME_REQUIRED));
        }
        let current = sqlx::query("SELECT environment, archived FROM projects WHERE name = ?1")
            .bind(name)
            .fetch_optional(&self.pool)
            .await?;
        let current = current.ok_or(AppError::BadRequest(PROJECT_NOT_FOUND))?;
        let environment: String = current.get(0);
        let archived: i64 = current.get(1);
        if next != name && self.exists(next).await? {
            return Err(AppError::BadRequest(PROJECT_ALREADY_EXISTS));
        }
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE projects SET name = ?1 WHERE name = ?2")
            .bind(next)
            .bind(name)
            .execute(&mut *tx)
            .await?;
        // Tasks are filtered by project name, so a rename must follow them.
        sqlx::query("UPDATE project_tasks SET project = ?1 WHERE project = ?2")
            .bind(next)
            .bind(name)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Project {
            name: next.to_string(),
            environment,
            archived: archived != 0,
        })
    }

    /// Deletes a project and its tasks. Notifications and audit rows keep
    /// their history; only the project board entries disappear.
    pub async fn delete(&self, name: &str) -> Result<(), AppError> {
        let mut tx = self.pool.begin().await?;
        let removed = sqlx::query("DELETE FROM projects WHERE name = ?1")
            .bind(name)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if removed == 0 {
            return Err(AppError::BadRequest(PROJECT_NOT_FOUND));
        }
        sqlx::query("DELETE FROM project_tasks WHERE project = ?1")
            .bind(name)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn archive(
        &self,
        name: &str,
        request: ProjectArchiveRequest,
    ) -> Result<Project, AppError> {
        let environment: Option<String> =
            sqlx::query_scalar("SELECT environment FROM projects WHERE name = ?1")
                .bind(name)
                .fetch_optional(&self.pool)
                .await?;
        let environment = environment.ok_or(AppError::BadRequest(PROJECT_NOT_FOUND))?;
        sqlx::query("UPDATE projects SET archived = ?1 WHERE name = ?2")
            .bind(i64::from(request.archived))
            .bind(name)
            .execute(&self.pool)
            .await?;
        Ok(Project {
            name: name.to_string(),
            environment,
            archived: request.archived,
        })
    }
}

pub async fn overview(
    State(state): State<ProjectState>,
) -> Result<Json<ProjectOverview>, AppError> {
    Ok(Json(state.overview_data().await?))
}

pub async fn create_handler(
    State(state): State<ProjectState>,
    Json(request): Json<ProjectCreateRequest>,
) -> Result<Json<Project>, AppError> {
    Ok(Json(state.create(request).await?))
}

pub async fn create_task_handler(
    State(state): State<ProjectState>,
    AxumPath(name): AxumPath<String>,
    Json(request): Json<TaskCreateRequest>,
) -> Result<Json<ProjectTask>, AppError> {
    Ok(Json(state.create_task(&name, request).await?))
}

pub async fn task_action_handler(
    State(state): State<ProjectState>,
    AxumPath((name, id)): AxumPath<(String, String)>,
    Json(request): Json<TaskActionRequest>,
) -> Result<Json<ProjectTask>, AppError> {
    state.task_owned(&name, &id).await?;
    Ok(Json(state.task_action(&id, request).await?))
}

#[derive(Clone)]
pub struct DecisionState {
    pub projects: ProjectState,
}

pub async fn decide_task_handler(
    State(state): State<DecisionState>,
    AxumPath((project, id)): AxumPath<(String, String)>,
    Json(request): Json<HashMap<String, String>>,
) -> Result<Json<OkResponse>, AppError> {
    let decision = request
        .get("decision")
        .ok_or(AppError::BadRequest("decision is required"))?;
    let reason = request.get("reason").map(String::as_str).unwrap_or("");
    Ok(Json(
        state
            .projects
            .decide_task(&project, &id, decision, reason)
            .await?,
    ))
}

pub async fn rename_handler(
    State(state): State<ProjectState>,
    AxumPath(name): AxumPath<String>,
    Json(request): Json<ProjectRenameRequest>,
) -> Result<Json<Project>, AppError> {
    Ok(Json(state.rename(&name, request).await?))
}

pub async fn archive_handler(
    State(state): State<ProjectState>,
    AxumPath(name): AxumPath<String>,
    Json(request): Json<ProjectArchiveRequest>,
) -> Result<Json<Project>, AppError> {
    Ok(Json(state.archive(&name, request).await?))
}

pub async fn delete_handler(
    State(state): State<ProjectState>,
    AxumPath(name): AxumPath<String>,
) -> Result<Json<crate::api::OkResponse>, AppError> {
    state.delete(&name).await?;
    Ok(Json(crate::api::OkResponse { ok: true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn state() -> ProjectState {
        ProjectState::from_pool(crate::db::open_in_memory().await.unwrap())
    }

    fn task_request(title: &str) -> TaskCreateRequest {
        TaskCreateRequest {
            title: title.to_string(),
            meta: String::new(),
            acceptance: String::new(),
        }
    }

    fn action(action: &str) -> TaskActionRequest {
        TaskActionRequest {
            action: action.to_string(),
            node: String::new(),
            meta: String::new(),
            acceptance: String::new(),
        }
    }

    #[tokio::test]
    async fn task_creation_and_actions_update_the_task() {
        let state = state().await;
        sqlx::query("INSERT INTO environments (name) VALUES ('主环境')")
            .execute(&state.pool)
            .await
            .unwrap();
        state
            .create(ProjectCreateRequest {
                name: "Core".to_string(),
                environment: "主环境".to_string(),
            })
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO project_tasks (id, title, status) VALUES ('#9', '旧任务', '待办')",
        )
        .execute(&state.pool)
        .await
        .unwrap();
        assert!(state
            .create_task("Missing", task_request("t"))
            .await
            .is_err());
        assert!(state.create_task("Core", task_request("  ")).await.is_err());
        let created = state
            .create_task(
                "Core",
                TaskCreateRequest {
                    title: " 新任务 ".to_string(),
                    meta: " 约束节点 ".to_string(),
                    acceptance: " 验收条件 ".to_string(),
                },
            )
            .await
            .unwrap();
        assert_eq!(created.id, "#10");
        assert_eq!(created.title, "新任务");
        assert_eq!(created.status, "待办");
        assert_eq!(created.meta, "约束节点");
        assert_eq!(created.fd_acceptance, "验收条件");
        assert_eq!(created.fd_events, "创建 · 待派发");
        assert_eq!(created.project, "Core");
        assert!(state.task_owned("Core", "#10").await.is_ok());
        assert!(state.task_owned("Other", "#10").await.is_err());
        assert!(state.task_owned("Core", "#99").await.is_err());
        let overview = state.overview_data().await.unwrap();
        let listed = overview.tasks.iter().find(|task| task.id == "#10").unwrap();
        assert_eq!(listed.project, "Core");

        assert!(state.task_action("#99", action("合入")).await.is_err());
        assert!(state.task_action("#10", action("未知")).await.is_err());
        let mut no_node = action("换节点重派");
        no_node.node = "  ".to_string();
        assert!(state.task_action("#10", no_node).await.is_err());
        let mut reassign = action("换节点重派");
        reassign.node = " devbox ".to_string();
        let reassigned = state.task_action("#10", reassign).await.unwrap();
        assert_eq!(reassigned.meta, "约束 devbox");
        assert_eq!(reassigned.status, "待办");
        assert_eq!(reassigned.fd_events, "创建 · 待派发 · 重派 · devbox");

        let mut edit = action("改任务再跑");
        edit.meta = "新约束".to_string();
        edit.acceptance = "新验收".to_string();
        let edited = state.task_action("#10", edit).await.unwrap();
        assert_eq!(edited.status, "在跑");
        assert_eq!(edited.meta, "新约束");
        assert_eq!(edited.fd_acceptance, "新验收");

        let merged = state.task_action("#10", action("合入")).await.unwrap();
        assert_eq!(merged.status, "完成");
        assert_eq!(merged.meta, "新约束");
        assert_eq!(merged.fd_acceptance, "新验收");
        assert!(merged.fd_events.ends_with("合入"));

        let legacy = state.task_action("#9", action("合入")).await.unwrap();
        assert_eq!(legacy.fd_events, "合入");
    }

    /// A state with two environments and a projected task, so each test below
    /// starts from the same board without repeating the seed SQL.
    async fn seeded() -> ProjectState {
        let state = state().await;
        for environment in ["主环境", "实验沙箱"] {
            sqlx::query("INSERT INTO environments (name) VALUES (?1)")
                .bind(environment)
                .execute(&state.pool)
                .await
                .unwrap();
        }
        sqlx::raw_sql(
            "INSERT INTO project_tasks (id, title, status, meta, why, fd_step, fd_review, fd_bugs, fd_report, fd_git_ref, fd_events, project) VALUES ('#42', '迁移脚本 schema 冲突', '等你决定', '迁移幂等；测试全绿', '残留 worktree', '步骤3 开发', '第1轮', '1（🔴 迁移幂等）', '.mdflow/milestones/v0.1.7-reports/round1/step4b-code-review.md', '77b78ad', '审批 · 等待决定', 'Docs');
             INSERT INTO project_tasks (id, title, status) VALUES ('#59', '修 session 导入 cwd 回退', '在跑');",
        )
        .execute(&state.pool)
        .await
        .unwrap();
        state
    }

    #[tokio::test]
    async fn decisions_require_the_owning_project_and_a_known_decision() {
        let state = seeded().await;
        // A task that belongs to another project is not addressable through it.
        assert!(state.decide_task("Other", "#42", "审批", "").await.is_err());
        sqlx::query("INSERT INTO projects (name, environment) VALUES ('Core', '主环境')")
            .execute(&state.pool)
            .await
            .unwrap();
        assert_eq!(
            state
                .decide_task("Core", "#42", "审批", "")
                .await
                .err()
                .map(|error| error.to_string()),
            Some("task does not belong to this project".to_string())
        );
        assert!(state
            .decide_task("Missing", "#42", "审批", "")
            .await
            .is_err());
        assert!(state.decide_task("Docs", "#99", "审批", "").await.is_err());
        assert!(state.decide_task("Docs", "#42", "未知", "").await.is_err());
        state
            .decide_task("Docs", "#42", "审批", "允许")
            .await
            .unwrap();
        let notice = sqlx::query_as::<_, (String, String, String)>(
            "SELECT kind, task_id, meta FROM notifications",
        )
        .fetch_one(&state.pool)
        .await
        .unwrap();
        assert_eq!(
            notice,
            ("审批".to_string(), "#42".to_string(), "允许".to_string())
        );
        let audit: (String, String, String, String) =
            sqlx::query_as("SELECT object, action, source, result FROM audit")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(
            audit,
            (
                "#42".to_string(),
                "task/审批".to_string(),
                "页面".to_string(),
                OUTCOME_OK.to_string()
            )
        );
    }

    #[tokio::test]
    async fn overview_projects_mdflow_fields_and_counts_stats() {
        let state = seeded().await;
        let overview = state.overview_data().await.unwrap();
        assert_eq!(overview.stats.pending_decision, 1);
        assert_eq!(overview.stats.running, 1);
        let task = overview.tasks.iter().find(|task| task.id == "#42").unwrap();
        assert_eq!(task.fd_step, "步骤3 开发");
        assert_eq!(task.fd_review, "第1轮");
        assert_eq!(task.fd_bugs, "1（🔴 迁移幂等）");
        assert_eq!(
            task.fd_report,
            ".mdflow/milestones/v0.1.7-reports/round1/step4b-code-review.md"
        );
        assert_eq!(task.fd_git_ref, "77b78ad");
        assert_eq!(task.fd_events, "审批 · 等待决定");
    }

    #[tokio::test]
    async fn project_create_validates_name_and_environment() {
        let state = seeded().await;
        assert!(!state.exists("Foundry Core").await.unwrap());
        let created = state
            .create(ProjectCreateRequest {
                name: "Docs".to_string(),
                environment: "主环境".to_string(),
            })
            .await
            .unwrap();
        assert_eq!(created.name, "Docs");
        assert_eq!(created.environment, "主环境");
        assert!(state.exists("Docs").await.unwrap());
        assert!(state
            .create(ProjectCreateRequest {
                name: "Docs".to_string(),
                environment: "实验沙箱".to_string(),
            })
            .await
            .is_err());
        assert!(state
            .create(ProjectCreateRequest {
                name: "Orphan".to_string(),
                environment: "不存在".to_string(),
            })
            .await
            .is_err());
        assert!(state
            .create(ProjectCreateRequest {
                name: "  ".to_string(),
                environment: "主环境".to_string(),
            })
            .await
            .is_err());
    }

    #[tokio::test]
    async fn rename_moves_tasks_and_archive_hides_the_project() {
        let state = seeded().await;
        state
            .create(ProjectCreateRequest {
                name: "Docs".to_string(),
                environment: "主环境".to_string(),
            })
            .await
            .unwrap();
        let renamed = state
            .rename(
                "Docs",
                ProjectRenameRequest {
                    name: "Docs V2".to_string(),
                },
            )
            .await
            .unwrap();
        assert_eq!(renamed.name, "Docs V2");
        let owned: String =
            sqlx::query_scalar("SELECT project FROM project_tasks WHERE id = '#42'")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(owned, "Docs V2");
        assert!(state
            .rename(
                "Missing",
                ProjectRenameRequest {
                    name: "Nope".to_string()
                }
            )
            .await
            .is_err());
        assert!(state
            .rename(
                "Docs V2",
                ProjectRenameRequest {
                    name: " ".to_string()
                }
            )
            .await
            .is_err());
        state
            .create(ProjectCreateRequest {
                name: "Other".to_string(),
                environment: "主环境".to_string(),
            })
            .await
            .unwrap();
        assert!(state
            .rename(
                "Docs V2",
                ProjectRenameRequest {
                    name: "Other".to_string()
                }
            )
            .await
            .is_err());
        let archived = state
            .archive("Docs V2", ProjectArchiveRequest { archived: true })
            .await
            .unwrap();
        assert!(archived.archived);
        assert_eq!(state.overview_data().await.unwrap().projects.len(), 1);
        assert!(state
            .archive("Missing", ProjectArchiveRequest { archived: true })
            .await
            .is_err());
    }

    #[tokio::test]
    async fn delete_removes_project_and_its_tasks() {
        let state = state().await;
        sqlx::query("INSERT INTO environments (name) VALUES ('主环境')")
            .execute(&state.pool)
            .await
            .unwrap();
        state
            .create(ProjectCreateRequest {
                name: "Docs".to_string(),
                environment: "主环境".to_string(),
            })
            .await
            .unwrap();
        state
            .create_task(
                "Docs",
                TaskCreateRequest {
                    title: "t".to_string(),
                    meta: String::new(),
                    acceptance: String::new(),
                },
            )
            .await
            .unwrap();
        assert!(state.delete("Missing").await.is_err());
        state.delete("Docs").await.unwrap();
        assert!(!state.exists("Docs").await.unwrap());
        let tasks: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM project_tasks WHERE project = 'Docs'")
                .fetch_one(&state.pool)
                .await
                .unwrap();
        assert_eq!(tasks, 0);
    }
}
