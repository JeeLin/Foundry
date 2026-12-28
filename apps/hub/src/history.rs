//! Append-only history: notifications and the audit trail.
//!
//! Both are written from several domains (node joins, command results, task
//! decisions), so the writers live outside any one of them.

use crate::api::AppError;
use crate::auth::unix_seconds;
use crate::status::{COMMAND_DONE, COMMAND_FAILED, COMMAND_SUPERSEDED};
use sqlx::SqliteConnection;
use std::collections::HashMap;

pub const MAX_NOTIFICATIONS: i64 = 500;
pub const MAX_AUDIT: i64 = 1000;
/// Finished commands are kept for a bounded history: their payloads carry
/// environment configuration and secrets and would otherwise grow forever.
pub const MAX_COMMANDS: i64 = 1000;

/// Keeps only the newest `limit` rows of an append-only history table.
pub async fn trim_history(
    connection: &mut SqliteConnection,
    table: &str,
    limit: i64,
) -> Result<(), AppError> {
    sqlx::query(&format!(
        "DELETE FROM {table} WHERE id <= (SELECT id FROM {table} ORDER BY id DESC LIMIT 1 OFFSET ?1)"
    ))
    .bind(limit)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

/// Keeps the newest `limit` finished commands. Pending and delivered commands
/// are never removed: a node may still pick them up or report them, and the
/// multi-node sync guard still reads failed ones.
pub async fn trim_commands(connection: &mut SqliteConnection, limit: i64) -> Result<(), AppError> {
    sqlx::query(&format!(
        "DELETE FROM node_commands WHERE status IN ('{COMMAND_DONE}', '{COMMAND_FAILED}', '{COMMAND_SUPERSEDED}') AND id <= (SELECT id FROM node_commands ORDER BY id DESC LIMIT 1 OFFSET ?1)"
    ))
    .bind(limit)
    .execute(&mut *connection)
    .await?;
    Ok(())
}

pub async fn notify(
    connection: &mut SqliteConnection,
    kind: &str,
    title: &str,
    meta: &str,
    task_id: &str,
    context: Option<&HashMap<String, String>>,
) -> Result<(), AppError> {
    let context = context.map(|value| {
        let map: serde_json::Map<String, serde_json::Value> = value
            .iter()
            .map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone())))
            .collect();
        serde_json::Value::Object(map).to_string()
    });
    sqlx::query(
        "INSERT INTO notifications (kind, title, meta, read, task_id, context) VALUES (?1, ?2, ?3, 0, ?4, ?5)",
    )
    .bind(kind)
    .bind(title)
    .bind(meta)
    .bind(task_id)
    .bind(context)
    .execute(&mut *connection)
    .await?;
    trim_history(connection, "notifications", MAX_NOTIFICATIONS).await
}

pub async fn record_audit(
    connection: &mut SqliteConnection,
    object: &str,
    action: &str,
    source: &str,
    result: &str,
    detail: &str,
) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO audit (object, action, source, result, detail, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )
    .bind(object)
    .bind(action)
    .bind(source)
    .bind(result)
    .bind(detail)
    .bind(unix_seconds())
    .execute(&mut *connection)
    .await?;
    trim_history(connection, "audit", MAX_AUDIT).await
}
