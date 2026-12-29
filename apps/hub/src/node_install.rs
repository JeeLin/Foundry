//! Serves the node installer and architecture-matched `fdnode` binaries from
//! the Hub so devices can join without building or fetching a GitHub Release.

use crate::api::AppError;
use axum::extract::{Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

const INSTALL_SCRIPT: &str = include_str!("../../../scripts/install.sh");
const INSTALL_PS1: &str = include_str!("../../../scripts/install.ps1");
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
fn default_node_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("nodes")))
        .unwrap_or(PathBuf::from("nodes"))
}

fn node_dir_from(configured: Option<&str>, fallback: PathBuf) -> PathBuf {
    match configured.map(str::trim) {
        Some(trimmed) if !trimmed.is_empty() => PathBuf::from(trimmed),
        _ => fallback,
    }
}

/// Runtime state for the public node-binary routes. Keeping the directory on
/// the router state means tests can point at a fixture directory without
/// mutating process-wide environment variables.
#[derive(Clone)]
pub struct NodeInstallState {
    dir: PathBuf,
}

impl NodeInstallState {
    pub fn from_env() -> Self {
        let configured = std::env::var("FDHUB_NODE_DIR").ok();
        Self {
            dir: node_dir_from(configured.as_deref(), default_node_dir()),
        }
    }

    #[cfg(test)]
    pub fn with_dir(dir: PathBuf) -> Self {
        Self { dir }
    }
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

fn node_binary_path(dir: &Path, platform: &str, arch: &str) -> Result<PathBuf, AppError> {
    Ok(dir.join(node_file_name(platform, arch)?))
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

async fn read_node_binary(
    state: &NodeInstallState,
    query: &NodeBinaryQuery,
) -> Result<Vec<u8>, AppError> {
    let (platform, arch) = requested_target(query);
    let path = node_binary_path(&state.dir, &platform, &arch)?;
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

pub async fn install_ps1() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        INSTALL_PS1,
    )
}

pub async fn node_binary(
    State(state): State<NodeInstallState>,
    Query(query): Query<NodeBinaryQuery>,
) -> Result<Response, AppError> {
    let bytes = read_node_binary(&state, &query).await?;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream")], bytes).into_response())
}

pub async fn node_binary_sha256(
    State(state): State<NodeInstallState>,
    Query(query): Query<NodeBinaryQuery>,
) -> Result<Response, AppError> {
    let bytes = read_node_binary(&state, &query).await?;
    Ok((
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        sha256_hex(&bytes),
    )
        .into_response())
}

/// Public routes serving the architecture-matched node binaries. Mounted by
/// `build_app` without the web login layer.
pub fn node_install_router(state: NodeInstallState) -> Router {
    Router::new()
        .route("/api/node-binary", get(node_binary))
        .route("/api/node-binary.sha256", get(node_binary_sha256))
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use axum::http::StatusCode;
    use tower::ServiceExt;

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
        let fallback = PathBuf::from("/fallback/nodes");
        assert_eq!(node_dir_from(None, fallback.clone()), fallback);
        assert_eq!(node_dir_from(Some("  "), fallback.clone()), fallback);
        let configured = PathBuf::from("/configured/nodes");
        assert_eq!(
            node_dir_from(Some(" /configured/nodes "), fallback),
            configured
        );
        assert_eq!(platform_from_os("macos"), "darwin");
        assert_eq!(platform_from_os("linux"), "linux");
        assert_eq!(arch_from_name("x86_64"), "amd64");
        assert_eq!(arch_from_name("aarch64"), "arm64");
        assert_eq!(arch_from_name("riscv64"), "riscv64");
        let dir = temp_node_dir("ok", b"binary-bytes");
        let state = NodeInstallState::with_dir(dir.clone());
        assert!(node_binary_path(&dir, host_platform(), host_arch()).is_ok());

        let script = install_script().await.into_response();
        assert_eq!(script.status(), StatusCode::OK);
        assert_eq!(
            script.headers().get(header::CONTENT_TYPE).unwrap(),
            "text/x-shellscript; charset=utf-8"
        );
        let body = to_bytes(script.into_body(), usize::MAX).await.unwrap();
        assert!(String::from_utf8_lossy(&body).contains("FDHUB_URL"));

        let ps1 = install_ps1().await.into_response();
        assert_eq!(ps1.status(), StatusCode::OK);
        assert_eq!(
            ps1.headers().get(header::CONTENT_TYPE).unwrap(),
            "text/plain; charset=utf-8"
        );
        let body = to_bytes(ps1.into_body(), usize::MAX).await.unwrap();
        let ps1_text = String::from_utf8_lossy(&body);
        assert!(ps1_text.contains("FDHUB_URL"));
        assert!(ps1_text.contains("Get-FileHash"));

        let binary = node_binary(
            State(state.clone()),
            Query(query(Some("linux"), Some("amd64"))),
        )
        .await
        .unwrap();
        assert_eq!(binary.status(), StatusCode::OK);
        let body = to_bytes(binary.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&body[..], b"binary-bytes");

        let windows = node_binary(
            State(state.clone()),
            Query(query(Some("windows"), Some("amd64"))),
        )
        .await
        .unwrap();
        assert_eq!(windows.status(), StatusCode::OK);

        let checksum = node_binary_sha256(
            State(state.clone()),
            Query(query(Some("linux"), Some("amd64"))),
        )
        .await
        .unwrap();
        let body = to_bytes(checksum.into_body(), usize::MAX).await.unwrap();
        assert_eq!(String::from_utf8_lossy(&body), sha256_hex(b"binary-bytes"));

        let expected_name = node_file_name(host_platform(), host_arch()).unwrap();
        let expected_ok = dir.join(expected_name).exists();
        let defaulted = node_binary(State(state.clone()), Query(query(None, None))).await;
        assert_eq!(defaulted.is_ok(), expected_ok);

        let missing = node_binary(
            State(state.clone()),
            Query(query(Some("linux"), Some("arm64"))),
        )
        .await
        .unwrap_err();
        assert!(missing.to_string().contains("node binary is not available"));

        let bad_platform = node_binary(
            State(state.clone()),
            Query(query(Some("plan9"), Some("amd64"))),
        )
        .await
        .unwrap_err();
        assert!(bad_platform
            .to_string()
            .contains("unsupported node platform"));

        let bad_arch = node_binary(
            State(state.clone()),
            Query(query(Some("linux"), Some("mips"))),
        )
        .await
        .unwrap_err();
        assert!(bad_arch
            .to_string()
            .contains("unsupported node architecture"));

        let router = node_install_router(state.clone());
        let response = router
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .uri("/api/node-binary?platform=linux&arch=amd64")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&body[..], b"binary-bytes");
        let checksum = router
            .oneshot(
                axum::http::Request::builder()
                    .uri("/api/node-binary.sha256?platform=linux&arch=amd64")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(checksum.status(), StatusCode::OK);
        let body = to_bytes(checksum.into_body(), usize::MAX).await.unwrap();
        assert_eq!(String::from_utf8_lossy(&body), sha256_hex(b"binary-bytes"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
