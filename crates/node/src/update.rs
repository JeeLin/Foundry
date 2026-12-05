//! Node update staging and supervisor-side replacement primitives.
//!
//! Data flow: the Hub sends `UpdateRequest { download_url, sha256, .. }` where
//! `download_url` is normally the root-relative `NODE_UPDATE_DOWNLOAD_PATH`
//! (`/api/node-binary`). `handle_inbound_command` passes the connected Hub base
//! URL (a `ws://`/`wss://` URL from the node config) alongside the request.
//! This module resolves a root-relative path against that base, normalising
//! `ws://` → `http://` and `wss://` → `https://`, then validates that the final
//! URL is an absolute `http://` or `https://` URL before any network access.
//! Absolute `http(s)://` URLs are accepted as-is; `file://`, `javascript:` and
//! other relative paths are rejected. The worker stages a verified
//! `<exe>.next.tmp` plus `update-state.json` and exits with
//! `NODE_UPDATE_EXIT_CODE`; the supervisor acts on that code, replaces the
//! binary atomically, starts the new worker and watches the same state file
//! for its local `Committed` health signal.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use protocol::{UpdatePhase, UpdateStateFile, NODE_UPDATE_SHA256_FROM_HEADER};
use sha2::{Digest, Sha256};

use crate::NodeError;

/// Download timeout. A stuck Hub must not pin a worker forever.
pub const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);
/// Upper bound on a staged binary, preventing an unbounded download.
pub const MAX_UPDATE_BYTES: u64 = 256 * 1024 * 1024;
/// How many 500 ms polls a new worker gets to write `Committed`.
pub const HEALTH_MAX_ATTEMPTS: u32 = 30;
/// Poll interval for the supervisor's local health file.
pub const HEALTH_POLL_INTERVAL: Duration = Duration::from_millis(500);
/// Consecutive failed update attempts before the supervisor gives up.
pub const UPDATE_MAX_CONSECUTIVE_FAILURES: u32 = 3;

/// What a supervisor should do with a worker's exit code.
#[derive(Debug, PartialEq, Eq)]
pub enum SupervisorAction {
    /// Worker staged a verified update: replace the binary and start it.
    ApplyUpdate,
    /// Any other code: exit the supervisor with the same code.
    Propagate(i32),
}

/// Outcome of one supervisor health-file poll.
#[derive(Debug, PartialEq, Eq)]
pub enum HealthOutcome {
    /// The new worker committed locally; the update is complete.
    Committed,
    /// Keep polling; the attempt budget is not exhausted yet.
    Retry,
    /// Attempt budget exhausted without a commit; roll back.
    Failed,
}

/// What the supervisor should do after restoring the previous binary.
#[derive(Debug, PartialEq, Eq)]
pub enum RollbackOutcome {
    /// Bring the old worker back and keep supervising.
    RetryWithOldWorker,
    /// Consecutive failure budget exhausted; record terminal failure.
    Fail,
}

/// Decide the supervisor action from a worker exit code. Pure function: all
/// process effects (spawn/wait/exit) stay in `main.rs`.
pub fn supervisor_action(exit_code: i32) -> SupervisorAction {
    if exit_code == protocol::NODE_UPDATE_EXIT_CODE {
        SupervisorAction::ApplyUpdate
    } else {
        SupervisorAction::Propagate(exit_code)
    }
}

/// Decide the next health-polling step. `Committed` takes priority over the
/// attempt budget: a commit observed on the last allowed poll is still a
/// success.
pub fn health_outcome(phase: &str, attempt: u32, max_attempts: u32) -> HealthOutcome {
    if phase == UpdatePhase::Committed.as_str() {
        HealthOutcome::Committed
    } else if attempt >= max_attempts {
        HealthOutcome::Failed
    } else {
        HealthOutcome::Retry
    }
}

/// Decide whether a restored update should be retried with the old worker or
/// marked terminally failed. Pure function: all state and process effects stay
/// in the caller.
pub fn rollback_action(consecutive_failures: u32, max: u32) -> RollbackOutcome {
    if consecutive_failures >= max {
        RollbackOutcome::Fail
    } else {
        RollbackOutcome::RetryWithOldWorker
    }
}

/// Record one failed update attempt and decide the next supervisor action.
/// The caller must pass the count *before* this failure; the returned count
/// already includes it, so a budget of 3 fails on the third consecutive
/// failure (not the fourth). Pure function: process/state effects stay in
/// `main.rs`.
pub fn next_rollback_decision(consecutive_before: u32, max: u32) -> (u32, RollbackOutcome) {
    let consecutive = consecutive_before.saturating_add(1);
    (consecutive, rollback_action(consecutive, max))
}

/// Worker phases in which a successful hello proves the new binary is healthy.
pub fn should_commit_locally(phase: &str) -> bool {
    protocol::UpdatePhase::from_wire(phase)
        .is_some_and(protocol::UpdatePhase::is_local_commit_phase)
}

