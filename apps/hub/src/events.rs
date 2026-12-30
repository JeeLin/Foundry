use crate::api::AppError;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqliteConnection, SqlitePool};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ChatSession {
    pub id: String,
    pub title: String,
    pub message: String,
    pub environment: String,
    pub agent: String,
    pub model_provider: String,
    pub model: String,
    pub project_id: String,
    pub node: String,
    pub agent_session_id: String,
    /// Absolute working directory of this session on its node; empty until the node resolves it.
    pub work_dir: String,
    pub bypass: bool,
    pub status: String,
    pub created_at: u64,
    pub updated_at: u64,
    pub fd_flow: String,
    pub fd_step_current: String,
    pub fd_step_done: u64,
    pub fd_step_total: u64,
    pub base_commit: String,
    pub fd_work_branch: String,
    pub fd_node_id: String,
    pub fd_pr_url: String,
    pub fd_transfer_to: String,
    pub fd_merge_state: String,
    pub fd_switch_state: String,
    pub fd_issue_number: u64,
    pub fd_issue_url: String,
    pub fd_issue_title: String,
    pub archived: bool,
}

pub(crate) const SESSION_COLUMNS: &str =
    "id, title, message, environment, agent, model_provider, model, project_id, node, agent_session_id, bypass, status, work_dir, created_at, updated_at, fd_flow, fd_step_current, fd_step_done, fd_step_total, base_commit, fd_work_branch, fd_node_id, fd_pr_url, fd_transfer_to, fd_merge_state, fd_switch_state, fd_issue_number, fd_issue_url, fd_issue_title, archived";

pub(crate) const SESSION_NOT_FOUND: &str = "会话不存在";

pub(crate) async fn list_sessions(
    pool: &SqlitePool,
    include_archived: bool,
) -> Result<Vec<ChatSession>, AppError> {
    let archived_filter = if include_archived {
        ""
    } else {
        "chat_sessions.archived = 0 AND "
    };
    let rows = sqlx::query(&format!(
        "SELECT {SESSION_COLUMNS} FROM chat_sessions WHERE {archived_filter}NOT EXISTS (SELECT 1 FROM projects p WHERE p.id = chat_sessions.project_id AND p.archived = 1) ORDER BY updated_at DESC, created_at DESC, id"
    ))
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(session_from_row).collect())
}

