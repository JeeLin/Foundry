//! Persistence for the queue of commands sent to nodes.
//!
//! Session starts and permission decisions both queue commands, so this lives
//! outside either module.

use crate::api::AppError;
use crate::auth::unix_seconds;
use crate::crypto::CredentialCipher;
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
    cipher: Option<&CredentialCipher>,
) -> Result<(), AppError> {
    // The payload can carry a decrypted provider credential. It must be
    // sealed at rest in `node_commands` and decrypted only when a heartbeat
    // actually delivers it to the owning node.
    let stored = match cipher {
        Some(cipher) => cipher.encrypt(payload)?,
        None => payload.to_string(),
    };
    let now = unix_seconds();
    sqlx::query(&format!(
        "INSERT INTO node_commands (node_name, kind, payload, status, result, created_at, updated_at) VALUES (?1, ?2, ?3, '{COMMAND_PENDING}', '', ?4, ?4)"
    ))
    .bind(node_name)
    .bind(kind)
    .bind(&stored)
    .bind(now)
    .execute(&mut *connection)
    .await?;
    trim_commands(connection, MAX_COMMANDS).await
}

/// Decrypts a stored command payload for delivery to a node. A command
/// queued before a cipher was configured stays readable as plaintext only
/// when it contains no `v1:` envelope.
pub fn decrypt_payload(
    stored: &str,
    cipher: Option<&CredentialCipher>,
) -> Result<String, AppError> {
    if stored.starts_with("v1:") {
        let cipher = cipher.ok_or_else(|| {
            AppError::Internal("credential cipher is not configured".to_string())
        })?;
        cipher.decrypt(stored)
    } else {
        Ok(stored.to_string())
    }
}
