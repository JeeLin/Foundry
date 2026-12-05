//! Worker-side node update staging: download, SHA256 verification, state file.
//!
//! Data flow: the Hub sends `UpdateRequest { download_url, sha256, .. }` where
//! `download_url` is normally the root-relative `NODE_UPDATE_DOWNLOAD_PATH`
//! (`/api/node-binary`). `handle_inbound_command` passes the connected Hub base
//! URL (a `ws://`/`wss://` URL from the node config) alongside the request.
//! This module resolves a root-relative path against that base, normalising
//! `ws://` → `http://` and `wss://` → `https://`, then validates that the final
//! URL is an absolute `http://` or `https://` URL before any network access.
//! Absolute `http(s)://` URLs are accepted as-is; `file://`, `javascript:` and
//! other relative paths are rejected. The worker never executes the binary and
//! never exits the process: it stages a verified `<exe>.next.tmp` plus
//! `update-state.json`, and the supervisor (subtask 5) acts on
//! `NODE_UPDATE_EXIT_CODE`.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use protocol::{UpdatePhase, NODE_UPDATE_SHA256_FROM_HEADER};
use sha2::{Digest, Sha256};

use crate::NodeError;

/// Download timeout. A stuck Hub must not pin a worker forever.
pub const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);
/// Upper bound on a staged binary, preventing an unbounded download.
pub const MAX_UPDATE_BYTES: u64 = 256 * 1024 * 1024;

/// The single source of truth for the worker → supervisor handoff exit code.
pub fn update_exit_code() -> i32 {
    protocol::NODE_UPDATE_EXIT_CODE
}

/// Normalise the Hub's WebSocket base URL to the HTTP base used for downloads.
fn normalize_hub_base(hub_base: &str) -> Result<String, NodeError> {
    let base = hub_base.trim().trim_end_matches('/');
    if let Some(rest) = base.strip_prefix("ws://") {
        return Ok(format!("http://{rest}"));
    }
    if let Some(rest) = base.strip_prefix("wss://") {
        return Ok(format!("https://{rest}"));
    }
    if base.starts_with("http://") || base.starts_with("https://") {
        return Ok(base.to_owned());
    }
    Err(NodeError::Update(format!(
        "invalid Hub base URL for update download: {hub_base}"
    )))
}

/// Resolve the Hub-supplied download URL. Only absolute `http(s)://` URLs or
/// root-relative paths (resolved against the Hub base) are allowed.
fn resolve_download_url(download_url: &str, hub_base: &str) -> Result<String, NodeError> {
    let trimmed = download_url.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Ok(trimmed.to_owned());
    }
    if trimmed.starts_with('/') {
        let base = normalize_hub_base(hub_base)?;
        return Ok(format!("{base}{trimmed}"));
    }
    Err(NodeError::Update(format!(
        "unsafe update download URL: {trimmed}"
    )))
}

/// Map Rust's target triple vocabulary to the Hub's install-script vocabulary.
fn map_arch(arch: &str) -> String {
    match arch {
        "x86_64" => "amd64".to_owned(),
        "aarch64" => "arm64".to_owned(),
        other => other.to_owned(),
    }
}

fn map_os(os: &str) -> String {
    match os {
        "macos" => "darwin".to_owned(),
        other => other.to_owned(),
    }
}

fn platform_query() -> (String, String) {
    (
        map_os(std::env::consts::OS),
        map_arch(std::env::consts::ARCH),
    )
}

fn append_platform_query(url: &str, os: &str, arch: &str) -> String {
    let separator = if url.contains('?') { '&' } else { '?' };
    format!("{url}{separator}os={os}&arch={arch}")
}

fn ensure_size_limit(size: usize, limit: u64) -> Result<(), NodeError> {
    if size as u64 > limit {
        return Err(NodeError::Update(format!(
            "update binary exceeds {limit} bytes"
        )));
    }
    Ok(())
}

