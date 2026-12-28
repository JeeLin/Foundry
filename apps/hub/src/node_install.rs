//! Serves the node installer and architecture-matched `fdnode` binaries from
//! the Hub so devices can join without building or fetching a GitHub Release.

use crate::api::AppError;
use axum::extract::Query;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::PathBuf;

const INSTALL_SCRIPT: &str = include_str!("../../../scripts/install.sh");
const PLATFORMS: &[&str] = &["linux", "darwin", "windows"];
const ARCHES: &[&str] = &["amd64", "arm64"];

fn platform_from_os(os: &str) -> &str {
    if os == "macos" {
        "darwin"
    } else {
        os
    }
}

fn arch_from_name(arch: &str) -> &str {
    match arch {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    }
}

fn host_platform() -> &'static str {
    platform_from_os(std::env::consts::OS)
}

fn host_arch() -> &'static str {
    arch_from_name(std::env::consts::ARCH)
}

/// Directory holding one `fdnode-<platform>-<arch>[.exe]` per supported target.
/// The Docker image copies it to `/app/nodes`; local builds can override the
/// location with `FDHUB_NODE_DIR`.
pub fn node_dir() -> PathBuf {
    if let Ok(value) = std::env::var("FDHUB_NODE_DIR") {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("nodes")))
        .unwrap_or(PathBuf::from("nodes"))
}

fn node_file_name(platform: &str, arch: &str) -> Result<String, AppError> {
    if !PLATFORMS.contains(&platform) {
        return Err(AppError::InvalidRequest(format!(
            "unsupported node platform: {platform}"
        )));
    }
    if !ARCHES.contains(&arch) {
        return Err(AppError::InvalidRequest(format!(
            "unsupported node architecture: {arch}"
        )));
    }
    let suffix = if platform == "windows" { ".exe" } else { "" };
    Ok(format!("fdnode-{platform}-{arch}{suffix}"))
}

fn node_binary_path(platform: &str, arch: &str) -> Result<PathBuf, AppError> {
    Ok(node_dir().join(node_file_name(platform, arch)?))
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[derive(Deserialize)]
pub struct NodeBinaryQuery {
    pub platform: Option<String>,
    pub arch: Option<String>,
}

fn requested_target(query: &NodeBinaryQuery) -> (String, String) {
    let platform = match query.platform.as_deref() {
        Some(value) => value.to_string(),
        None => host_platform().to_string(),
    };
    let arch = match query.arch.as_deref() {
        Some(value) => value.to_string(),
        None => host_arch().to_string(),
    };
    (platform, arch)
}

async fn read_node_binary(query: &NodeBinaryQuery) -> Result<Vec<u8>, AppError> {
    let (platform, arch) = requested_target(query);
    let path = node_binary_path(&platform, &arch)?;
    tokio::fs::read(&path).await.map_err(|error| {
        AppError::InvalidRequest(format!(
            "node binary is not available at {}: {error}",
            path.display()
        ))
    })
}

pub async fn install_script() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/x-shellscript; charset=utf-8")],
        INSTALL_SCRIPT,
    )
}

pub async fn node_binary(Query(query): Query<NodeBinaryQuery>) -> Result<Response, AppError> {
    let bytes = read_node_binary(&query).await?;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream")], bytes).into_response())
}

pub async fn node_binary_sha256(
    Query(query): Query<NodeBinaryQuery>,
) -> Result<Response, AppError> {
    let bytes = read_node_binary(&query).await?;
    Ok((
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        sha256_hex(&bytes),
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use axum::http::StatusCode;

    fn temp_node_dir(name: &str, body: &[u8]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "foundry-node-install-{}-{name}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("fdnode-linux-amd64"), body).unwrap();
        std::fs::write(dir.join("fdnode-windows-amd64.exe"), body).unwrap();
        dir
    }

    fn query(platform: Option<&str>, arch: Option<&str>) -> NodeBinaryQuery {
        NodeBinaryQuery {
            platform: platform.map(str::to_string),
            arch: arch.map(str::to_string),
        }
    }

    #[tokio::test]
    async fn serves_install_script_and_architecture_matched_binaries() {
        std::env::remove_var("FDHUB_NODE_DIR");
        assert!(node_dir().ends_with("nodes"));
        assert_eq!(platform_from_os("macos"), "darwin");
        assert_eq!(platform_from_os("linux"), "linux");
        assert_eq!(arch_from_name("x86_64"), "amd64");
        assert_eq!(arch_from_name("aarch64"), "arm64");
        assert_eq!(arch_from_name("riscv64"), "riscv64");
        assert!(node_binary_path(host_platform(), host_arch()).is_ok());
        std::env::set_var("FDHUB_NODE_DIR", "  ");
        assert!(node_dir().ends_with("nodes"));

        let dir = temp_node_dir("ok", b"binary-bytes");
        std::env::set_var("FDHUB_NODE_DIR", &dir);
        assert_eq!(node_dir(), dir);

        let script = install_script().await.into_response();
        assert_eq!(script.status(), StatusCode::OK);
        assert_eq!(
            script.headers().get(header::CONTENT_TYPE).unwrap(),
            "text/x-shellscript; charset=utf-8"
        );
        let body = to_bytes(script.into_body(), usize::MAX).await.unwrap();
        assert!(String::from_utf8_lossy(&body).contains("FDHUB_URL"));

        let binary = node_binary(Query(query(Some("linux"), Some("amd64"))))
            .await
            .unwrap();
        assert_eq!(binary.status(), StatusCode::OK);
        let body = to_bytes(binary.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&body[..], b"binary-bytes");

        let windows = node_binary(Query(query(Some("windows"), Some("amd64"))))
            .await
            .unwrap();
        assert_eq!(windows.status(), StatusCode::OK);

        let checksum = node_binary_sha256(Query(query(Some("linux"), Some("amd64"))))
            .await
            .unwrap();
        let body = to_bytes(checksum.into_body(), usize::MAX).await.unwrap();
        assert_eq!(String::from_utf8_lossy(&body), sha256_hex(b"binary-bytes"));

        let expected_name = node_file_name(host_platform(), host_arch()).unwrap();
        let expected_ok = dir.join(expected_name).exists();
        let defaulted = node_binary(Query(query(None, None))).await;
        assert_eq!(defaulted.is_ok(), expected_ok);

        let missing = node_binary(Query(query(Some("linux"), Some("arm64"))))
            .await
            .unwrap_err();
        assert!(missing.to_string().contains("node binary is not available"));

        let bad_platform = node_binary(Query(query(Some("plan9"), Some("amd64"))))
            .await
            .unwrap_err();
        assert!(bad_platform
            .to_string()
            .contains("unsupported node platform"));

        let bad_arch = node_binary(Query(query(Some("linux"), Some("mips"))))
            .await
            .unwrap_err();
        assert!(bad_arch
            .to_string()
            .contains("unsupported node architecture"));

        std::env::remove_var("FDHUB_NODE_DIR");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
