use crate::auth::AppError;
use axum::extract::{Path as AxumPath, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use std::collections::HashMap;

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
    pub async fn ensure_owned(&self, project: &str, task_id: &str) -> Result<(), AppError> {
        let owner: Option<String> =
            sqlx::query_scalar("SELECT project FROM project_tasks WHERE id = ?1")
                .bind(task_id)
                .fetch_optional(&self.pool)
                .await?;
        match owner {
            None => Err(AppError::BadRequest("task not found")),
            Some(owner) if owner != project => {
                Err(AppError::BadRequest("task does not belong to this project"))
            }
            Some(_) => Ok(()),
        }
    }

    pub async fn task(&self, task_id: &str) -> Result<ProjectTask, AppError> {
        let row = sqlx::query(
            "SELECT id, title, status, meta, why, fd_acceptance, fd_step, fd_review, fd_bugs, fd_report, fd_git_ref, fd_events, project FROM project_tasks WHERE id = ?1",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(AppError::BadRequest("task not found"))?;
        Ok(Self::task_from_row(&row))
    }

    pub async fn create_task(
        &self,
        project: &str,
        request: TaskCreateRequest,
    ) -> Result<ProjectTask, AppError> {
        if !self.exists(project).await? {
            return Err(AppError::BadRequest("project not found"));
        }
        let title = request.title.trim();
        if title.is_empty() {
            return Err(AppError::BadRequest("task title is required"));
        }
        let next: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(CAST(SUBSTR(id, 2) AS INTEGER)), 0) + 1 FROM project_tasks WHERE id LIKE '#%'",
        )
        .fetch_one(&self.pool)
        .await?;
        let id = format!("#{next}");
        sqlx::query(
            "INSERT INTO project_tasks (id, title, status, meta, why, fd_acceptance, fd_step, fd_review, fd_bugs, fd_report, fd_git_ref, fd_events, project) VALUES (?1, ?2, '待办', ?3, '', ?4, '', '', '', '', '', '创建 · 待派发', ?5)",
        )
        .bind(&id)
        .bind(title)
        .bind(request.meta.trim())
        .bind(request.acceptance.trim())
        .bind(project)
        .execute(&self.pool)
        .await?;
        self.task(&id).await
    }

    pub async fn task_action(
        &self,
        task_id: &str,
        request: TaskActionRequest,
    ) -> Result<ProjectTask, AppError> {
        let current = self.task(task_id).await?;
        let (status, event) = match request.action.as_str() {
            "换节点重派" => {
                let node = request.node.trim();
                if node.is_empty() {
                    return Err(AppError::BadRequest("node is required"));
                }
                ("待办", format!("重派 · {node}"))
            }
            "改任务再跑" => ("在跑", "改任务再跑".to_string()),
            "合入" => ("完成", "合入".to_string()),
            _ => return Err(AppError::BadRequest("invalid task action")),
        };
        let meta = if request.action == "换节点重派" {
            format!("约束 {}", request.node.trim())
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
        let count = |status: &'static str| async move {
            let count: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM project_tasks WHERE status = ?1")
                    .bind(status)
                    .fetch_one(&self.pool)
                    .await?;
            Ok::<u64, AppError>(count as u64)
        };
        let stats = ProjectStats {
            running: count("在跑").await?,
            pending_decision: count("等你决定").await?,
            pending_acceptance: count("待验收").await?,
            recent_failed: count("失败").await?,
        };
        let tasks = sqlx::query(
            "SELECT id, title, status, meta, why, fd_acceptance, fd_step, fd_review, fd_bugs, fd_report, fd_git_ref, fd_events, project FROM project_tasks ORDER BY rowid",
        )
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

    pub async fn task_context(&self, task_id: &str) -> Result<HashMap<String, String>, AppError> {
        let row = sqlx::query(
            "SELECT fd_step, fd_review, fd_bugs, fd_report, fd_git_ref FROM project_tasks WHERE id = ?1",
        )
        .bind(task_id)
        .fetch_optional(&self.pool)
        .await?;
        let row = row.ok_or(AppError::BadRequest("task not found"))?;
        Ok(HashMap::from([
            ("step".to_string(), row.get(0)),
            ("review".to_string(), row.get(1)),
            ("bugs".to_string(), row.get(2)),
            ("report".to_string(), row.get(3)),
            ("gitRef".to_string(), row.get(4)),
        ]))
    }

    pub async fn create(&self, request: ProjectCreateRequest) -> Result<Project, AppError> {
        let name = request.name.trim();
        if name.is_empty() {
            return Err(AppError::BadRequest("project name is required"));
        }
        if self.exists(name).await? {
            return Err(AppError::BadRequest("project already exists"));
        }
        let environment = request.environment.trim();
        let environment_exists: Option<i64> =
            sqlx::query_scalar("SELECT 1 FROM environments WHERE name = ?1")
                .bind(environment)
                .fetch_optional(&self.pool)
                .await?;
        if environment_exists.is_none() {
            return Err(AppError::BadRequest("environment not found"));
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
            return Err(AppError::BadRequest("project name is required"));
        }
        let current = sqlx::query("SELECT environment, archived FROM projects WHERE name = ?1")
            .bind(name)
            .fetch_optional(&self.pool)
            .await?;
        let current = current.ok_or(AppError::BadRequest("project not found"))?;
        let environment: String = current.get(0);
        let archived: i64 = current.get(1);
        if next != name {
            let duplicate: Option<i64> =
                sqlx::query_scalar("SELECT 1 FROM projects WHERE name = ?1")
                    .bind(next)
                    .fetch_optional(&self.pool)
                    .await?;
            if duplicate.is_some() {
                return Err(AppError::BadRequest("project already exists"));
            }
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
            return Err(AppError::BadRequest("project not found"));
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
        let environment = environment.ok_or(AppError::BadRequest("project not found"))?;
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
    if !state.exists(&name).await? {
        return Err(AppError::BadRequest("project not found"));
    }
    state.ensure_owned(&name, &id).await?;
    Ok(Json(state.task_action(&id, request).await?))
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
) -> Result<Json<crate::auth::OkResponse>, AppError> {
    state.delete(&name).await?;
    Ok(Json(crate::auth::OkResponse { ok: true }))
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
        assert!(state.ensure_owned("Core", "#10").await.is_ok());
        assert!(state.ensure_owned("Other", "#10").await.is_err());
        assert!(state.ensure_owned("Core", "#99").await.is_err());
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

    #[tokio::test]
    async fn project_crud_and_stats_keep_archive_state() {
        let state = state().await;
        let overview = state.overview_data().await.unwrap();
        assert!(overview.projects.is_empty());
        assert!(overview.tasks.is_empty());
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
