use crate::auth::{initialize, AppError};
use axum::extract::{Path as AxumPath, State};
use axum::Json;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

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
    pub fd_step: String,
    pub fd_review: String,
    pub fd_bugs: String,
    pub fd_report: String,
    pub fd_git_ref: String,
    pub fd_events: String,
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

#[derive(Clone)]
pub struct ProjectState {
    conn: Arc<Mutex<Connection>>,
}

impl ProjectState {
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

    pub fn exists(&self, name: &str) -> Result<bool, AppError> {
        let conn = self.lock()?;
        let found: Option<u8> = conn
            .query_row(
                "SELECT 1 FROM projects WHERE name = ?1",
                params![name],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    pub fn overview_data(&self) -> Result<ProjectOverview, AppError> {
        let conn = self.lock()?;
        let mut stmt = conn.prepare(
            "SELECT name, environment, archived FROM projects WHERE archived = 0 ORDER BY rowid",
        )?;
        let projects = stmt
            .query_map([], |row| {
                Ok(Project {
                    name: row.get(0)?,
                    environment: row.get(1)?,
                    archived: row.get::<_, u8>(2)? != 0,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let query_count = |status: &str| -> Result<u64, AppError> {
            let count = conn.query_row(
                "SELECT COUNT(*) FROM project_tasks WHERE status = ?1",
                params![status],
                |row| row.get(0),
            )?;
            Ok(count)
        };
        let stats = ProjectStats {
            running: query_count("在跑")?,
            pending_decision: query_count("等你决定")?,
            pending_acceptance: query_count("待验收")?,
            recent_failed: query_count("失败")?,
        };
        let mut stmt = conn.prepare(
            "SELECT id, title, status, meta, why, fd_step, fd_review, fd_bugs, fd_report, fd_git_ref, fd_events FROM project_tasks ORDER BY rowid",
        )?;
        let tasks = stmt
            .query_map([], |row| {
                Ok(ProjectTask {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    status: row.get(2)?,
                    meta: row.get(3)?,
                    why: row.get(4)?,
                    fd_step: row.get(5)?,
                    fd_review: row.get(6)?,
                    fd_bugs: row.get(7)?,
                    fd_report: row.get(8)?,
                    fd_git_ref: row.get(9)?,
                    fd_events: row.get(10)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(ProjectOverview {
            projects,
            stats,
            tasks,
        })
    }

    pub fn task_context(&self, task_id: &str) -> Result<HashMap<String, String>, AppError> {
        let conn = self.lock()?;
        let row: Option<(String, String, String, String, String)> = conn
            .query_row(
                "SELECT fd_step, fd_review, fd_bugs, fd_report, fd_git_ref FROM project_tasks WHERE id = ?1",
                params![task_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )
            .optional()?;
        let (step, review, bugs, report, git_ref) =
            row.ok_or(AppError::BadRequest("task not found"))?;
        Ok(HashMap::from([
            ("step".to_string(), step),
            ("review".to_string(), review),
            ("bugs".to_string(), bugs),
            ("report".to_string(), report),
            ("gitRef".to_string(), git_ref),
        ]))
    }

    pub fn create(&self, request: ProjectCreateRequest) -> Result<Project, AppError> {
        let name = request.name.trim();
        if name.is_empty() {
            return Err(AppError::BadRequest("project name is required"));
        }
        let conn = self.lock()?;
        let existing: Option<String> = conn
            .query_row(
                "SELECT name FROM projects WHERE name = ?1",
                params![name],
                |row| row.get(0),
            )
            .optional()?;
        if existing.is_some() {
            return Err(AppError::BadRequest("project already exists"));
        }
        let environment = request.environment.trim();
        let environment_exists: Option<u8> = conn
            .query_row(
                "SELECT 1 FROM environments WHERE name = ?1",
                params![environment],
                |row| row.get(0),
            )
            .optional()?;
        if environment_exists.is_none() {
            return Err(AppError::BadRequest("environment not found"));
        }
        conn.execute(
            "INSERT INTO projects (name, environment, archived) VALUES (?1, ?2, 0)",
            params![name, environment],
        )?;
        Ok(Project {
            name: name.to_string(),
            environment: environment.to_string(),
            archived: false,
        })
    }

    pub fn rename(&self, name: &str, request: ProjectRenameRequest) -> Result<Project, AppError> {
        let next = request.name.trim();
        if next.is_empty() {
            return Err(AppError::BadRequest("project name is required"));
        }
        let conn = self.lock()?;
        let current: Option<(String, u8)> = conn
            .query_row(
                "SELECT environment, archived FROM projects WHERE name = ?1",
                params![name],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let (environment, archived) = current.ok_or(AppError::BadRequest("project not found"))?;
        if next != name {
            let duplicate: Option<u8> = conn
                .query_row(
                    "SELECT 1 FROM projects WHERE name = ?1",
                    params![next],
                    |row| row.get(0),
                )
                .optional()?;
            if duplicate.is_some() {
                return Err(AppError::BadRequest("project already exists"));
            }
        }
        conn.execute(
            "UPDATE projects SET name = ?1 WHERE name = ?2",
            params![next, name],
        )?;
        Ok(Project {
            name: next.to_string(),
            environment,
            archived: archived != 0,
        })
    }

    pub fn archive(&self, name: &str, request: ProjectArchiveRequest) -> Result<Project, AppError> {
        let conn = self.lock()?;
        let environment: Option<String> = conn
            .query_row(
                "SELECT environment FROM projects WHERE name = ?1",
                params![name],
                |row| row.get(0),
            )
            .optional()?;
        let environment = environment.ok_or(AppError::BadRequest("project not found"))?;
        let archived = u8::from(request.archived);
        conn.execute(
            "UPDATE projects SET archived = ?1 WHERE name = ?2",
            params![archived, name],
        )?;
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
    Ok(Json(state.overview_data()?))
}

pub async fn create_handler(
    State(state): State<ProjectState>,
    Json(request): Json<ProjectCreateRequest>,
) -> Result<Json<Project>, AppError> {
    Ok(Json(state.create(request)?))
}

pub async fn rename_handler(
    State(state): State<ProjectState>,
    AxumPath(name): AxumPath<String>,
    Json(request): Json<ProjectRenameRequest>,
) -> Result<Json<Project>, AppError> {
    Ok(Json(state.rename(&name, request)?))
}

pub async fn archive_handler(
    State(state): State<ProjectState>,
    AxumPath(name): AxumPath<String>,
    Json(request): Json<ProjectArchiveRequest>,
) -> Result<Json<Project>, AppError> {
    Ok(Json(state.archive(&name, request)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> ProjectState {
        ProjectState::from_connection(Connection::open_in_memory().unwrap()).unwrap()
    }

    #[test]
    fn project_crud_and_stats_keep_archive_state() {
        let state = state();
        let overview = state.overview_data().unwrap();
        assert!(overview.projects.is_empty());
        assert!(overview.tasks.is_empty());
        {
            let conn = state.conn.lock().unwrap();
            conn.execute("INSERT INTO environments (name) VALUES ('主环境')", [])
                .unwrap();
            conn.execute("INSERT INTO environments (name) VALUES ('实验沙箱')", [])
                .unwrap();
            conn.execute(
                "INSERT INTO project_tasks (id, title, status, meta, why, fd_step, fd_review, fd_bugs, fd_report, fd_git_ref, fd_events) VALUES ('#42', '迁移脚本 schema 冲突', '等你决定', '迁移幂等；测试全绿', '残留 worktree', '步骤3 开发', '第1轮', '1（🔴 迁移幂等）', '.mdflow/milestones/v0.1.7-reports/round1/step4b-code-review.md', '77b78ad', '审批 · 等待决定')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO project_tasks (id, title, status) VALUES ('#59', '修 session 导入 cwd 回退', '在跑')",
                [],
            )
            .unwrap();
        }
        let overview = state.overview_data().unwrap();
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
        assert!(!state.exists("Foundry Core").unwrap());
        let created = state
            .create(ProjectCreateRequest {
                name: "Docs".to_string(),
                environment: "主环境".to_string(),
            })
            .unwrap();
        assert_eq!(created.name, "Docs");
        assert_eq!(created.environment, "主环境");
        assert!(state.exists("Docs").unwrap());
        assert!(state
            .create(ProjectCreateRequest {
                name: "Docs".to_string(),
                environment: "实验沙箱".to_string(),
            })
            .is_err());
        assert!(state
            .create(ProjectCreateRequest {
                name: "Orphan".to_string(),
                environment: "不存在".to_string(),
            })
            .is_err());
        assert!(state
            .create(ProjectCreateRequest {
                name: "  ".to_string(),
                environment: "主环境".to_string(),
            })
            .is_err());
        let renamed = state
            .rename(
                "Docs",
                ProjectRenameRequest {
                    name: "Docs V2".to_string(),
                },
            )
            .unwrap();
        assert_eq!(renamed.name, "Docs V2");
        assert!(state
            .rename(
                "Missing",
                ProjectRenameRequest {
                    name: "Nope".to_string()
                }
            )
            .is_err());
        assert!(state
            .rename(
                "Docs V2",
                ProjectRenameRequest {
                    name: " ".to_string()
                }
            )
            .is_err());
        state
            .create(ProjectCreateRequest {
                name: "Other".to_string(),
                environment: "主环境".to_string(),
            })
            .unwrap();
        assert!(state
            .rename(
                "Docs V2",
                ProjectRenameRequest {
                    name: "Other".to_string()
                }
            )
            .is_err());
        let archived = state
            .archive("Docs V2", ProjectArchiveRequest { archived: true })
            .unwrap();
        assert!(archived.archived);
        assert_eq!(state.overview_data().unwrap().projects.len(), 1);
        assert!(state
            .archive("Missing", ProjectArchiveRequest { archived: true })
            .is_err());
    }
}
