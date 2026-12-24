use crate::api::AppError;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};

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
    Ok(rows
        .into_iter()
        .map(|row| ChatSession {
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
        })
        .collect())
}