/// One projected ACP plan step stored in `session_steps`. `status` keeps the
/// ACP enum verbatim (`pending` / `in_progress` / `completed`).
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SessionStep {
    pub session_id: String,
    pub seq: i64,
    pub title: String,
    pub status: String,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub attempt: i64,
    pub fd_detail: serde_json::Value,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SessionEvent {
    pub id: u64,
    pub session_id: String,
    pub kind: String,
    pub body: String,
    pub tool_name: String,
    pub tool_detail: String,
    pub diff: String,
    pub created_at: u64,
}

pub(crate) async fn get_session(
    pool: &SqlitePool,
    id: &str,
) -> Result<Option<ChatSession>, AppError> {
    let row = sqlx::query(&format!(
        "SELECT {SESSION_COLUMNS} FROM chat_sessions WHERE id = ?1"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(session_from_row))
}

pub(crate) async fn fetch_session(pool: &SqlitePool, id: &str) -> Result<ChatSession, AppError> {
    get_session(pool, id)
        .await?
        .ok_or_else(|| AppError::InvalidRequest(SESSION_NOT_FOUND.to_string()))
}

pub(crate) fn session_from_row(row: sqlx::sqlite::SqliteRow) -> ChatSession {
    ChatSession {
        id: row.get(0),
        title: row.get(1),
        message: row.get(2),
        environment: row.get(3),
        agent: row.get(4),
        model_provider: row.get(5),
        model: row.get(6),
        project_id: row.get(7),
        node: row.get(8),
        agent_session_id: row.get(9),
        bypass: row.get::<i64, _>(10) != 0,
        status: row.get(11),
        work_dir: row.get(12),
        created_at: row.get::<i64, _>(13) as u64,
        updated_at: row.get::<i64, _>(14) as u64,
        fd_flow: row.get(15),
        fd_step_current: row.get(16),
        fd_step_done: row.get::<i64, _>(17) as u64,
        fd_step_total: row.get::<i64, _>(18) as u64,
        base_commit: row.get(19),
        fd_work_branch: row.get(20),
        fd_node_id: row.get(21),
        fd_pr_url: row.get(22),
        fd_transfer_to: row.get(23),
        fd_merge_state: row.get(24),
        fd_switch_state: row.get(25),
        fd_issue_number: row.get::<i64, _>(26) as u64,
        fd_issue_url: row.get(27),
        fd_issue_title: row.get(28),
        archived: row.get::<i64, _>(29) != 0,
    }
}

pub(crate) async fn insert_event(
    connection: &mut SqliteConnection,
    session_id: &str,
    kind: &str,
    body: &str,
) -> Result<SessionEvent, AppError> {
    let created_at = crate::auth::unix_seconds();
    let row = sqlx::query(
        "INSERT INTO session_events (session_id, kind, body, created_at) VALUES (?1, ?2, ?3, ?4) RETURNING id, session_id, kind, body, tool_name, tool_detail, diff, created_at",
    )
    .bind(session_id)
    .bind(kind)
    .bind(body)
    .bind(created_at)
    .fetch_one(connection)
    .await?;
    Ok(event_from_row(&row))
}

/// Stores one projected conversation event with its tool fields. Kind, body
/// and tool columns all come from the node's projection of an ACP update.
pub(crate) async fn insert_event_full(
    connection: &mut SqliteConnection,
    session_id: &str,
    kind: &str,
    body: &str,
    tool_name: &str,
    tool_detail: &str,
) -> Result<SessionEvent, AppError> {
    let created_at = crate::auth::unix_seconds();
    let row = sqlx::query(
        "INSERT INTO session_events (session_id, kind, body, tool_name, tool_detail, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6) RETURNING id, session_id, kind, body, tool_name, tool_detail, diff, created_at",
    )
    .bind(session_id)
    .bind(kind)
    .bind(body)
    .bind(tool_name)
    .bind(tool_detail)
    .bind(created_at)
    .fetch_one(connection)
    .await?;
    Ok(event_from_row(&row))
}

/// Finds the chat session linked to an agent's own session id. The link is
/// written when the node reports the started session's agent id.
pub(crate) async fn find_session_by_agent_id(
    connection: &mut SqliteConnection,
    agent_session_id: &str,
) -> Result<Option<String>, AppError> {
    let row =
        sqlx::query_scalar("SELECT id FROM chat_sessions WHERE agent_session_id = ?1 LIMIT 1")
            .bind(agent_session_id)
            .fetch_optional(connection)
            .await?;
    Ok(row)
}

pub(crate) async fn list_session_steps(
    pool: &SqlitePool,
    session_id: &str,
) -> Result<Vec<SessionStep>, AppError> {
    let rows = sqlx::query(
        "SELECT session_id, seq, title, status, started_at, finished_at, attempt, fd_detail FROM session_steps WHERE session_id = ?1 ORDER BY seq",
    )
    .bind(session_id)
    .fetch_all(pool)
    .await?;
    let mut steps = Vec::new();
    for row in rows {
        let detail: String = row.get(7);
        steps.push(SessionStep {
            session_id: row.get(0),
            seq: row.get(1),
            title: row.get(2),
            status: row.get(3),
            started_at: row.get(4),
            finished_at: row.get(5),
            attempt: row.get(6),
            fd_detail: serde_json::from_str(&detail).map_err(crate::api::internal_error)?,
        });
    }
    Ok(steps)
}

pub(crate) async fn list_events(
    connection: &mut SqliteConnection,
    session_id: &str,
) -> Result<Vec<SessionEvent>, AppError> {
    let rows = sqlx::query(
        "SELECT id, session_id, kind, body, tool_name, tool_detail, diff, created_at FROM session_events WHERE session_id = ?1 ORDER BY id",
    )
    .bind(session_id)
    .fetch_all(connection)
    .await?;
    Ok(rows.iter().map(event_from_row).collect())
}

fn event_from_row(row: &sqlx::sqlite::SqliteRow) -> SessionEvent {
    SessionEvent {
        id: row.get::<i64, _>(0) as u64,
        session_id: row.get(1),
        kind: row.get(2),
        body: row.get(3),
        tool_name: row.get(4),
        tool_detail: row.get(5),
        diff: row.get(6),
        created_at: row.get::<i64, _>(7) as u64,
    }
}
