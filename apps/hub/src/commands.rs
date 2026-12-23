//! Persistence for the queue of commands sent to nodes.
//!
//! Both the runtime (session commands) and the environments domain (config
//! sync) queue commands, so this lives outside either module.

use crate::api::AppError;
use crate::auth::unix_seconds;
use crate::history::{trim_commands, MAX_COMMANDS};
use crate::status::COMMAND_PENDING;
use sqlx::SqliteConnection;

/// Queue a command for a node. The node receives it on its next heartbeat,
/// executes it, and reports the result to `/api/nodes/commands`.
pub async fn enqueue_command(
    connection: &mut SqliteConnection,
    node_name: &str,
    kind: &str,
    payload: &str,
) -> Result<(), AppError> {
    let now = unix_seconds();
    sqlx::query(&format!(
        "INSERT INTO node_commands (node_name, kind, payload, status, result, created_at, updated_at) VALUES (?1, ?2, ?3, '{COMMAND_PENDING}', '', ?4, ?4)"
    ))
    .bind(node_name)
    .bind(kind)
    .bind(payload)
    .bind(now)
    .execute(&mut *connection)
    .await?;
    trim_commands(connection, MAX_COMMANDS).await
}