/// Build `<current_exe>.next.tmp` without string slicing of the path.
fn staged_path(current_exe: &Path) -> PathBuf {
    let mut name = current_exe.file_name().unwrap_or_default().to_os_string();
    name.push(".next.tmp");
    current_exe.with_file_name(name)
}

/// Best-effort cleanup of an unverified staged file. Failure to delete is not
/// swallowed silently: it is reported to the caller for observability while
/// the SHA256 mismatch remains the primary error.
fn remove_staged_file(path: &Path) {
    if let Err(error) = fs::remove_file(path) {
        eprintln!(
            "warning: cannot remove unverified update {}: {error}",
            path.display()
        );
    }
}

/// Download the binary and capture the `X-SHA256` response header (if any).
async fn fetch_update(url: &str) -> Result<(Vec<u8>, Option<String>), NodeError> {
    let response = reqwest::get(url)
        .await
        .map_err(|error| NodeError::Update(format!("update download failed: {error}")))?
        .error_for_status()
        .map_err(|error| NodeError::Update(format!("update download status failed: {error}")))?;
    let header_sha = response
        .headers()
        .get(NODE_UPDATE_SHA256_FROM_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.trim().to_owned());
    let body = response
        .bytes()
        .await
        .map_err(|error| NodeError::Update(format!("update download body failed: {error}")))?;
    ensure_size_limit(body.len(), MAX_UPDATE_BYTES)?;
    Ok((body.to_vec(), header_sha))
}