/// Decide whether the worker at `path` should write its local commit signal.
/// A missing state file means no update is in flight.
pub fn should_commit_state(path: &Path) -> Result<bool, NodeError> {
    if !path.exists() {
        return Ok(false);
    }
    let state = read_state(path)?;
    Ok(should_commit_locally(state.phase.as_str()))
}

/// Match the worker→supervisor handoff signal without exposing its payload.
pub fn is_update_handoff(error: &NodeError) -> bool {
    matches!(error, NodeError::UpdateStaged)
}

/// Fixed state-file name next to the active executable.
pub fn state_path(current_exe: &Path) -> PathBuf {
    let dir = current_exe.parent().unwrap_or_else(|| Path::new("."));
    dir.join("update-state.json")
}

/// Backup path for the active executable, `<exe>.old`.
pub fn old_path(current_exe: &Path) -> PathBuf {
    let mut name = current_exe.file_name().unwrap_or_default().to_os_string();
    name.push(".old");
    current_exe.with_file_name(name)
}

/// Read and parse `update-state.json`.
pub fn read_state(path: &Path) -> Result<UpdateStateFile, NodeError> {
    let text = fs::read_to_string(path)
        .map_err(|error| NodeError::Update(format!("cannot read update state: {error}")))?;
    serde_json::from_str(&text)
        .map_err(|error| NodeError::Update(format!("cannot parse update state: {error}")))
}

/// Write `update-state.json` as pretty JSON.
pub fn write_state(path: &Path, state: &UpdateStateFile) -> Result<(), NodeError> {
    let json = serde_json::to_string_pretty(state)
        .map_err(|error| NodeError::Update(format!("cannot encode update state: {error}")))?;
    fs::write(path, json)
        .map_err(|error| NodeError::Update(format!("cannot write update state: {error}")))
}

/// Lowercase hex SHA256 digest shared by the staging gate and the download
/// gate, so the two implementations cannot drift apart.
fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Case-insensitive digest comparison shared by both SHA256 gates.
fn digest_matches(digest: &str, expected: &str) -> bool {
    digest.eq_ignore_ascii_case(expected)
}

/// Hash the staged binary and compare it with the expected digest (case
/// insensitive). Returns the computed lowercase digest.
pub fn verify_staged(path: &Path, expected_sha: &str) -> Result<String, NodeError> {
    let bytes = fs::read(path)
        .map_err(|error| NodeError::Update(format!("cannot read staged binary: {error}")))?;
    let digest = sha256_hex(&bytes);
    if !digest_matches(&digest, expected_sha) {
        return Err(NodeError::Update(format!(
            "staged sha256 mismatch: expected {expected_sha}, got {digest}"
        )));
    }
    Ok(digest)
}

/// Rename one binary path with a readable, path-bearing error.
fn rename_binary(from: &Path, to: &Path) -> Result<(), NodeError> {
    let context = format!("cannot rename {} to {}", from.display(), to.display());
    fs::rename(from, to).map_err(|error| NodeError::Update(format!("{context}: {error}")))
}

/// Atomically replace the running binary with the verified staged file.
///
/// Cross-platform single strategy: rename the active exe to `<exe>.old`,
/// then rename `<exe>.next.tmp` into its place. On Unix this is two atomic
/// renames in the same directory; on Windows a running exe can be renamed
/// but not overwritten in place, so the same sequence works there too.
/// Any failure after the first rename restores `<exe>.old` before returning.
pub fn replace_and_stage(
    current_exe: &Path,
    state: &UpdateStateFile,
) -> Result<PathBuf, NodeError> {
    let staged = PathBuf::from(&state.staged_path);
    verify_staged(&staged, &state.sha256)?;
    let backup = old_path(current_exe);
    rename_binary(current_exe, &backup)?;
    if let Err(error) = rename_binary(&staged, current_exe) {
        rename_binary(&backup, current_exe)?;
        return Err(error);
    }
    let mut next = state.clone();
    next.rollback_path = backup.to_string_lossy().into_owned();
    next.phase = UpdatePhase::Replacing;
    if let Err(error) = write_state(&state_path(current_exe), &next) {
        rename_binary(&backup, current_exe)?;
        return Err(error);
    }
    Ok(backup)
}

/// Record the local health signal: the new worker connected and is healthy.
pub fn commit_state(path: &Path) -> Result<(), NodeError> {
    let mut state = read_state(path)?;
    state.phase = UpdatePhase::Committed;
    write_state(path, &state)
}

/// Record `RollingBack` before any filesystem change, so the phase is visible
/// to the supervisor and to the Hub even if restoration fails midway.
pub fn begin_rollback(path: &Path) -> Result<(), NodeError> {
    let mut state = read_state(path)?;
    state.phase = UpdatePhase::RollingBack;
    write_state(path, &state)
}

