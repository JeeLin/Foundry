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
    pub tag: String,
    pub node: String,
    pub agent_session_id: String,
    pub bypass: bool,
    pub status: String,
    pub created_at: u64,
    pub updated_at: u64,
}

pub(crate) async fn list_sessions(pool: &SqlitePool) -> Result<Vec<ChatSession>, AppError> {
    let rows = sqlx::query(
        "SELECT id, title, message, environment, agent, model_provider, model, tag, node, agent_session_id, bypass, status, created_at, updated_at FROM chat_sessions ORDER BY updated_at DESC, created_at DESC, id",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(session_from_row).collect())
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
    let rows = sqlx::query(
        "SELECT id, title, message, environment, agent, model_provider, model, tag, node, agent_session_id, bypass, status, created_at, updated_at FROM chat_sessions WHERE id = ?1",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(session_from_row).next())
}

pub(crate) async fn fetch_session(pool: &SqlitePool, id: &str) -> Result<ChatSession, AppError> {
    let rows = sqlx::query(
        "SELECT id, title, message, environment, agent, model_provider, model, tag, node, agent_session_id, bypass, status, created_at, updated_at FROM chat_sessions WHERE id = ?1",
    )
    .bind(id)
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(session_from_row)
        .next()
        .ok_or(AppError::BadRequest("会话不存在"))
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
        tag: row.get(7),
        node: row.get(8),
        agent_session_id: row.get(9),
        bypass: row.get::<i64, _>(10) != 0,
        status: row.get(11),
        created_at: row.get::<i64, _>(12) as u64,
        updated_at: row.get::<i64, _>(13) as u64,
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