/// Stage a verified update: download, check SHA256, write the state file.
/// Returns `Ok(())` on a fully staged update; process exit is the supervisor's
/// responsibility and is intentionally not performed here.
pub async fn run_worker_update(
    version: &str,
    download_url: &str,
    sha256: &str,
    current_exe: &Path,
    hub_base: &str,
) -> Result<(), NodeError> {
    let url = resolve_download_url(download_url, hub_base)?;
    let (os, arch) = platform_query();
    let url = append_platform_query(&url, &os, &arch);
    let tmp_path = staged_path(current_exe);

    let (body, header_sha) = tokio::time::timeout(DOWNLOAD_TIMEOUT, fetch_update(&url))
        .await
        .map_err(|_| NodeError::Update("update download timed out".to_owned()))??;

    fs::write(&tmp_path, &body)
        .map_err(|error| NodeError::Update(format!("cannot stage update binary: {error}")))?;

    let digest = hex::encode(Sha256::digest(&body));
    let expected_sha = if sha256
        .trim()
        .eq_ignore_ascii_case(NODE_UPDATE_SHA256_FROM_HEADER)
    {
        header_sha.ok_or_else(|| {
            NodeError::Update("update response missing x-sha256 header".to_owned())
        })?
    } else {
        sha256.trim().to_lowercase()
    };

    if !expected_sha.eq_ignore_ascii_case(&digest) {
        // Cleanup is best-effort: the mismatch is the actionable error. The
        // staged file is untrusted and must never reach the supervisor.
        remove_staged_file(&tmp_path);
        return Err(NodeError::Update(format!(
            "update sha256 mismatch: expected {expected_sha}, got {digest}"
        )));
    }

    let state = protocol::UpdateStateFile {
        phase: UpdatePhase::Requested,
        target_version: version.to_owned(),
        old_version: env!("CARGO_PKG_VERSION").to_owned(),
        staged_path: tmp_path.to_string_lossy().into_owned(),
        rollback_path: String::new(),
        sha256: digest,
        attempt: 0,
    };
    let state_dir = current_exe.parent().unwrap_or_else(|| Path::new("."));
    let state_path = state_dir.join("update-state.json");
    let state_json = serde_json::to_string_pretty(&state)
        .map_err(|error| NodeError::Update(format!("cannot encode update state: {error}")))?;
    fs::write(&state_path, state_json)
        .map_err(|error| NodeError::Update(format!("cannot write update state: {error}")))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::UpdateStateFile;
    use std::net::SocketAddr;
    use std::sync::atomic::{AtomicU64, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::task::JoinHandle;

    static NEXT_PORT: AtomicU64 = AtomicU64::new(0);

    struct TestExe {
        dir: PathBuf,
        exe: PathBuf,
    }

    impl TestExe {
        fn new(name: &str) -> Self {
            let seq = NEXT_PORT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("fdnode-update-{name}-{seq}"));
            fs::create_dir_all(&dir).expect("create update test dir");
            let exe = dir.join("fdnode");
            fs::write(&exe, b"fake fdnode").expect("create fake executable");
            Self { dir, exe }
        }

        fn state_path(&self) -> PathBuf {
            self.dir.join("update-state.json")
        }

        fn staged_path(&self) -> PathBuf {
            self.dir.join("fdnode.next.tmp")
        }
    }

    impl Drop for TestExe {
        fn drop(&mut self) {
            let _ignored = fs::remove_dir_all(&self.dir);
        }
    }

    /// Minimal HTTP/1.1 responder: one request, one response, then close.
    async fn spawn_responder(
        body: Vec<u8>,
        sha_header: Option<String>,
        status_line: &'static str,
    ) -> (String, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind fake hub listener");
        let addr: SocketAddr = listener.local_addr().expect("fake hub address");
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept update request");
            let mut request = vec![0u8; 4096];
            let mut used = 0usize;
            while !request[..used]
                .windows(4)
                .any(|window| window == b"\r\n\r\n")
            {
                let read = socket
                    .read(&mut request[used..])
                    .await
                    .expect("read update request");
                assert!(read > 0, "update request must not end before headers");
                used += read;
            }
            let mut response = format!(
                "{status_line}\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            if let Some(sha) = sha_header.as_deref() {
                response.push_str(&format!("X-SHA256: {sha}\r\n"));
            }
            response.push_str("\r\n");
            socket
                .write_all(response.as_bytes())
                .await
                .expect("write response headers");
            socket.write_all(&body).await.expect("write response body");
            socket.flush().await.expect("flush response");
        });
        (format!("http://{addr}"), handle)
    }

    fn state_from(path: &Path) -> UpdateStateFile {
        let text = fs::read_to_string(path).expect("read update state file");
        serde_json::from_str(&text).expect("parse update state file")
    }

    #[test]
    fn update_exit_code_is_protocol_constant() {
        assert_eq!(update_exit_code(), 99);
        assert_eq!(update_exit_code(), protocol::NODE_UPDATE_EXIT_CODE);
    }

    #[test]
    fn normalize_hub_base_accepts_ws_wss_http_and_https() {
        assert_eq!(
            normalize_hub_base("ws://127.0.0.1:8080/").expect("ws base"),
            "http://127.0.0.1:8080"
        );
        assert_eq!(
            normalize_hub_base("wss://hub.example/").expect("wss base"),
            "https://hub.example"
        );
        assert_eq!(
            normalize_hub_base("http://127.0.0.1:8080").expect("http base"),
            "http://127.0.0.1:8080"
        );
        assert_eq!(
            normalize_hub_base("https://hub.example/").expect("https base"),
            "https://hub.example"
        );
        let error = normalize_hub_base("ftp://hub.example").expect_err("bad base");
        assert!(error.to_string().contains("invalid Hub base URL"));
    }

    #[test]
    fn resolve_download_url_only_allows_http_family_urls() {
        let hub = "ws://127.0.0.1:8080";
        assert_eq!(
            resolve_download_url("https://example.test/fdnode", hub).expect("https"),
            "https://example.test/fdnode"
        );
        assert_eq!(
            resolve_download_url("http://example.test/fdnode", hub).expect("http"),
            "http://example.test/fdnode"
        );
        assert_eq!(
            resolve_download_url("/api/node-binary", hub).expect("root relative"),
            "http://127.0.0.1:8080/api/node-binary"
        );
        for bad in ["file:///etc/passwd", "javascript:alert(1)", "bin/fdnode"] {
            let error = resolve_download_url(bad, hub).expect_err("unsafe URL");
            assert!(error.to_string().contains("unsafe update download URL"));
        }
    }

    #[test]
    fn platform_query_maps_target_vocabulary() {
        assert_eq!(map_arch("x86_64"), "amd64");
        assert_eq!(map_arch("aarch64"), "arm64");
        assert_eq!(map_arch("riscv64"), "riscv64");
        assert_eq!(map_os("macos"), "darwin");
        assert_eq!(map_os("linux"), "linux");
        let (os, arch) = platform_query();
        assert_eq!(os, map_os(std::env::consts::OS));
        assert_eq!(arch, map_arch(std::env::consts::ARCH));
    }

    #[test]
    fn append_platform_query_handles_existing_query() {
        assert_eq!(
            append_platform_query("http://h/bin", "linux", "amd64"),
            "http://h/bin?os=linux&arch=amd64"
        );
        assert_eq!(
            append_platform_query("http://h/bin?token=1", "darwin", "arm64"),
            "http://h/bin?token=1&os=darwin&arch=arm64"
        );
    }

    #[test]
    fn ensure_size_limit_rejects_oversized_binary() {
        ensure_size_limit(10, 10).expect("at limit");
        let error = ensure_size_limit(11, 10).expect_err("over limit");
        assert!(error.to_string().contains("exceeds 10 bytes"));
    }

    #[test]
    fn remove_staged_file_reports_failure_without_panicking() {
        let exe = TestExe::new("cleanup");
        // A directory cannot be removed by fs::remove_file; the helper must
        // report the failure on stderr and keep running.
        remove_staged_file(&exe.dir);
        assert!(exe.dir.exists());
    }

    #[test]
    fn staged_path_appends_suffix_to_executable_name() {
        let exe = TestExe::new("path");
        assert_eq!(staged_path(&exe.exe), exe.staged_path());
        assert_eq!(
            staged_path(&exe.exe).file_name().expect("tmp name"),
            "fdnode.next.tmp"
        );
    }

    #[tokio::test]
    async fn download_rejects_unsafe_scheme_without_network() {
        let exe = TestExe::new("scheme");
        let error = run_worker_update(
            "0.9.0",
            "file:///etc/passwd",
            "x-sha256",
            &exe.exe,
            "ws://127.0.0.1:1",
        )
        .await
        .expect_err("file scheme rejected");
        assert!(error.to_string().contains("unsafe update download URL"));
        assert!(!exe.staged_path().exists());
        assert!(!exe.state_path().exists());
    }

    #[tokio::test]
    async fn download_rejects_javascript_scheme_without_network() {
        let exe = TestExe::new("javascript");
        let error = run_worker_update(
            "0.9.0",
            "javascript:alert(1)",
            "x-sha256",
            &exe.exe,
            "ws://127.0.0.1:1",
        )
        .await
        .expect_err("javascript scheme rejected");
        assert!(error.to_string().contains("unsafe update download URL"));
    }

    #[tokio::test]
    async fn download_rejects_relative_path_without_hub_base() {
        let exe = TestExe::new("relative");
        let error = run_worker_update(
            "0.9.0",
            "bin/fdnode",
            "x-sha256",
            &exe.exe,
            "ws://127.0.0.1:1",
        )
        .await
        .expect_err("relative path rejected");
        assert!(error.to_string().contains("unsafe update download URL"));
    }

    #[tokio::test]
    async fn successful_header_verification_writes_full_state_file() {
        let exe = TestExe::new("ok");
        let body = b"verified-fdnode-binary".to_vec();
        let digest = hex::encode(Sha256::digest(&body));
        let (base, server) =
            spawn_responder(body.clone(), Some(digest.clone()), "HTTP/1.1 200 OK").await;
        run_worker_update("0.9.0", "/api/node-binary", "x-sha256", &exe.exe, &base)
            .await
            .expect("verified update staged");
        server.await.expect("responder finished");

        assert_eq!(fs::read(exe.staged_path()).expect("staged binary"), body);
        let state = state_from(&exe.state_path());
        assert_eq!(state.phase, UpdatePhase::Requested);
        assert_eq!(state.target_version, "0.9.0");
        assert_eq!(state.old_version, env!("CARGO_PKG_VERSION"));
        assert_eq!(state.staged_path, exe.staged_path().to_string_lossy());
        assert!(state.staged_path.contains(".next.tmp"));
        assert_eq!(state.sha256, digest);
        assert_eq!(state.sha256.len(), 64);
        assert!(state.sha256.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(state.attempt, 0);
        assert_eq!(state.rollback_path, "");
    }

    #[tokio::test]
    async fn explicit_pinned_digest_is_used_instead_of_header() {
        let exe = TestExe::new("pinned");
        let body = b"pinned-fdnode-binary".to_vec();
        let digest = hex::encode(Sha256::digest(&body));
        let (base, server) =
            spawn_responder(body.clone(), Some("deadbeef".to_owned()), "HTTP/1.1 200 OK").await;
        run_worker_update(
            "0.9.1",
            &format!("{base}/api/node-binary"),
            &digest.to_uppercase(),
            &exe.exe,
            "ws://127.0.0.1:1",
        )
        .await
        .expect("pinned digest accepted");
        server.await.expect("responder finished");
        let state = state_from(&exe.state_path());
        assert_eq!(state.sha256, digest);
        assert_eq!(state.target_version, "0.9.1");
    }

    #[tokio::test]
    async fn sha256_mismatch_removes_tmp_and_writes_no_state() {
        let exe = TestExe::new("mismatch");
        let body = b"untrusted-fdnode-binary".to_vec();
        let (base, server) = spawn_responder(
            body,
            Some("00000000000000000000000000000000".to_owned()),
            "HTTP/1.1 200 OK",
        )
        .await;
        let error = run_worker_update("0.9.0", "/api/node-binary", "x-sha256", &exe.exe, &base)
            .await
            .expect_err("mismatched digest rejected");
        server.await.expect("responder finished");
        assert!(error.to_string().contains("sha256 mismatch"));
        assert!(!exe.staged_path().exists());
        assert!(!exe.state_path().exists());
    }

    #[tokio::test]
    async fn missing_sha256_header_is_reported() {
        let exe = TestExe::new("no-header");
        let body = b"headerless-fdnode-binary".to_vec();
        let (base, server) = spawn_responder(body, None, "HTTP/1.1 200 OK").await;
        let error = run_worker_update("0.9.0", "/api/node-binary", "X-SHA256", &exe.exe, &base)
            .await
            .expect_err("missing header rejected");
        server.await.expect("responder finished");
        assert!(error.to_string().contains("missing x-sha256 header"));
        assert!(!exe.state_path().exists());
    }

    #[tokio::test]
    async fn non_success_status_is_reported() {
        let exe = TestExe::new("status");
        let (base, server) =
            spawn_responder(b"not found".to_vec(), None, "HTTP/1.1 404 Not Found").await;
        let error = run_worker_update("0.9.0", "/api/node-binary", "x-sha256", &exe.exe, &base)
            .await
            .expect_err("non-200 status rejected");
        server.await.expect("responder finished");
        assert!(error.to_string().contains("update download status failed"));
    }

    #[tokio::test]
    async fn transport_failure_is_reported() {
        let exe = TestExe::new("transport");
        // Port 1 is reserved and has no listener; the request fails immediately.
        let error = run_worker_update(
            "0.9.0",
            "http://127.0.0.1:1/api/node-binary",
            "x-sha256",
            &exe.exe,
            "ws://127.0.0.1:1",
        )
        .await
        .expect_err("connection refused");
        assert!(error.to_string().contains("update download failed"));
    }
}
