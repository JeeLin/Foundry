//! Controlled storage for files uploaded as conversation input. Uploads are
//! validated before they touch disk, owned by at most one session, and loaded
//! back only when a session command is built for the node.

use crate::api::AppError;
use base64::Engine;
use protocol::SessionAttachmentPayload;
use serde::{Deserialize, Serialize};
use sqlx::{SqliteConnection, SqlitePool};
use std::path::Path;

pub const MAX_ATTACHMENT_BYTES: usize = 5 * 1024 * 1024;
pub const MAX_ATTACHMENTS: usize = 5;

const ALLOWED_MIMES: [&str; 9] = [
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "text/plain",
    "text/markdown",
    "text/csv",
    "application/json",
    "application/pdf",
];

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AttachmentInfo {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
}

fn invalid(message: impl Into<String>) -> AppError {
    AppError::InvalidRequest(message.into())
}

fn safe_name(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "attachment".to_string()
    } else {
        cleaned
    }
}

pub fn clean_name(raw: &str) -> Result<String, AppError> {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or_default().trim();
    if base.is_empty()
        || base == "."
        || base == ".."
        || base.chars().any(char::is_control)
        || base.chars().count() > 255
    {
        return Err(invalid("附件文件名无效"));
    }
    Ok(base.to_string())
}

pub fn clean_mime(raw: &str) -> Result<String, AppError> {
    let mime = raw.trim().to_ascii_lowercase();
    if !ALLOWED_MIMES.contains(&mime.as_str()) {
        return Err(invalid(format!("不支持的附件类型：{mime}")));
    }
    Ok(mime)
}

pub fn validate_upload(name: &str, mime: &str, bytes: &[u8]) -> Result<(String, String), AppError> {
    let name = clean_name(name)?;
    let mime = clean_mime(mime)?;
    if bytes.is_empty() {
        return Err(invalid("附件不能为空"));
    }
    if bytes.len() > MAX_ATTACHMENT_BYTES {
        return Err(invalid(format!(
            "单个附件不能超过 {} MiB",
            MAX_ATTACHMENT_BYTES / (1024 * 1024)
        )));
    }
    Ok((name, mime))
}