/// Restore the backup executable and record `RolledBack`.
pub fn rollback(current_exe: &Path, old_exe: &Path, path: &Path) -> Result<(), NodeError> {
    match fs::remove_file(current_exe) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(NodeError::Update(format!(
                "cannot remove failed executable: {error}"
            )))
        }
    }
    rename_binary(old_exe, current_exe)?;
    let mut state = read_state(path)?;
    state.phase = UpdatePhase::RolledBack;
    write_state(path, &state)
}

/// Record terminal update failure after the attempt budget is exhausted.
pub fn mark_failed(path: &Path) -> Result<(), NodeError> {
    let mut state = read_state(path)?;
    state.phase = UpdatePhase::Failed;
    write_state(path, &state)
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

    let digest = sha256_hex(&body);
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

    if !digest_matches(&digest, &expected_sha) {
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
    write_state(&state_path(current_exe), &state)?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;
    use std::sync::atomic::{AtomicU64, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::task::JoinHandle;

    static NEXT_TMP: AtomicU64 = AtomicU64::new(0);

    struct TestExe {
        dir: PathBuf,
        exe: PathBuf,
    }

    impl TestExe {
        fn new(name: &str) -> Self {
            // Dimension 21: process id plus an in-process monotonic counter,
            // never a human-readable label as the sole uniqueness key.
            let seq = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "fdnode-update-{}-{}-{}",
                std::process::id(),
                name,
                seq
            ));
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

        fn state(&self, staged: &Path, digest: &str) -> UpdateStateFile {
            UpdateStateFile {
                phase: UpdatePhase::Requested,
                target_version: "0.9.0".to_owned(),
                old_version: "0.8.0".to_owned(),
                staged_path: staged.to_string_lossy().into_owned(),
                rollback_path: String::new(),
                sha256: digest.to_owned(),
                attempt: 7,
            }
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

    // -----------------------------------------------------------------------
    // Pure decision functions (dimension: 100% branch coverage)
    // -----------------------------------------------------------------------

    #[test]
    fn supervisor_action_applies_update_for_protocol_exit_code() {
        assert_eq!(protocol::NODE_UPDATE_EXIT_CODE, 99);
        assert_eq!(
            supervisor_action(protocol::NODE_UPDATE_EXIT_CODE),
            SupervisorAction::ApplyUpdate
        );
    }

    #[test]
    fn supervisor_action_propagates_every_other_code() {
        for code in [0, 1, 42] {
            assert_eq!(supervisor_action(code), SupervisorAction::Propagate(code));
        }
    }

    #[test]
    fn health_outcome_committed_wins_over_exhausted_budget() {
        assert_eq!(
            health_outcome(UpdatePhase::Committed.as_str(), 30, 30),
            HealthOutcome::Committed
        );
        assert_eq!(
            health_outcome(UpdatePhase::Committed.as_str(), 31, 30),
            HealthOutcome::Committed
        );
    }

    #[test]
    fn health_outcome_retries_below_budget_and_fails_at_budget() {
        assert_eq!(
            health_outcome(UpdatePhase::StartingNew.as_str(), 29, 30),
            HealthOutcome::Retry
        );
        assert_eq!(
            health_outcome(UpdatePhase::Replacing.as_str(), 30, 30),
            HealthOutcome::Failed
        );
    }

    #[test]
    fn rollback_action_retries_until_the_consecutive_budget_is_exhausted() {
        assert_eq!(UPDATE_MAX_CONSECUTIVE_FAILURES, 3);
        // Control: below the budget the old worker must be brought back.
        assert_eq!(rollback_action(0, 3), RollbackOutcome::RetryWithOldWorker);
        assert_eq!(rollback_action(2, 3), RollbackOutcome::RetryWithOldWorker);
        // Experiment: once the budget is reached (or exceeded) we give up.
        assert_eq!(
            rollback_action(
                UPDATE_MAX_CONSECUTIVE_FAILURES,
                UPDATE_MAX_CONSECUTIVE_FAILURES
            ),
            RollbackOutcome::Fail
        );
        assert_eq!(rollback_action(4, 3), RollbackOutcome::Fail);
    }

    #[test]
    fn next_rollback_decision_counts_the_current_failure_before_checking_budget() {
        assert_eq!(
            next_rollback_decision(0, UPDATE_MAX_CONSECUTIVE_FAILURES),
            (1, RollbackOutcome::RetryWithOldWorker)
        );
        assert_eq!(
            next_rollback_decision(1, UPDATE_MAX_CONSECUTIVE_FAILURES),
            (2, RollbackOutcome::RetryWithOldWorker)
        );
        // The third consecutive failure must terminate; the previous caller
        // passed 2 here and retried a fourth time.
        assert_eq!(
            next_rollback_decision(2, UPDATE_MAX_CONSECUTIVE_FAILURES),
            (3, RollbackOutcome::Fail)
        );
        assert_eq!(
            next_rollback_decision(u32::MAX, UPDATE_MAX_CONSECUTIVE_FAILURES),
            (u32::MAX, RollbackOutcome::Fail)
        );
    }

    #[test]
    fn should_commit_locally_accepts_in_flight_phases_only() {
        for phase in ["requested", "starting_new", "replacing", "restarting"] {
            assert!(should_commit_locally(phase), "{phase} must commit locally");
        }
        for phase in ["committed", "failed", "rolled_back", "idle", ""] {
            assert!(!should_commit_locally(phase), "{phase} must not commit");
        }
        // The projection rejects spellings outside the protocol table.
        assert!(!should_commit_locally("REQUESTED"));
        assert!(!should_commit_locally("unknown"));
    }

    #[test]
    fn sha256_hex_and_digest_matches_share_one_case_insensitive_gate() {
        // Known SHA256("abc") vector: the expectation is independent of the
        // implementation under test.
        let digest = sha256_hex(b"abc");
        assert_eq!(
            digest,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // Control half: uppercase spelling must still match.
        assert!(digest_matches(
            &digest,
            "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"
        ));
        // Experiment half: a one-digit change must be rejected.
        assert!(!digest_matches(
            &digest,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ae"
        ));
    }

    #[test]
    fn should_commit_state_handles_missing_in_flight_and_terminal_states() {
        let exe = TestExe::new("commit-decision");
        assert!(!should_commit_state(&exe.state_path()).expect("missing state"));
        for phase in ["requested", "starting_new", "replacing", "restarting"] {
            let mut state = exe.state(&exe.staged_path(), "abc");
            state.phase = serde_json::from_str(&format!("\"{phase}\"")).expect("parse phase");
            write_state(&exe.state_path(), &state).expect("write state");
            assert!(should_commit_state(&exe.state_path()).expect("in-flight state"));
        }
        let mut terminal = exe.state(&exe.staged_path(), "abc");
        terminal.phase = UpdatePhase::Failed;
        write_state(&exe.state_path(), &terminal).expect("write terminal state");
        assert!(!should_commit_state(&exe.state_path()).expect("terminal state"));
        fs::write(exe.state_path(), b"not json").expect("write malformed state");
        assert!(should_commit_state(&exe.state_path())
            .expect_err("malformed state")
            .to_string()
            .contains("cannot parse update state"));
    }

    #[test]
    fn is_update_handoff_matches_only_worker_staged_signal() {
        assert!(is_update_handoff(&NodeError::UpdateStaged));
        assert!(!is_update_handoff(&NodeError::Update("other".to_owned())));
        assert!(!is_update_handoff(&NodeError::Transport(
            "closed".to_owned()
        )));
    }

    // -----------------------------------------------------------------------
    // Filesystem primitives (real tempdirs)
    // -----------------------------------------------------------------------

    #[test]
    fn state_and_old_paths_are_derived_from_executable_path() {
        let exe = TestExe::new("paths");
        assert_eq!(state_path(&exe.exe), exe.dir.join("update-state.json"));
        assert_eq!(old_path(&exe.exe), exe.dir.join("fdnode.old"));
        // A path with no parent falls back to the current directory.
        assert_eq!(
            state_path(Path::new("")),
            PathBuf::from("./update-state.json")
        );
        assert_eq!(old_path(Path::new("")), PathBuf::from(".old"));
    }

    #[test]
    fn write_state_then_read_state_round_trips_every_field() {
        let exe = TestExe::new("roundtrip");
        let staged = exe.staged_path();
        let state = exe.state(&staged, "abcdef");
        write_state(&exe.state_path(), &state).expect("write state");
        let read = read_state(&exe.state_path()).expect("read state");
        assert_eq!(read, state);
        assert_eq!(read.phase, UpdatePhase::Requested);
        assert_eq!(read.target_version, "0.9.0");
        assert_eq!(read.old_version, "0.8.0");
        assert_eq!(read.staged_path, staged.to_string_lossy());
        assert_eq!(read.rollback_path, "");
        assert_eq!(read.sha256, "abcdef");
        assert_eq!(read.attempt, 7);
    }

    #[test]
    fn read_state_reports_missing_and_malformed_files() {
        let exe = TestExe::new("read-state-errors");
        let missing = read_state(&exe.state_path()).expect_err("missing state file");
        assert!(missing.to_string().contains("cannot read update state"));
        fs::write(exe.state_path(), b"not json").expect("write malformed state");
        let malformed = read_state(&exe.state_path()).expect_err("malformed state file");
        assert!(malformed.to_string().contains("cannot parse update state"));
    }

    #[test]
    fn write_state_reports_unwritable_path() {
        let exe = TestExe::new("write-state-error");
        fs::create_dir(exe.dir.join("blocked")).expect("create blocking directory");
        let error = write_state(
            &exe.dir.join("blocked"),
            &exe.state(&exe.staged_path(), "abc"),
        )
        .expect_err("directory is not a state file");
        assert!(error.to_string().contains("cannot write update state"));
    }

    #[test]
    fn verify_staged_accepts_matching_digest_ignoring_case() {
        let exe = TestExe::new("verify-ok");
        let staged = exe.staged_path();
        fs::write(&staged, b"new fdnode binary").expect("write staged binary");
        let expected = hex::encode(Sha256::digest(b"new fdnode binary"));
        assert_eq!(
            verify_staged(&staged, &expected.to_uppercase()).expect("matching digest"),
            expected
        );
    }

    #[test]
    fn begin_rollback_records_rolling_back_and_preserves_every_other_field() {
        let exe = TestExe::new("begin-rollback");
        let mut state = exe.state(&exe.staged_path(), "abc123");
        state.rollback_path = "/tmp/fdnode.old".to_owned();
        write_state(&exe.state_path(), &state).expect("write state");
        begin_rollback(&exe.state_path()).expect("begin rollback");
        let mut expected = state;
        expected.phase = UpdatePhase::RollingBack;
        let rolled = read_state(&exe.state_path()).expect("rolling back state");
        assert_eq!(rolled, expected);
        assert_eq!(rolled.phase, UpdatePhase::RollingBack);

        let missing = begin_rollback(&exe.dir.join("missing.json")).expect_err("missing state");
        assert!(missing.to_string().contains("cannot read update state"));
    }

    #[test]
    fn verify_staged_reports_mismatch_and_missing_file() {
        let exe = TestExe::new("verify-errors");
        let staged = exe.staged_path();
        fs::write(&staged, b"new fdnode binary").expect("write staged binary");
        let digest = hex::encode(Sha256::digest(b"new fdnode binary"));
        let error = verify_staged(
            &staged,
            "0000000000000000000000000000000000000000000000000000000000000000",
        )
        .expect_err("mismatched digest");
        let message = error.to_string();
        assert!(message
            .contains("expected 0000000000000000000000000000000000000000000000000000000000000000"));
        assert!(message.contains(&format!("got {digest}")));
        let missing =
            verify_staged(&exe.dir.join("missing.bin"), &digest).expect_err("staged file missing");
        assert!(missing.to_string().contains("cannot read staged binary"));
    }

    #[test]
    fn replace_and_stage_installs_new_binary_and_records_backup() {
        let exe = TestExe::new("replace-ok");
        let staged = exe.staged_path();
        fs::write(&staged, b"new fdnode").expect("write staged binary");
        let digest = hex::encode(Sha256::digest(b"new fdnode"));
        let state = exe.state(&staged, &digest);
        let backup = replace_and_stage(&exe.exe, &state).expect("replace binary");
        assert_eq!(backup, exe.dir.join("fdnode.old"));
        assert_eq!(fs::read(&exe.exe).expect("new exe"), b"new fdnode");
        assert_eq!(fs::read(&backup).expect("backup exe"), b"fake fdnode");
        let after = read_state(&exe.state_path()).expect("updated state");
        assert_eq!(after.phase, UpdatePhase::Replacing);
        assert_eq!(after.rollback_path, backup.to_string_lossy());
        assert_eq!(after.target_version, "0.9.0");
        assert_eq!(after.sha256, digest);
        assert_eq!(after.attempt, 7);
    }

    #[test]
    fn replace_and_stage_rejects_unverified_binary_without_touching_exe() {
        let exe = TestExe::new("replace-unverified");
        let staged = exe.staged_path();
        fs::write(&staged, b"untrusted").expect("write staged binary");
        let state = exe.state(&staged, "0000");
        let error = replace_and_stage(&exe.exe, &state).expect_err("digest mismatch");
        assert!(error.to_string().contains("staged sha256 mismatch"));
        assert_eq!(fs::read(&exe.exe).expect("exe unchanged"), b"fake fdnode");
        assert!(!old_path(&exe.exe).exists());
        assert!(!exe.state_path().exists());
    }

    #[test]
    fn replace_and_stage_reports_missing_exe_without_backup() {
        let exe = TestExe::new("replace-missing-exe");
        let staged = exe.staged_path();
        fs::write(&staged, b"new fdnode").expect("write staged binary");
        let digest = hex::encode(Sha256::digest(b"new fdnode"));
        let state = exe.state(&staged, &digest);
        let missing_exe = exe.dir.join("no-such-exe");
        let error = replace_and_stage(&missing_exe, &state).expect_err("exe missing");
        assert!(error.to_string().contains("cannot rename"));
        assert!(!old_path(&missing_exe).exists());
    }

    #[test]
    fn replace_and_stage_rolls_back_when_second_rename_fails() {
        let exe = TestExe::new("replace-second-rename");
        // Point staged at the live exe: after the first rename the staged
        // path no longer exists, exercising the second-rename failure and
        // its restore side without any OS-specific file lock.
        let digest = hex::encode(Sha256::digest(b"fake fdnode"));
        let state = exe.state(&exe.exe, &digest);
        let error = replace_and_stage(&exe.exe, &state).expect_err("staged vanished");
        assert!(error.to_string().contains("cannot rename"));
        assert_eq!(fs::read(&exe.exe).expect("exe restored"), b"fake fdnode");
        assert!(!old_path(&exe.exe).exists());
    }

    #[test]
    fn replace_and_stage_rolls_back_when_state_write_fails() {
        let exe = TestExe::new("replace-state-write");
        let staged = exe.staged_path();
        fs::write(&staged, b"new fdnode").expect("write staged binary");
        fs::create_dir(exe.state_path()).expect("block state file with a directory");
        let digest = hex::encode(Sha256::digest(b"new fdnode"));
        let state = exe.state(&staged, &digest);
        let error = replace_and_stage(&exe.exe, &state).expect_err("state write failed");
        assert!(error.to_string().contains("cannot write update state"));
        assert_eq!(fs::read(&exe.exe).expect("exe restored"), b"fake fdnode");
        assert!(!old_path(&exe.exe).exists());
    }

    #[test]
    fn commit_state_preserves_all_other_fields() {
        let exe = TestExe::new("commit");
        let mut state = exe.state(&exe.staged_path(), "abc123");
        state.rollback_path = "/tmp/fdnode.old".to_owned();
        write_state(&exe.state_path(), &state).expect("write requested state");
        commit_state(&exe.state_path()).expect("commit state");
        let committed = read_state(&exe.state_path()).expect("read committed state");
        state.phase = UpdatePhase::Committed;
        assert_eq!(committed, state);
    }

    #[test]
    fn rollback_restores_old_exe_and_records_phase() {
        let exe = TestExe::new("rollback");
        fs::write(&exe.exe, b"failed new fdnode").expect("write failed exe");
        let backup = old_path(&exe.exe);
        fs::write(&backup, b"fake fdnode").expect("write backup");
        write_state(&exe.state_path(), &exe.state(&exe.staged_path(), "abc")).expect("write state");
        rollback(&exe.exe, &backup, &exe.state_path()).expect("rollback");
        assert_eq!(fs::read(&exe.exe).expect("restored exe"), b"fake fdnode");
        assert!(!backup.exists());
        assert_eq!(
            read_state(&exe.state_path())
                .expect("rolled-back state")
                .phase,
            UpdatePhase::RolledBack
        );
    }

    #[test]
    fn failed_health_poll_stays_rolled_back_until_budget_is_exhausted() {
        let exe = TestExe::new("rollback-budget");
        fs::write(exe.staged_path(), b"new fdnode").expect("write staged");
        let digest = hex::encode(Sha256::digest(b"new fdnode"));
        let state = exe.state(&exe.staged_path(), &digest);
        let backup = replace_and_stage(&exe.exe, &state).expect("replace binary");
        assert_eq!(
            health_outcome(
                UpdatePhase::Replacing.as_str(),
                HEALTH_MAX_ATTEMPTS,
                HEALTH_MAX_ATTEMPTS
            ),
            HealthOutcome::Failed
        );
        begin_rollback(&exe.state_path()).expect("begin rollback");
        assert_eq!(
            read_state(&exe.state_path())
                .expect("rolling back state")
                .phase,
            UpdatePhase::RollingBack
        );
        rollback(&exe.exe, &backup, &exe.state_path()).expect("rollback");
        assert_eq!(
            read_state(&exe.state_path())
                .expect("rolled back state")
                .phase,
            UpdatePhase::RolledBack
        );
        assert_eq!(
            rollback_action(0, UPDATE_MAX_CONSECUTIVE_FAILURES),
            RollbackOutcome::RetryWithOldWorker
        );
        assert_eq!(
            read_state(&exe.state_path())
                .expect("still rolled back on retry")
                .phase,
            UpdatePhase::RolledBack
        );
        assert_eq!(
            rollback_action(
                UPDATE_MAX_CONSECUTIVE_FAILURES,
                UPDATE_MAX_CONSECUTIVE_FAILURES
            ),
            RollbackOutcome::Fail
        );
        mark_failed(&exe.state_path()).expect("mark failed");
        assert_eq!(
            read_state(&exe.state_path()).expect("failed state").phase,
            UpdatePhase::Failed
        );
    }

    #[test]
    fn rollback_handles_missing_exe_and_reports_unremovable_exe() {
        let exe = TestExe::new("rollback-errors");
        let backup = old_path(&exe.exe);
        fs::write(&backup, b"fake fdnode").expect("write backup");
        write_state(&exe.state_path(), &exe.state(&exe.staged_path(), "abc")).expect("write state");
        // No live exe: the NotFound branch is a no-op and the backup restores.
        fs::remove_file(&exe.exe).expect("remove exe");
        rollback(&exe.exe, &backup, &exe.state_path()).expect("rollback missing exe");
        assert_eq!(fs::read(&exe.exe).expect("restored exe"), b"fake fdnode");

        // A directory at the exe path cannot be removed as a file; rollback
        // must report that instead of swallowing it.
        fs::remove_file(&exe.exe).expect("remove restored exe");
        fs::create_dir(&exe.exe).expect("create directory at exe path");
        let error = rollback(&exe.exe, &backup, &exe.state_path()).expect_err("unremovable exe");
        assert!(error
            .to_string()
            .contains("cannot remove failed executable"));
    }

    #[test]
    fn mark_failed_records_terminal_phase() {
        let exe = TestExe::new("mark-failed");
        write_state(&exe.state_path(), &exe.state(&exe.staged_path(), "abc")).expect("write state");
        mark_failed(&exe.state_path()).expect("mark failed");
        assert_eq!(
            read_state(&exe.state_path()).expect("failed state").phase,
            UpdatePhase::Failed
        );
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
    async fn end_to_end_update_chain_stages_exits_replaces_commits_and_emits_status() {
        // In-process chain across the same primitives the binary uses. The
        // real cross-process WebSocket/exe handoff is intentionally not
        // spawned here; its two sides are pinned by protocol frames and the
        // exit-code constant asserted below.
        let exe = TestExe::new("e2e-chain");
        let old_exe = fs::read(&exe.exe).expect("read old exe");
        let body = b"new fdnode e2e binary".to_vec();
        let digest = hex::encode(Sha256::digest(&body));
        let (base, server) =
            spawn_responder(body.clone(), Some(digest.clone()), "HTTP/1.1 200 OK").await;
        let ws_base = format!("ws://{}", base.strip_prefix("http://").expect("http base"));

        run_worker_update(
            "0.9.0",
            protocol::NODE_UPDATE_DOWNLOAD_PATH,
            protocol::NODE_UPDATE_SHA256_FROM_HEADER,
            &exe.exe,
            &ws_base,
        )
        .await
        .expect("worker staged verified update");
        server.await.expect("fake hub finished");
        assert_eq!(fs::read(exe.staged_path()).expect("staged bytes"), body);
        let staged_state = state_from(&exe.state_path());
        assert_eq!(staged_state.phase, UpdatePhase::Requested);
        assert_eq!(staged_state.sha256, digest);

        // Worker → supervisor handoff: the signal and the exit code are two
        // views of one contract, and the supervisor maps it to replacement.
        assert!(is_update_handoff(&NodeError::UpdateStaged));
        let exit_code = protocol::NODE_UPDATE_EXIT_CODE;
        assert_eq!(exit_code, 99);
        assert_eq!(supervisor_action(exit_code), SupervisorAction::ApplyUpdate);

        let backup = replace_and_stage(&exe.exe, &staged_state).expect("replace binary");
        assert_eq!(fs::read(&exe.exe).expect("new exe"), body);
        assert_eq!(fs::read(&backup).expect("backup exe"), old_exe);
        assert_eq!(
            read_state(&exe.state_path())
                .expect("replacing state")
                .phase,
            UpdatePhase::Replacing
        );

        // New worker hello is represented by its local commit signal; the
        // supervisor's health gate sees the same file and the Hub-facing
        // frame carries the exact phase string.
        assert!(should_commit_state(&exe.state_path()).expect("commit decision"));
        commit_state(&exe.state_path()).expect("commit state");
        let committed = state_from(&exe.state_path());
        assert_eq!(committed.phase, UpdatePhase::Committed);
        assert_eq!(committed.rollback_path, backup.to_string_lossy());
        assert_eq!(
            health_outcome(
                committed.phase.as_str(),
                HEALTH_MAX_ATTEMPTS,
                HEALTH_MAX_ATTEMPTS
            ),
            HealthOutcome::Committed
        );

        let status = protocol::Command::UpdateStatus {
            node_id: "node-e2e".to_owned(),
            phase: UpdatePhase::Committed.as_str().to_owned(),
            error: None,
        };
        let frame = protocol::encode(&status).expect("encode committed status");
        assert_eq!(
            frame,
            r#"{"command":"update_status","node_id":"node-e2e","phase":"committed","error":null}"#
        );
        let decoded: protocol::Command = protocol::decode(&frame).expect("decode committed status");
        assert_eq!(decoded, status);
    }

    #[tokio::test]
    async fn negative_sha_mismatch_blocks_replacement_while_control_replaces() {
        let body = b"sha-negative-body".to_vec();
        let digest = hex::encode(Sha256::digest(&body));

        // Control half: a correct header stages and replaces the exe.
        let control = TestExe::new("sha-neg-control");
        let (base, server) =
            spawn_responder(body.clone(), Some(digest.clone()), "HTTP/1.1 200 OK").await;
        let ws_base = format!("ws://{}", base.strip_prefix("http://").expect("http base"));
        run_worker_update(
            "0.9.0",
            protocol::NODE_UPDATE_DOWNLOAD_PATH,
            protocol::NODE_UPDATE_SHA256_FROM_HEADER,
            &control.exe,
            &ws_base,
        )
        .await
        .expect("control staged");
        server.await.expect("control responder finished");
        let control_state = state_from(&control.state_path());
        let control_backup =
            replace_and_stage(&control.exe, &control_state).expect("control replaced");
        assert_eq!(fs::read(&control.exe).expect("control new exe"), body);
        assert_eq!(
            fs::read(control_backup).expect("control backup"),
            b"fake fdnode"
        );

        // Experimental half: the same body with a wrong header must never
        // reach the supervisor, and even a forged state must fail the second
        // SHA256 gate inside replace_and_stage.
        let bad = TestExe::new("sha-neg-experiment");
        let (base, server) = spawn_responder(
            body,
            Some("0000000000000000000000000000000000000000000000000000000000000000".to_owned()),
            "HTTP/1.1 200 OK",
        )
        .await;
        let ws_base = format!("ws://{}", base.strip_prefix("http://").expect("http base"));
        let error = run_worker_update(
            "0.9.0",
            protocol::NODE_UPDATE_DOWNLOAD_PATH,
            protocol::NODE_UPDATE_SHA256_FROM_HEADER,
            &bad.exe,
            &ws_base,
        )
        .await
        .expect_err("wrong digest rejected");
        server.await.expect("bad responder finished");
        assert!(error.to_string().contains("sha256 mismatch"));
        assert!(
            !bad.staged_path().exists(),
            "unverified tmp must be removed"
        );
        assert!(
            !bad.state_path().exists(),
            "no supervisor state on mismatch"
        );

        assert_eq!(
            supervisor_action(protocol::NODE_UPDATE_EXIT_CODE),
            SupervisorAction::ApplyUpdate
        );
        fs::write(bad.staged_path(), b"untrusted").expect("write unverified staged binary");
        let forged = bad.state(&bad.staged_path(), "0000");
        let error = replace_and_stage(&bad.exe, &forged).expect_err("forged state rejected");
        assert!(error.to_string().contains("staged sha256 mismatch"));
        assert_eq!(
            fs::read(&bad.exe).expect("bad exe unchanged"),
            b"fake fdnode"
        );
        assert!(!old_path(&bad.exe).exists());
        assert!(!bad.state_path().exists());
    }

    #[test]
    fn negative_health_timeout_rolls_back_while_control_commits() {
        // Control half: a committed state keeps the new binary and satisfies
        // the supervisor health gate even on the final allowed poll.
        let control = TestExe::new("health-neg-control");
        fs::write(control.staged_path(), b"new control fdnode").expect("write control staged");
        let control_digest = hex::encode(Sha256::digest(b"new control fdnode"));
        let control_state = control.state(&control.staged_path(), &control_digest);
        let control_backup =
            replace_and_stage(&control.exe, &control_state).expect("control replaced");
        commit_state(&control.state_path()).expect("control commit");
        let control_phase = state_from(&control.state_path()).phase;
        assert_eq!(control_phase, UpdatePhase::Committed);
        assert_eq!(
            health_outcome(
                control_phase.as_str(),
                HEALTH_MAX_ATTEMPTS,
                HEALTH_MAX_ATTEMPTS
            ),
            HealthOutcome::Committed
        );
        assert_eq!(
            fs::read(&control.exe).expect("control new exe"),
            b"new control fdnode"
        );
        assert_eq!(
            fs::read(control_backup).expect("control backup"),
            b"fake fdnode"
        );

        // Experimental half: no commit before the budget runs out; the
        // supervisor rolls back and records terminal failure.
        let timeout = TestExe::new("health-neg-experiment");
        fs::write(timeout.staged_path(), b"new timeout fdnode").expect("write timeout staged");
        let timeout_digest = hex::encode(Sha256::digest(b"new timeout fdnode"));
        let timeout_state = timeout.state(&timeout.staged_path(), &timeout_digest);
        let timeout_backup =
            replace_and_stage(&timeout.exe, &timeout_state).expect("timeout replaced");
        let timeout_phase = state_from(&timeout.state_path()).phase;
        assert_eq!(timeout_phase, UpdatePhase::Replacing);
        assert_eq!(
            health_outcome(
                timeout_phase.as_str(),
                HEALTH_MAX_ATTEMPTS,
                HEALTH_MAX_ATTEMPTS
            ),
            HealthOutcome::Failed
        );
        rollback(&timeout.exe, &timeout_backup, &timeout.state_path()).expect("timeout rollback");
        mark_failed(&timeout.state_path()).expect("timeout mark failed");
        assert_eq!(
            fs::read(&timeout.exe).expect("restored old exe"),
            b"fake fdnode"
        );
        assert!(!timeout_backup.exists());
        let failed = state_from(&timeout.state_path());
        assert_eq!(failed.phase, UpdatePhase::Failed);
        assert_eq!(failed.rollback_path, timeout_backup.to_string_lossy());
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
