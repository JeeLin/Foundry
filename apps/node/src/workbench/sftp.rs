//! Minimal SFTP file browser operations.

use russh_sftp::client::SftpSession;
use russh_sftp::protocol::OpenFlags;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::MAX_TRANSFER_BYTES;

/// Lists one directory. The result shape matches S3 so the web panel can share
/// the same table.
pub async fn list(session: &mut SftpSession, path: &str) -> Result<serde_json::Value, String> {
    let path = if path.trim().is_empty() { "/" } else { path };
    let dir = session
        .read_dir(path)
        .await
        .map_err(|error| format!("SFTP 读取目录失败: {error}"))?;
    let mut rows: Vec<(bool, String, serde_json::Value)> = Vec::new();
    for entry in dir {
        let name = entry.file_name();
        let meta = entry.metadata();
        let full = if path.ends_with('/') {
            format!("{path}{name}")
        } else {
            format!("{path}/{name}")
        };
        rows.push((
            meta.is_dir(),
            name.clone(),
            json!({
                "key": full,
                "name": name,
                "size": meta.len(),
                "modified_at": meta.modified().ok().map(|time| time.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)),
                "is_dir": meta.is_dir(),
            }),
        ));
    }
    rows.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1)));
    let objects: Vec<serde_json::Value> = rows.into_iter().map(|(_, _, value)| value).collect();
    Ok(json!({ "objects": objects }))
}

pub async fn download(session: &mut SftpSession, path: &str) -> Result<Vec<u8>, String> {
    let mut file = session
        .open(path)
        .await
        .map_err(|error| format!("SFTP 打开文件失败: {error}"))?;
    let mut data = Vec::new();
    let mut buffer = [0u8; 32 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .await
            .map_err(|error| format!("SFTP 读取文件失败: {error}"))?;
        if read == 0 {
            break;
        }
        if data.len() + read > MAX_TRANSFER_BYTES {
            return Err("SFTP 文件超过 10 MiB 下载上限".to_string());
        }
        data.extend_from_slice(&buffer[..read]);
    }
    Ok(data)
}

pub async fn upload(session: &mut SftpSession, path: &str, data: Vec<u8>) -> Result<(), String> {
    if data.len() > MAX_TRANSFER_BYTES {
        return Err("文件超过 10 MiB 上限".to_string());
    }
    let mut file = session
        .open_with_flags(
            path,
            OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::TRUNCATE,
        )
        .await
        .map_err(|error| format!("SFTP 打开文件失败: {error}"))?;
    let written = async {
        file.write_all(&data).await?;
        file.flush().await
    }
    .await;
    written.map_err(|error| format!("SFTP 写入失败: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbench::ssh;
    use crate::workbench::ssh_stub::{self, SshStubOptions};

    async fn session() -> (russh_sftp::client::SftpSession, ssh_stub::SshStub) {
        let stub = ssh_stub::start(SshStubOptions::default()).await;
        let session = ssh::connect_sftp(
            "127.0.0.1",
            stub.port,
            "user",
            "pass",
            "",
            &ssh_stub::host_key_fingerprint(),
        )
        .await
        .unwrap();
        (session, stub)
    }

    #[tokio::test]
    async fn list_returns_directories_first_and_sorted_files() {
        let (mut session, _stub) = session().await;
        let value = list(&mut session, "").await.unwrap();
        let objects = value["objects"].as_array().unwrap();
        assert_eq!(objects[0]["name"], json!("sub"));
        assert_eq!(objects[0]["is_dir"], json!(true));
        assert_eq!(objects[1]["name"], json!("a.txt"));
        assert_eq!(objects[1]["size"], json!(5));
        assert_eq!(objects[1]["modified_at"], json!(1_700_000_000));
        assert_eq!(objects[1]["is_dir"], json!(false));

        let with_slash = list(&mut session, "/dir/").await.unwrap();
        assert_eq!(with_slash["objects"][1]["key"], json!("/dir/a.txt"));
        let no_slash = list(&mut session, "/dir").await.unwrap();
        assert_eq!(no_slash["objects"][1]["key"], json!("/dir/a.txt"));
    }

    #[tokio::test]
    async fn list_reports_directory_errors() {
        let (mut session, _stub) = session().await;
        assert!(list(&mut session, "/missing").await.is_err());
    }

    #[tokio::test]
    async fn download_reads_files_and_reports_errors() {
        let (mut session, stub) = session().await;
        assert_eq!(download(&mut session, "a.txt").await.unwrap(), b"hello");
        assert!(download(&mut session, "denied").await.is_err());
        assert!(download(&mut session, "readfail")
            .await
            .unwrap_err()
            .contains("读取文件失败"));

        stub.files
            .lock()
            .await
            .insert("big.bin".to_string(), vec![0u8; MAX_TRANSFER_BYTES + 1]);
        assert!(download(&mut session, "big.bin")
            .await
            .unwrap_err()
            .contains("上限"));
    }

    #[tokio::test]
    async fn upload_writes_files_and_enforces_the_size_limit() {
        let (mut session, stub) = session().await;
        upload(&mut session, "new.txt", b"data".to_vec())
            .await
            .unwrap();
        assert_eq!(
            stub.files.lock().await.get("new.txt").map(Vec::as_slice),
            Some(&b"data"[..])
        );
        upload(&mut session, "new.txt", b"data".to_vec())
            .await
            .unwrap();
        assert!(upload(&mut session, "denied", b"x".to_vec())
            .await
            .unwrap_err()
            .contains("打开文件失败"));
        let oversized = vec![0u8; MAX_TRANSFER_BYTES + 1];
        assert!(upload(&mut session, "big", oversized)
            .await
            .unwrap_err()
            .contains("上限"));
        assert!(upload(&mut session, "writefail", b"x".to_vec())
            .await
            .unwrap_err()
            .contains("写入失败"));
    }
}