pub async fn store_upload(
    pool: &SqlitePool,
    root: &Path,
    session_id: &str,
    name: &str,
    mime: &str,
    bytes: &[u8],
) -> Result<AttachmentInfo, AppError> {
    let (name, mime) = validate_upload(name, mime, bytes)?;
    let id = crate::auth::random_token();
    write_attachment(root, &id, bytes)?;
    let info = AttachmentInfo {
        id: id.clone(),
        name,
        mime,
        size: bytes.len() as u64,
    };
    sqlx::query(
        "INSERT INTO session_attachments (id, session_id, name, mime, size, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )
    .bind(&info.id)
    .bind(session_id)
    .bind(&info.name)
    .bind(&info.mime)
    .bind(info.size as i64)
    .bind(crate::auth::unix_seconds())
    .execute(pool)
    .await?;
    Ok(info)
}

fn write_attachment(root: &Path, id: &str, bytes: &[u8]) -> Result<(), AppError> {
    std::fs::create_dir_all(root).map_err(|error| {
        AppError::Internal(format!("无法创建附件目录 {}: {error}", root.display()))
    })?;
    std::fs::write(root.join(safe_name(id)), bytes)
        .map_err(|error| AppError::Internal(format!("无法保存附件 {id}: {error}")))?;
    Ok(())
}

pub async fn bind_attachments(
    connection: &mut SqliteConnection,
    session_id: &str,
    ids: &[String],
) -> Result<Vec<AttachmentInfo>, AppError> {
    if ids.len() > MAX_ATTACHMENTS {
        return Err(invalid(format!("最多附加 {MAX_ATTACHMENTS} 个文件")));
    }
    let mut infos = Vec::with_capacity(ids.len());
    for id in ids {
        let row: Option<(String, String, String, String, i64)> = sqlx::query_as(
            "SELECT id, session_id, name, mime, size FROM session_attachments WHERE id = ?1",
        )
        .bind(id)
        .fetch_optional(&mut *connection)
        .await?;
        let Some((_id, owner, name, mime, size)) = row else {
            return Err(invalid(format!("附件不存在：{id}")));
        };
        if !owner.is_empty() && owner != session_id {
            return Err(invalid(format!("附件已属于其他会话：{id}")));
        }
        if owner.is_empty() {
            sqlx::query("UPDATE session_attachments SET session_id = ?1 WHERE id = ?2")
                .bind(session_id)
                .bind(id)
                .execute(&mut *connection)
                .await?;
        }
        infos.push(AttachmentInfo {
            id: id.clone(),
            name,
            mime,
            size: size as u64,
        });
    }
    Ok(infos)
}

pub async fn load_payloads(
    connection: &mut SqliteConnection,
    root: &Path,
    session_id: &str,
    ids: &[String],
) -> Result<Vec<SessionAttachmentPayload>, AppError> {
    if ids.len() > MAX_ATTACHMENTS {
        return Err(invalid(format!("最多附加 {MAX_ATTACHMENTS} 个文件")));
    }
    let mut payloads = Vec::with_capacity(ids.len());
    for id in ids {
        let row: Option<(String, String, i64)> = sqlx::query_as(
            "SELECT name, mime, size FROM session_attachments WHERE id = ?1 AND session_id = ?2",
        )
        .bind(id)
        .bind(session_id)
        .fetch_optional(&mut *connection)
        .await?;
        let (name, mime, size) =
            row.ok_or_else(|| invalid(format!("附件不存在或不属于当前会话：{id}")))?;
        let bytes = std::fs::read(root.join(safe_name(id)))
            .map_err(|error| AppError::Internal(format!("无法读取附件 {id}: {error}")))?;
        payloads.push(SessionAttachmentPayload {
            id: id.clone(),
            name,
            mime,
            size: size as u64,
            data_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
        });
    }
    Ok(payloads)
}

/// Removes every attachment row and stored file owned by a session. Missing
/// files are ignored so a partially cleaned directory still finishes.
pub async fn delete_session_attachments(
    connection: &mut SqliteConnection,
    root: &Path,
    session_id: &str,
) -> Result<(), AppError> {
    let ids: Vec<String> =
        sqlx::query_scalar("SELECT id FROM session_attachments WHERE session_id = ?1")
            .bind(session_id)
            .fetch_all(&mut *connection)
            .await?;
    for id in &ids {
        let path = root.join(safe_name(id));
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(AppError::Internal(format!(
                    "无法删除附件 {}: {error}",
                    path.display()
                )))
            }
        }
    }
    sqlx::query("DELETE FROM session_attachments WHERE session_id = ?1")
        .bind(session_id)
        .execute(&mut *connection)
        .await?;
    Ok(())
}

pub fn summary(items: &[AttachmentInfo]) -> String {
    items
        .iter()
        .map(|item| format!("{} · {} · {} B", item.name, item.mime, item.size))
        .collect::<Vec<_>>()
        .join("；")
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use std::path::PathBuf;

    async fn pool() -> SqlitePool {
        crate::db::open_in_memory().await.unwrap()
    }

    fn dir(tag: &str) -> PathBuf {
        crate::db::temp_dir(tag)
    }

    #[test]
    fn attachment_name_and_mime_validation() {
        assert_eq!(clean_name("C:\\temp\\report.pdf").unwrap(), "report.pdf");
        assert_eq!(clean_name("report.txt").unwrap(), "report.txt");
        for bad in ["", ".", "..", "bad\nname", &"x".repeat(256)] {
            assert!(clean_name(bad).is_err(), "expected {bad:?} to be rejected");
        }
        assert_eq!(clean_mime(" IMAGE/PNG ").unwrap(), "image/png");
        assert!(clean_mime("application/x-msdownload").is_err());
        assert!(validate_upload("a.txt", "text/plain", b"").is_err());
        assert!(
            validate_upload("a.txt", "text/plain", &vec![0; MAX_ATTACHMENT_BYTES + 1]).is_err()
        );
        assert_eq!(
            validate_upload("a.txt", "text/plain", b"ok").unwrap(),
            ("a.txt".to_string(), "text/plain".to_string())
        );
        assert_eq!(safe_name(""), "attachment");
        assert_eq!(safe_name("a/b"), "a_b");
    }

    #[tokio::test]
    async fn uploads_are_stored_loaded_and_bound_to_one_session() {
        let pool = pool().await;
        let root = dir("attachment-store");
        let info = store_upload(&pool, &root, "", "note.txt", "text/plain", b"hello")
            .await
            .unwrap();
        assert_eq!(info.name, "note.txt");
        assert_eq!(info.size, 5);
        assert_eq!(std::fs::read(root.join(&info.id)).unwrap(), b"hello");

        let mut connection = pool.acquire().await.unwrap();
        assert!(bind_attachments(&mut connection, "s1", &Vec::new())
            .await
            .unwrap()
            .is_empty());
        let bound = bind_attachments(&mut connection, "s1", std::slice::from_ref(&info.id))
            .await
            .unwrap();
        assert_eq!(bound, vec![info.clone()]);
        let again = bind_attachments(&mut connection, "s1", std::slice::from_ref(&info.id))
            .await
            .unwrap();
        assert_eq!(again, vec![info.clone()]);
        assert!(
            bind_attachments(&mut connection, "s2", std::slice::from_ref(&info.id))
                .await
                .is_err()
        );
        assert!(
            bind_attachments(&mut connection, "s1", &["missing".to_string()])
                .await
                .is_err()
        );
        let too_many = vec!["x".to_string(); MAX_ATTACHMENTS + 1];
        assert!(bind_attachments(&mut connection, "s1", &too_many)
            .await
            .is_err());

        let payloads = load_payloads(&mut connection, &root, "s1", std::slice::from_ref(&info.id))
            .await
            .unwrap();
        assert_eq!(payloads[0].name, "note.txt");
        assert_eq!(
            payloads[0].data_base64,
            base64::engine::general_purpose::STANDARD.encode(b"hello")
        );
        assert!(
            load_payloads(&mut connection, &root, "s2", std::slice::from_ref(&info.id))
                .await
                .is_err()
        );
        assert!(load_payloads(&mut connection, &root, "s1", &too_many)
            .await
            .is_err());
        assert!(load_payloads(&mut connection, &root, "s1", &[])
            .await
            .unwrap()
            .is_empty());
        std::fs::remove_file(root.join(&info.id)).unwrap();
        assert!(
            load_payloads(&mut connection, &root, "s1", std::slice::from_ref(&info.id))
                .await
                .is_err()
        );
        assert_eq!(
            summary(std::slice::from_ref(&info)),
            "note.txt · text/plain · 5 B"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn attachment_storage_reports_disk_errors() {
        let pool = pool().await;
        let root = dir("attachment-errors");
        std::fs::create_dir_all(&root).unwrap();
        let blocker = root.join("blocked");
        std::fs::write(&blocker, b"file").unwrap();
        assert!(store_upload(
            &pool,
            &blocker.join("child"),
            "",
            "a.txt",
            "text/plain",
            b"x"
        )
        .await
        .is_err());
        std::fs::create_dir_all(root.join("taken")).unwrap();
        assert!(write_attachment(&root, "taken", b"x").is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn delete_session_attachments_removes_files_and_rows() {
        let pool = pool().await;
        let root = dir("attachment-delete");
        let kept = store_upload(&pool, &root, "s1", "a.txt", "text/plain", b"a")
            .await
            .unwrap();
        let other = store_upload(&pool, &root, "s2", "b.txt", "text/plain", b"b")
            .await
            .unwrap();
        std::fs::remove_file(root.join(&kept.id)).unwrap();
        let mut connection = pool.acquire().await.unwrap();
        delete_session_attachments(&mut connection, &root, "s1")
            .await
            .unwrap();
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM session_attachments WHERE session_id = 's1'")
                .fetch_one(&mut *connection)
                .await
                .unwrap();
        assert_eq!(count, 0);
        assert!(!root.join(&kept.id).exists());
        assert!(root.join(&other.id).exists());
        let remaining: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM session_attachments WHERE session_id = 's2'")
                .fetch_one(&mut *connection)
                .await
                .unwrap();
        assert_eq!(remaining, 1);
        drop(connection);

        // A file path that is a directory makes removal fail with a readable error.
        let blocked = store_upload(&pool, &root, "s3", "c.txt", "text/plain", b"c")
            .await
            .unwrap();
        std::fs::remove_file(root.join(&blocked.id)).unwrap();
        std::fs::create_dir_all(root.join(&blocked.id)).unwrap();
        let mut connection = pool.acquire().await.unwrap();
        assert!(delete_session_attachments(&mut connection, &root, "s3")
            .await
            .is_err());
        drop(connection);
        let _ = std::fs::remove_dir_all(root);
    }
}
