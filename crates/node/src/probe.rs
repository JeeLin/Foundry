//! Node agent probing: compiled-in support list, PATH scan and the
//! `initialize` handshake that classifies each agent candidate.
//!
//! Extracted from `lib.rs` (v0.11.1 internal decoupling); behavior is
//! unchanged. The wire (hello/join/heartbeat/dispatch) lives in
//! `crate::wire`.

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::sync::OnceLock;
use std::time::Duration;

#[cfg(unix)]
use identity::KeyPair;
use protocol::{AgentScanReportPacket, AgentState, ScanAgentsRequest};

use crate::materialize;
use crate::NodeError;

/// Per-agent workspace configuration declaration compiled into the binary.
///
/// The declaration tells the node which directories and files to place in the
/// session worktree, how to point the agent at them, and which environment
/// variables need node-side injection. No value here is fetched from the
/// network and no agent-specific branch exists in the materializer.
///
/// `launch_args` lives on the same entry so launch arguments and the
/// workspace declaration can never drift apart.
pub struct AgentSupport {
    pub bin: &'static str,
    pub launch_args: &'static [&'static str],
    pub workspace_config: Option<materialize::WorkspaceConfig>,
}

/// The compiled-in agent manifest. This is the single source of truth for
/// the supported bins, their launch arguments and their workspace
/// configurations; [`agent_support_manifest`] builds it once into a static
/// table, so lookups never rebuild the heap-owned declarations.
///
/// Keeping the declaration here (rather than in the materializer) preserves
/// the "compiled-in support list" rule.
pub(crate) fn build_agent_support_manifest() -> Vec<AgentSupport> {
    vec![
        AgentSupport {
            bin: "dsh",
            launch_args: &["--profile", "acp"],
            workspace_config: Some(materialize::WorkspaceConfig {
                dirs: vec![".dsh".to_owned()],
                files: Vec::new(),
                entry: materialize::WorkspaceEntry::Auto,
                env: Vec::new(),
            }),
        },
        AgentSupport {
            bin: "opencode",
            launch_args: &["acp"],
            workspace_config: Some(materialize::WorkspaceConfig {
                dirs: vec![".opencode".to_owned()],
                files: Vec::new(),
                entry: materialize::WorkspaceEntry::Auto,
                env: Vec::new(),
            }),
        },
        AgentSupport {
            bin: "claude-agent-acp",
            launch_args: &[],
            workspace_config: Some(materialize::WorkspaceConfig {
                dirs: vec![".claude".to_owned()],
                files: Vec::new(),
                entry: materialize::WorkspaceEntry::Auto,
                env: Vec::new(),
            }),
        },
    ]
}

static AGENT_SUPPORT_MANIFEST: OnceLock<Vec<AgentSupport>> = OnceLock::new();

/// The compiled-in agent manifest, constructed exactly once on first use.
pub fn agent_support_manifest() -> &'static [AgentSupport] {
    AGENT_SUPPORT_MANIFEST
        .get_or_init(build_agent_support_manifest)
        .as_slice()
}

static ACP_SUPPORT_LIST_DERIVED: OnceLock<Vec<&'static str>> = OnceLock::new();

/// ACP-capable binaries compiled into the binary, derived from
/// [`agent_support_manifest`] so the scanned bins can never drift from the
/// launch arguments and workspace declarations. This list ships with a
/// release; scanning never fetches it from the network and never updates it.
///
/// `claude` is intentionally absent: the Claude Code CLI has no native ACP
/// mode (verified with `claude --help`). Its ACP adapter binary
/// `claude-agent-acp` is listed instead; users install it themselves — the
/// node never downloads or installs anything (stage-0 decision 4).
pub fn acp_support_list() -> &'static [&'static str] {
    ACP_SUPPORT_LIST_DERIVED
        .get_or_init(|| {
            agent_support_manifest()
                .iter()
                .map(|support| support.bin)
                .collect()
        })
        .as_slice()
}

/// Look up the declared workspace configuration for a compiled-in agent.
/// Only the matching entry is cloned; the manifest itself is never rebuilt.
pub fn workspace_config_for_bin(bin: &str) -> Option<materialize::WorkspaceConfig> {
    agent_support_manifest()
        .iter()
        .find(|support| support.bin == bin)
        .and_then(|support| support.workspace_config.clone())
}

/// Arguments required to launch a known agent directly in ACP mode.
///
/// ACP-capable CLIs disagree on how to enter ACP mode: dsh needs a profile,
/// opencode needs a subcommand. The values come from the same static
/// manifest table as the workspace configurations, so the supported bins,
/// launch arguments and workspace declarations cannot drift apart. A
/// *custom* bin is assumed to already speak ACP when launched with no
/// arguments. Deriving from the resolved file stem (not the raw user
/// string) keeps manual absolute paths working on both POSIX and Windows
/// (`dsh.cmd` → `dsh`).
pub fn launch_args_for_bin(bin: &std::path::Path) -> &'static [&'static str] {
    let stem = bin.file_stem().and_then(|name| name.to_str());
    agent_support_manifest()
        .iter()
        .find(|support| Some(support.bin) == stem)
        .map(|support| support.launch_args)
        .unwrap_or(&[])
}

/// Timeout applied to every ACP initialize handshake.
pub const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(2);

/// Current Unix time in milliseconds, with a readable error on clock failure.
pub(crate) fn now_millis() -> Result<i64, NodeError> {
    protocol::now_millis().map_err(|error| NodeError::Transport(error.to_string()))
}

/// Full outcome of one initialize probe, including the fields needed for the
/// signed report.
#[derive(Debug)]
pub struct ProbeResult {
    pub state: AgentState,
    pub capabilities: Vec<String>,
    pub note: Option<String>,
}

/// Candidate file names for a bare `bin` during PATH resolution, in priority order.
///
/// On Windows a script is written with an extension (`dsh.cmd`) while users type
/// `dsh`, so PATH lookup must probe PATHEXT just like `cmd.exe` does. Without it
/// `find_bin("dsh", path)` never finds `dsh.cmd` — the regression that failed
/// `test-desktop` on `windows-latest`. The variable may be unset in minimal CI
/// images, so fall back to the four core extensions.
#[cfg(windows)]
fn bin_candidates(bin: &str) -> Vec<String> {
    let mut names = vec![bin.to_owned()];
    let raw = std::env::var("PATHEXT").unwrap_or_default();
    let exts: Vec<&str> = raw
        .split(';')
        .map(str::trim)
        .filter(|ext| !ext.is_empty())
        .collect();
    let exts = if exts.is_empty() {
        vec![".COM", ".EXE", ".BAT", ".CMD"]
    } else {
        exts
    };
    for ext in exts {
        names.push(format!("{bin}{ext}"));
    }
    names
}

/// POSIX PATH lookup: a bare name is a literal filename, no extension probing.
#[cfg(not(windows))]
fn bin_candidates(bin: &str) -> Vec<String> {
    vec![bin.to_owned()]
}

/// Resolve `bin` against a `PATH` value. A bin containing a path separator is
/// treated as an explicit path; otherwise the first executable match wins.
pub fn find_bin(bin: &str, path: &str) -> Option<std::path::PathBuf> {
    if bin.contains(std::path::MAIN_SEPARATOR) {
        let candidate = std::path::PathBuf::from(bin);
        return is_executable(&candidate).then_some(candidate);
    }
    let candidates = bin_candidates(bin);
    for dir in std::env::split_paths(path) {
        for name in &candidates {
            let candidate = dir.join(name);
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

/// Whether `path` is an executable regular file.
fn is_executable(path: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        match std::fs::metadata(path) {
            Ok(meta) => meta.is_file() && meta.permissions().mode() & 0o111 != 0,
            Err(_) => false,
        }
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// Resolve then probe a binary; kept separate so tests can inject a PATH.
fn probe_by_path(bin: &str, path: &str, timeout: Duration) -> ProbeResult {
    if bin == "claude" {
        return ProbeResult {
            state: AgentState::Missing,
            capabilities: Vec::new(),
            note: Some(
                "native claude CLI is not an ACP server; install claude-agent-acp instead. See https://github.com/agentclientprotocol/claude-agent-acp"
                    .to_owned(),
            ),
        };
    }
    match find_bin(bin, path) {
        Some(candidate) => probe_path_initialize(&candidate, timeout),
        None => ProbeResult {
            state: AgentState::Missing,
            capabilities: Vec::new(),
            note: Some(if bin == "claude-agent-acp" {
                "claude-agent-acp not found; Claude Code needs the ACP adapter installed. See https://github.com/agentclientprotocol/claude-agent-acp".to_owned()
            } else {
                format!("{bin} not found on PATH")
            }),
        },
    }
}

/// Probe one resolved executable with the ACP initialize JSON-RPC request.
fn probe_path_initialize(path: &std::path::Path, timeout: Duration) -> ProbeResult {
    match probe_path_result(path, timeout) {
        Ok(result) => result,
        Err(error) => unavailable(error),
    }
}

/// Fallible body of [`probe_path_initialize`]. Every error is a readable
/// string; the public probe maps it to `Unavailable`.
fn probe_path_result(path: &std::path::Path, timeout: Duration) -> Result<ProbeResult, String> {
    probe_path_result_with_write(path, timeout, write_initialize_request)
}

fn probe_path_result_with_write(
    path: &std::path::Path,
    timeout: Duration,
    write_request: fn(&mut std::process::Child) -> Result<(), String>,
) -> Result<ProbeResult, String> {
    let mut child = spawn_probe(path)?;
    let started = std::time::Instant::now();
    if let Err(error) = write_request(&mut child) {
        terminate(&mut child);
        return Err(error);
    }
    let line = match read_one_line_with_timeout(&mut child, timeout)? {
        Some(line) => line,
        None => {
            terminate(&mut child);
            return Err("agent closed stdout without an initialize result".to_owned());
        }
    };
    // Close the child's stdin now (drop = EOF) so agents that exit on EOF
    // can finish before `wait_with_timeout` reaps them below. No explicit
    // flush: `ChildStdin` writes straight to the pipe, so `write_all` in
    // `write_initialize_request` already put every byte on the wire.
    drop(child.stdin.take());
    let result = match acp::decode_initialize_result(line.trim()) {
        Ok(result) => result,
        Err(error) => {
            terminate(&mut child);
            return Err(error.to_string());
        }
    };
    // The response reader owns the child's stdout pipe until its thread ends.
    // Reap only after that pipe is closed so the thread cannot race `wait`.
    wait_with_timeout(&mut child, timeout.saturating_sub(started.elapsed()))
        .map(|status| ready_or_unavailable(&result, status))
}

/// Spawn an agent with a sanitized environment: only explicitly allowlisted
/// benign variables are passed to a scanned binary.
fn spawn_probe(path: &std::path::Path) -> Result<std::process::Child, String> {
    std::process::Command::new(path)
        .args(launch_args_for_bin(path))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .env_clear()
        .env("PATH", path_env())
        .envs(sanitized_environment(std::env::vars()))
        .spawn()
        .map_err(|error| format!("cannot start {}: {error}", path.display()))
}

/// Write one newline-terminated ACP initialize request to the child's stdin.
///
/// The stdin handle is deliberately *kept open* on the child: it is closed
/// (dropped) only after the initialize response line has been read, in
/// [`probe_path_result_with_write`]. `take()`-ing it here and letting the
/// temporary handle drop at the end of this function closed the pipe before
/// agents that wait for EOF before answering (`opencode acp` probes as
/// "closed stdout without an initialize result") could respond.
fn write_initialize_request(child: &mut std::process::Child) -> Result<(), String> {
    let request = format!(
        "{}\n",
        acp::initialize_request_line().map_err(|error| error.to_string())?
    );
    let mut stdin = child.stdin.as_mut().ok_or("stdin unavailable".to_owned())?;
    std::io::Write::write_all(&mut stdin, request.as_bytes())
        .map_err(|error| format!("initialize write failed: {error}"))
}

/// Wait for a child to exit within `timeout`, terminating and reaping it on
/// expiry. The caller must have already closed every child pipe it owns.
fn wait_with_timeout(
    child: &mut std::process::Child,
    timeout: Duration,
) -> Result<std::process::ExitStatus, String> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|error| format!("wait for agent failed: {error}"))?
        {
            return Ok(status);
        }
        if std::time::Instant::now() >= deadline {
            terminate(child);
            return Err("agent did not exit before initialize deadline".to_owned());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Map a child exit status to the ready/unavailable probe states.
fn ready_or_unavailable(
    result: &acp::InitializeResult,
    status: std::process::ExitStatus,
) -> ProbeResult {
    if status.success() {
        ready(result)
    } else {
        unavailable("agent did not exit successfully".to_owned())
    }
}

/// Read one line from the child's stdout within `timeout`. A timeout kills and
/// reaps the child so a hung agent never leaks a process.
fn read_one_line_with_timeout(
    child: &mut std::process::Child,
    timeout: Duration,
) -> Result<Option<String>, String> {
    let stderr = child.stderr.take();
    let stderr_handle = stderr.map(|pipe| {
        std::thread::spawn(move || {
            use std::io::Read;
            let mut buf = String::new();
            let mut pipe = pipe;
            // A stderr read failure only loses diagnostic text; surface
            // the partial buffer instead of swallowing the error.
            match pipe.read_to_string(&mut buf) {
                Ok(_) => {}
                Err(error) => {
                    eprintln!("node: draining agent stderr failed: {error}");
                }
            }
            buf
        })
    });
    let stdout = child.stdout.take().ok_or("stdout unavailable".to_owned())?;
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::BufRead;
        let mut line = String::new();
        let size = std::io::BufReader::new(stdout)
            .read_line(&mut line)
            .unwrap_or_default();
        let _sent = sender.send((size, line));
    });
    // NOTE: no `drain_stderr` join here. The stderr thread reads to EOF,
    // which only arrives when every process holding the pipe has exited;
    // a shell fixture's `sleep` grandchild keeps the pipe open for its full
    // 30s after the shell itself is killed, so an unconditional join would
    // stall this timeout path. The captured stderr is only a diagnostic
    // suffix — see the timeout arm below, which deliberately does not join.
    match receiver.recv_timeout(timeout) {
        Ok((0, _)) => Ok(None),
        Ok((_, line)) => Ok(Some(line)),
        Err(_) => {
            terminate(child);
            // The drain thread only returns at EOF, which a shell fixture's
            // `sleep` grandchild can hold off long past the timeout, so it
            // is detached rather than joined. That also means no stderr text
            // is available here — the drain would still be blocked mid-read
            // — so the error carries the timeout alone instead of pretending
            // to attach a stderr suffix it can never have.
            drop(stderr_handle);
            Err("initialize timed out".to_owned())
        }
    }
}

/// Best-effort termination and reaping of a probe child.
fn terminate(child: &mut std::process::Child) {
    let _killed = child.kill();
    let _waited = child.wait();
}

/// Current process PATH, augmented with the conventional per-user install
/// locations agents are usually found in. A node started by a supervisor
/// with a minimal PATH (no mise shims, no `~/.local/bin`) would otherwise
/// report every compiled-in agent as missing even though the binaries are
/// installed — the user just never exported a richer PATH to the service.
/// Entries are appended only when the directory exists, and the process
/// PATH always wins by keeping its order, so a deliberate PATH choice is
/// never shadowed by a fallback install location.
pub(crate) fn path_env() -> String {
    let current = std::env::var("PATH").unwrap_or_default();
    let mut dirs: Vec<std::path::PathBuf> = std::env::split_paths(&current).collect();
    if let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) {
        for extra in [
            home.join(".local/share/mise/shims"),
            home.join(".local/bin"),
            home.join(".cargo/bin"),
            home.join(".asdf/shims"),
        ] {
            if extra.is_dir() && !dirs.contains(&extra) {
                dirs.push(extra);
            }
        }
    }
    match std::env::join_paths(dirs) {
        Ok(joined) => joined.to_string_lossy().into_owned(),
        Err(_) => current,
    }
}

/// Keep only benign variables safe to hand to a scanned agent. The stage-0
/// decision keeps permission confirmation local, so credentials never cross
/// into the probed process; the pure iterator input is directly testable.
/// The allowlist itself lives in [`is_benign_agent_env`].
pub(crate) fn sanitized_environment(
    vars: impl IntoIterator<Item = (String, String)>,
) -> Vec<(String, String)> {
    vars.into_iter()
        .filter(|(key, value)| !value.is_empty() && is_benign_agent_env(key))
        .collect()
}

/// Whether one variable name is safe and useful for a scanned agent process.
/// Pure and iterator-free so the rule is directly testable. Beyond the
/// locale/terminal basics this also passes the *runtime* variables a typical
/// agent shim needs to start at all: node script agents (`dsh`, `opencode`,
/// `claude-agent-acp`) resolve their interpreter through `PATH` and the
/// shims (mise/asdf) read their data-dir variables to find the real binary.
/// Without them a correctly installed agent cannot answer the initialize
/// handshake and the scan reports it unavailable. Credential-shaped names
/// (anything ending in `_TOKEN`/`_SECRET`/`_KEY`/`_PASSWORD`, or containing
/// `AUTH`) stay blocked even when they share a prefix with an allowed
/// runtime family such as `NODE_` or `MISE_`.
fn is_benign_agent_env(key: &str) -> bool {
    if is_credential_shaped(key) {
        return false;
    }
    key == "PATH"
        || key == "HOME"
        || key == "LANG"
        || key == "TERM"
        || key == "TMPDIR"
        || key == "USER"
        || key == "LOGNAME"
        || key == "SHELL"
        || key.starts_with("LC_")
        || key.starts_with("XDG_")
        || key == "NODE_PATH"
        || key == "NODE_OPTIONS"
        || key == "MISE_DATA_DIR"
        || key == "MISE_SHELL"
        || key == "MISE_STATE_DIR"
        || key == "MISE_CACHE_DIR"
        || key == "MISE_CONFIG_DIR"
        || key == "ASDF_DATA_DIR"
        || key == "ASDF_DIR"
}

/// Credential-shaped variable names never cross into a scanned agent, even
/// when they share a prefix with an allowed runtime family.
fn is_credential_shaped(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    upper.ends_with("_TOKEN")
        || upper.ends_with("_SECRET")
        || upper.ends_with("_KEY")
        || upper.ends_with("_PASSWORD")
        || upper.contains("AUTH")
}

fn unavailable(note: String) -> ProbeResult {
    ProbeResult {
        state: AgentState::Unavailable,
        capabilities: Vec::new(),
        note: Some(note),
    }
}

fn ready(result: &acp::InitializeResult) -> ProbeResult {
    let capabilities = capability_names(&result.agent_capabilities);
    ProbeResult {
        state: AgentState::Ready,
        capabilities,
        note: None,
    }
}

/// Derive stable capability names from the ACP projection for the signed
/// report and the page's capability-based buttons.
fn capability_names(capabilities: &acp::AgentCapabilities) -> Vec<String> {
    let mut names = Vec::new();
    if capabilities.load_session {
        names.push("session/load".to_owned());
    }
    if capabilities
        .prompt_capabilities
        .get("image")
        .and_then(|value| value.as_bool())
        == Some(true)
    {
        names.push("prompt/image".to_owned());
    }
    if capabilities
        .session_capabilities
        .get("list")
        .map(|value| !value.is_null())
        == Some(true)
    {
        names.push("session/list".to_owned());
    }
    if capabilities
        .session_capabilities
        .get("resume")
        .map(|value| !value.is_null())
        == Some(true)
    {
        names.push("session/resume".to_owned());
    }
    names
}

/// Scan the compiled-in support list, or one manually supplied bin, probing
/// each candidate with the 2s initialize handshake and signing one report per
/// candidate. Missing bins are reported so the page can show all three states.
pub fn scan_agents(
    packet: ScanAgentsRequest,
    key_pair: &KeyPair,
) -> Result<Vec<AgentScanReportPacket>, NodeError> {
    let path = path_env();
    let bins: Vec<(String, bool)> = match packet.bin {
        Some(bin) => vec![(bin, true)],
        None => acp_support_list()
            .iter()
            .map(|bin| ((*bin).to_owned(), false))
            .collect(),
    };
    let scanned_at = now_millis()?;
    let mut reports = Vec::with_capacity(bins.len());
    for (bin, is_custom) in bins {
        let probe = probe_by_path(&bin, &path, INITIALIZE_TIMEOUT);
        let request = ScanAgentsRequest {
            // Support-list scanning reports one agent per binary; an explicit
            // agent_id (e.g. the CLI default "cli") describes the request
            // source, not the discovered agent identity.
            agent_id: if is_custom {
                packet.agent_id.clone()
            } else {
                bin.clone()
            },
            bin: Some(bin),
        };
        let report = build_scan_report_from_probe(request, key_pair, &probe, scanned_at, is_custom);
        reports.push(report);
    }
    Ok(reports)
}

/// Build a signed report packet from an existing probe result and timestamp.
fn build_scan_report_from_probe(
    packet: ScanAgentsRequest,
    key_pair: &KeyPair,
    probe: &ProbeResult,
    scanned_at: i64,
    is_custom: bool,
) -> AgentScanReportPacket {
    let public_key = key_pair.public_key();
    let node_id = identity::node_id(&public_key);
    let fingerprint = identity::fingerprint(&public_key);
    let mut capabilities = probe.capabilities.clone();
    capabilities.sort();
    let canonical = identity::canonical_agent_scan(&identity::AgentScanFields {
        node_id: &node_id,
        fingerprint: &fingerprint,
        agent_id: &packet.agent_id,
        state: probe.state.as_str(),
        capabilities: &capabilities,
        note: probe.note.as_deref(),
        detected_bin: packet.bin.as_deref(),
        is_custom,
        scanned_at,
    });
    let signature = identity::sign(key_pair, canonical.as_bytes());
    AgentScanReportPacket {
        node_id,
        agent_id: packet.agent_id,
        state: probe.state,
        capabilities,
        note: probe.note.clone(),
        detected_bin: packet.bin,
        is_custom,
        scanned_at,
        signature: identity::signature_bytes(&signature),
        public_key: identity::public_key_bytes(&public_key),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{AgentState, ScanAgentsRequest};
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    // MIRROR: probe↔wire 测试基建镜像对（第3轮修复，第4轮收口）。本文件与 wire.rs 的
    // script_name/windows_script_body/cmd_fixture_body/script_body、
    // make_script_executable（PermissionsExt 引入行除外，归一化比对）、
    // ScanTmp（含 NEXT_TMP、fn path 与 impl Drop）、READY_RESPONSE 为逐字节镜像
    // 双份；改任一侧必同步另一侧（check.sh C9 差分门禁自动校验，见 scripts/check.sh
    // check_c9）。wire 专有 interactive_script_body + write_interactive_script
    // 不在本镜像内。两条常绿直测两侧各一份。
    #[cfg(unix)]
    fn make_script_executable(path: &std::path::Path) {
        let mut permissions = std::fs::metadata(path).expect("metadata").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(path, permissions).expect("chmod script");
    }
    #[cfg(not(unix))]
    fn make_script_executable(_path: &std::path::Path) {}
    /// Name used for a runnable agent fixture. Only Windows needs the suffix:
    /// `CreateProcess` resolves the executable by extension, so a suffix-less
    /// file is rejected with `%1 is not a valid Win32 application` (os error
    /// 193) no matter which permissions it has.
    /// Uppercase `.CMD` matches the case of the PATHEXT candidate returned by
    /// [`bin_candidates`], so `find_bin("name", path)` resolves to the exact
    /// written path even on the case-insensitive Windows filesystem.
    #[cfg(windows)]
    fn script_name(name: &str) -> String {
        format!("{name}.CMD")
    }
    #[cfg(not(windows))]
    fn script_name(name: &str) -> String {
        name.to_owned()
    }
    /// Fixture body for a runnable agent on Windows. `cmd.exe` needs `@echo off`;
    /// POSIX-only body commands are translated first (see [`cmd_fixture_body`]).
    ///
    /// IMPORTANT: never use `type con` here. `con` is the console device on
    /// Windows and ignores redirected stdin, so with a pipe or `Stdio::null()`
    /// it waits for keyboard input forever (observed as a hung test on the
    /// GitHub `windows-latest` runner). Windows fixtures never drain stdin:
    /// since `fc0e4fd` the probe keeps stdin open until the initialize
    /// response arrives, so a drain-to-EOF wrapper waits forever. The one
    /// request line below is simply left unconsumed (the probe closes the
    /// pipe after its response), which is exactly what `head -n 1 >/dev/null`
    /// never needed either.
    fn windows_script_body(body: &str) -> String {
        format!("@echo off\r\n{}\r\n", cmd_fixture_body(body))
    }
    #[cfg(windows)]
    fn script_body(body: &str) -> String {
        windows_script_body(body)
    }
    #[cfg(not(windows))]
    fn script_body(body: &str) -> String {
        format!("#!/bin/sh\n{body}\n")
    }
    /// Translate a POSIX-authored fixture body into equivalent `cmd.exe`
    /// commands. Fixtures are written once in shell syntax and shared by both
    /// platforms; four constructs do not carry over to `cmd.exe`:
    ///   * `head -n 1 >/dev/null; ` reads one stdin line — dropped: Windows
    ///     fixtures leave stdin unconsumed (see [`windows_script_body`]).
    ///
    ///   * `; ` is not a command separator in `cmd.exe` — use a newline.
    ///
    ///   * `echo 'x'` prints the quotes literally — strip them.
    ///
    ///   * `sleep 30` does not exist — `ping` is a portable delay.
    ///
    /// Pure string substitution so the rendering is unit-testable on any host;
    /// the Windows runner still executes the generated script for real.
    fn cmd_fixture_body(body: &str) -> String {
        body.replace("head -n 1 >/dev/null; ", "")
            .replace("; ", "\r\n")
            .replace('\'', "")
            .replace("sleep 30", "ping -n 31 127.0.0.1 >nul")
    }
    #[test]
    fn cmd_fixture_body_translates_posix_fixtures() {
        // ready response: drop the one-line stdin read and the single quotes
        assert_eq!(
            cmd_fixture_body("head -n 1 >/dev/null; echo '{\"ok\":true}'"),
            "echo {\"ok\":true}"
        );
        // nonzero exit: `;` becomes a real command separator
        assert_eq!(
            cmd_fixture_body("head -n 1 >/dev/null; echo '{\"ok\":true}'; exit 7"),
            "echo {\"ok\":true}\r\nexit 7"
        );
        // malformed json fixture
        assert_eq!(
            cmd_fixture_body("head -n 1 >/dev/null; echo 'not json'"),
            "echo not json"
        );
        // exit-only fixture: nothing to translate but the drain
        assert_eq!(cmd_fixture_body("head -n 1 >/dev/null; exit 0"), "exit 0");
        // hung/timeout fixtures: sleep has a portable replacement
        assert_eq!(
            cmd_fixture_body("head -n 1 >/dev/null; sleep 30"),
            "ping -n 31 127.0.0.1 >nul"
        );
        // stdin-closed fixture: passes through unchanged
        assert_eq!(cmd_fixture_body("echo never-runs"), "echo never-runs");
    }
    #[test]
    fn windows_script_body_leaves_stdin_unconsumed() {
        let body = windows_script_body("head -n 1 >/dev/null; echo '{\"ok\":true}'");
        // No stdin drain: the probe holds stdin open until the response, so
        // a drain-to-EOF wrapper would deadlock the fixture (fc0e4fd).
        assert!(body.starts_with("@echo off\r\n"));
        assert!(
            !body.contains("find /v"),
            "stdin drain-to-EOF deadlocks the probe"
        );
        assert!(body.contains("echo {\"ok\":true}"));
        // Regression: `type con` reads the console and hangs under a pipe/null
        // stdin on windows-latest; it must never appear in a fixture.
        assert!(!body.contains("type con"), "console device drain hangs");
    }
    #[test]
    fn probe_path_result_reports_write_failure_and_reaps_child() {
        let tmp = ScanTmp::new();
        let bin = tmp.write_script("write-failure-agent", "sleep 30");
        let error = probe_path_result_with_write(
            std::path::Path::new(&bin),
            Duration::from_millis(50),
            |_child| Err("injected write failure".to_owned()),
        )
        .expect_err("write failure");
        assert_eq!(error, "injected write failure");
    }
    static NEXT_TMP: AtomicU64 = AtomicU64::new(0);
    struct ScanTmp {
        dir: PathBuf,
    }
    impl ScanTmp {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "fdnode-scan-{}-{}",
                std::process::id(),
                NEXT_TMP.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).expect("create temp dir");
            Self { dir }
        }

        fn write_script(&self, name: &str, body: &str) -> String {
            let path = self.dir.join(script_name(name));
            fs::write(&path, script_body(body)).expect("write script");
            make_script_executable(&path);
            path.to_string_lossy().into_owned()
        }

        fn path(&self) -> String {
            self.dir.to_string_lossy().into_owned()
        }
    }
    impl Drop for ScanTmp {
        fn drop(&mut self) {
            // Cleanup failure only leaks a temp dir into $TMPDIR; report it
            // descriptively instead of swallowing the error silently.
            if let Err(error) = fs::remove_dir_all(&self.dir) {
                eprintln!(
                    "node: removing scan temp dir {} failed: {error}",
                    self.dir.display()
                );
            }
        }
    }
    const READY_RESPONSE: &str = r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"promptCapabilities":{"image":true,"audio":false},"sessionCapabilities":{"list":{},"resume":{}}}}}"#;

    #[test]
    fn probe_by_path_uses_current_process_path() {
        assert_eq!(
            probe_by_path(
                "definitely-not-an-agent",
                &path_env(),
                Duration::from_millis(10)
            )
            .state,
            AgentState::Missing
        );
    }
    #[test]
    fn build_scan_report_from_probe_signs_explicit_probe() {
        let key_pair = KeyPair::generate();
        let probe = ProbeResult {
            state: AgentState::Missing,
            capabilities: Vec::new(),
            note: Some("not found".to_owned()),
        };
        let report = build_scan_report_from_probe(
            ScanAgentsRequest {
                agent_id: "agent-probe".to_owned(),
                bin: Some("definitely-not-an-agent".to_owned()),
            },
            &key_pair,
            &probe,
            1234,
            false,
        );
        assert_eq!(report.state, AgentState::Missing);
        assert_eq!(
            report.detected_bin.as_deref(),
            Some("definitely-not-an-agent")
        );
        assert_eq!(report.scanned_at, 1234);
    }
    #[test]
    fn support_list_is_compiled_in_and_non_empty() {
        assert_eq!(acp_support_list(), &["dsh", "opencode", "claude-agent-acp"]);
        assert!(!acp_support_list().contains(&"claude"));
        assert_eq!(INITIALIZE_TIMEOUT, Duration::from_secs(2));
    }
    #[test]
    fn launch_args_for_bin_maps_known_agents_and_leaves_custom_bins_alone() {
        assert_eq!(
            launch_args_for_bin(std::path::Path::new("dsh")),
            &["--profile", "acp"]
        );
        assert_eq!(
            launch_args_for_bin(std::path::Path::new("/opt/bin/opencode")),
            &["acp"]
        );
        assert!(launch_args_for_bin(std::path::Path::new("claude-agent-acp")).is_empty());
        assert!(launch_args_for_bin(std::path::Path::new("/opt/bin/my-agent")).is_empty());
    }
    #[test]
    fn manifest_agrees_with_support_list_and_lookups() {
        let manifest = agent_support_manifest();
        let bins: Vec<&str> = manifest.iter().map(|support| support.bin).collect();
        assert_eq!(bins.as_slice(), acp_support_list());
        // Repeated lookups share the same static table instead of
        // rebuilding the manifest on every call.
        assert!(std::ptr::eq(
            agent_support_manifest().as_ptr(),
            manifest.as_ptr()
        ));
        for support in manifest {
            assert_eq!(
                launch_args_for_bin(std::path::Path::new(support.bin)),
                support.launch_args
            );
            assert_eq!(
                workspace_config_for_bin(support.bin),
                support.workspace_config
            );
        }
        assert_eq!(workspace_config_for_bin("claude"), None);
        assert!(launch_args_for_bin(std::path::Path::new("claude")).is_empty());
    }
    #[test]
    #[cfg(windows)]
    fn launch_args_for_bin_strips_windows_extension() {
        assert_eq!(
            launch_args_for_bin(std::path::Path::new(r"C:\Tools\dsh.CMD")),
            &["--profile", "acp"]
        );
    }
    #[test]
    fn spawn_probe_passes_launch_args_to_a_known_agent() {
        let tmp = ScanTmp::new();
        let args_file = tmp.dir.join("args.txt");
        // A fixture named `dsh` must receive `--profile acp` before the
        // initialize request. Without the args it writes only `none` and the
        // probe fails — this proves the wiring, not just the mapping table.
        #[cfg(not(windows))]
        let body = format!(
            "printf '%s ' \"$@\" > '{}'; head -n 1 >/dev/null; echo '{}'",
            args_file.display(),
            READY_RESPONSE
        );
        #[cfg(windows)]
        let body = format!(
            "echo %* > \"{}\"\r\necho {}",
            args_file.display(),
            READY_RESPONSE
        );
        let bin = tmp.write_script("dsh", &body);
        let result = probe_path_initialize(std::path::Path::new(&bin), Duration::from_secs(2));
        assert_eq!(result.state, AgentState::Ready);
        let written = fs::read_to_string(&args_file).expect("args file");
        assert!(written.contains("--profile"), "actual args: {written}");
        assert!(written.contains("acp"), "actual args: {written}");
    }
    #[test]
    fn native_claude_cli_is_not_mistaken_for_an_acp_server() {
        let tmp = ScanTmp::new();
        let bin = tmp.write_script("claude", "head -n 1 >/dev/null; echo 'not json'");
        assert!(std::path::Path::new(&bin).exists());
        let result = probe_by_path("claude", &tmp.path(), Duration::from_millis(10));
        assert_eq!(result.state, AgentState::Missing);
        assert_eq!(
            result.note.as_deref(),
            Some("native claude CLI is not an ACP server; install claude-agent-acp instead. See https://github.com/agentclientprotocol/claude-agent-acp")
        );
    }
    #[test]
    fn missing_claude_adapter_explains_how_to_install_it() {
        let tmp = ScanTmp::new();
        let result = probe_by_path("claude-agent-acp", &tmp.path(), Duration::from_millis(10));
        assert_eq!(result.state, AgentState::Missing);
        let note = result.note.as_deref().unwrap_or("");
        assert!(note.contains("ACP adapter"), "actual note: {note}");
        assert!(note.contains("claude-agent-acp"), "actual note: {note}");
    }
    #[test]
    fn find_bin_handles_search_path_manual_path_and_missing() {
        let tmp = ScanTmp::new();
        let explicit = tmp.write_script("manual", "exit 0");
        assert_eq!(
            find_bin("manual", &tmp.path()),
            Some(PathBuf::from(&explicit))
        );
        assert_eq!(find_bin(&explicit, ""), Some(PathBuf::from(&explicit)));
        assert_eq!(find_bin("missing", &tmp.path()), None);
        assert_eq!(find_bin("", &tmp.path()), None);
    }
    #[test]
    fn ready_probe_validates_initialize_and_returns_capabilities() {
        let tmp = ScanTmp::new();
        let bin = tmp.write_script(
            "ready",
            &format!("head -n 1 >/dev/null; echo '{}'", READY_RESPONSE),
        );
        let result = probe_path_initialize(std::path::Path::new(&bin), Duration::from_secs(2));
        assert_eq!(result.state, AgentState::Ready);
        assert!(result.capabilities.contains(&"session/load".to_owned()));
        assert!(result.capabilities.contains(&"prompt/image".to_owned()));
        assert!(result.capabilities.contains(&"session/list".to_owned()));
        assert!(result.capabilities.contains(&"session/resume".to_owned()));
        assert!(result.note.is_none());
    }
    #[test]
    fn invalid_json_response_is_unavailable() {
        let tmp = ScanTmp::new();
        let bin = tmp.write_script("bad-json", "head -n 1 >/dev/null; echo 'not json'");
        let result = probe_path_initialize(std::path::Path::new(&bin), Duration::from_secs(2));
        assert_eq!(result.state, AgentState::Unavailable);
    }
    #[test]
    fn nonzero_exit_is_unavailable() {
        let tmp = ScanTmp::new();
        let bin = tmp.write_script(
            "nonzero",
            &format!("head -n 1 >/dev/null; echo '{}'; exit 7", READY_RESPONSE),
        );
        let result = probe_path_initialize(std::path::Path::new(&bin), Duration::from_secs(2));
        assert_eq!(result.state, AgentState::Unavailable);
        // Without this the test proves nothing: a fixture the platform loader
        // refuses to start also reports Unavailable, so Windows would pass here
        // while every real handshake is broken.
        assert!(
            result
                .note
                .as_deref()
                .unwrap_or("")
                .contains("did not exit successfully"),
            "fixture never reached the agent: {:?}",
            result.note
        );
    }
    #[test]
    fn script_fixture_is_runnable_by_the_platform_loader() {
        let tmp = ScanTmp::new();
        let bin = tmp.write_script("loader", "head -n 1 >/dev/null; exit 0");
        let status = std::process::Command::new(&bin)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap_or_else(|error| panic!("fixture {bin} is not runnable: {error}"));
        assert!(status.success(), "fixture {bin} exited with {status}");
    }
    #[test]
    fn empty_stdout_is_unavailable() {
        let tmp = ScanTmp::new();
        let bin = tmp.write_script("silent", "head -n 1 >/dev/null; exit 0");
        let result = probe_path_initialize(std::path::Path::new(&bin), Duration::from_secs(2));
        assert_eq!(result.state, AgentState::Unavailable);
        assert!(result
            .note
            .as_deref()
            .unwrap_or("")
            .contains("without an initialize result"));
    }
    #[test]
    fn timeout_probe_kills_hung_agent() {
        let tmp = ScanTmp::new();
        let bin = tmp.write_script("hung", "head -n 1 >/dev/null; sleep 30");
        let started = std::time::Instant::now();
        let result = probe_path_initialize(std::path::Path::new(&bin), Duration::from_millis(100));
        assert_eq!(result.state, AgentState::Unavailable);
        assert!(result.note.as_deref().unwrap_or("").contains("timed out"));
        assert!(started.elapsed() < Duration::from_secs(3));
    }
    #[test]
    fn timeout_probe_bounds_wait_after_valid_response() {
        let tmp = ScanTmp::new();
        let bin = tmp.write_script(
            "slow-exit",
            &format!("head -n 1 >/dev/null; echo '{}'; sleep 30", READY_RESPONSE),
        );
        let started = std::time::Instant::now();
        let result = probe_path_initialize(std::path::Path::new(&bin), Duration::from_millis(150));
        let elapsed = started.elapsed();
        assert_eq!(result.state, AgentState::Unavailable);
        // The 150ms budget is consumed by BOTH phases in sequence (line read,
        // then a fresh wait budget computed from the same total timeout), so
        // under heavy parallel load the line reader can still be awaiting
        // scheduling when the budget expires: it then sees the stdin-closed
        // child exit and reports the closed-stdout path instead of reaching
        // `wait_with_timeout`'s deadline. Either way the probe bounded the
        // hung child as Unavailable — what must stay deterministic is that
        // it finished promptly, which the elapsed bound locks.
        let note = result.note.as_deref().unwrap_or("");
        assert!(
            note.contains("initialize deadline") || note.contains("closed stdout"),
            "unexpected note: {note}"
        );
        assert!(elapsed < Duration::from_secs(3));
    }
    #[test]
    fn initialize_write_failure_is_unavailable_and_reaps_child() {
        let tmp = ScanTmp::new();
        // No shebang: the shell interprets the initializer as a command and
        // exits immediately with a non-ACP stdout line.
        let bin = tmp.write_script("closed-stdin", "echo never-runs");
        let started = std::time::Instant::now();
        let result = probe_path_initialize(std::path::Path::new(&bin), Duration::from_millis(150));
        assert_eq!(result.state, AgentState::Unavailable);
        let note = result.note.as_deref().unwrap_or("");
        assert!(
            note.contains("initialize write failed") || note.contains("invalid initialize JSON"),
            "unexpected note: {note}"
        );
        assert!(started.elapsed() < Duration::from_secs(3));
    }
    /// Spawn a child that exits with `code` using a command the platform loader
    /// can actually run — `/bin/sh` on Windows fails to start at all, which would
    /// turn this test into a fixture failure instead of a status assertion.
    fn spawn_exit_with(code: u8) -> std::process::Child {
        #[cfg(windows)]
        {
            std::process::Command::new("cmd")
                .args(["/C", &format!("exit {code}")])
                .spawn()
                .expect("spawn exit child")
        }
        #[cfg(not(windows))]
        {
            std::process::Command::new("/bin/sh")
                .args(["-c", &format!("exit {code}")])
                .spawn()
                .expect("spawn exit child")
        }
    }
    #[test]
    fn wait_with_timeout_reports_readiness_and_timeout() {
        let init = acp::decode_initialize_result(READY_RESPONSE).expect("initialize result");
        let mut quick = spawn_exit_with(0);
        let status = wait_with_timeout(&mut quick, Duration::from_secs(1)).expect("quick status");
        assert!(status.success());
        let ready = ready_or_unavailable(&init, status);
        assert_eq!(ready.state, AgentState::Ready);
        let mut failed = spawn_exit_with(7);
        let status = wait_with_timeout(&mut failed, Duration::from_secs(1)).expect("failed status");
        let unavailable = ready_or_unavailable(&init, status);
        assert_eq!(unavailable.state, AgentState::Unavailable);
    }
    #[test]
    fn sanitized_environment_allows_only_benign_variables() {
        let vars = [
            ("PATH".to_owned(), "/usr/bin".to_owned()),
            ("HOME".to_owned(), "/home/test".to_owned()),
            ("LANG".to_owned(), "C.UTF-8".to_owned()),
            ("LC_ALL".to_owned(), "C.UTF-8".to_owned()),
            ("TERM".to_owned(), "xterm".to_owned()),
            ("TMPDIR".to_owned(), "/tmp".to_owned()),
            ("MY_TOKEN".to_owned(), "secret".to_owned()),
            ("GIT_TOKEN".to_owned(), "secret".to_owned()),
            ("SSH_AUTH_SOCK".to_owned(), "/tmp/socket".to_owned()),
        ];
        let sanitized = sanitized_environment(vars);
        assert!(sanitized.contains(&("PATH".to_owned(), "/usr/bin".to_owned())));
        assert!(sanitized.contains(&("LC_ALL".to_owned(), "C.UTF-8".to_owned())));
        assert!(!sanitized.iter().any(|(key, value)| key == "MY_TOKEN"
            || value == "secret"
            || key.starts_with("GIT_")
            || key.starts_with("SSH_")));
    }
    #[test]
    fn missing_binary_probe_is_missing() {
        let tmp = ScanTmp::new();
        let result = probe_by_path(
            "definitely-not-an-agent",
            &tmp.path(),
            Duration::from_millis(10),
        );
        assert_eq!(result.state, AgentState::Missing);
        assert_eq!(result.capabilities, Vec::<String>::new());
    }
    #[test]
    fn capability_names_reads_acp_projection_fields() {
        let value: acp::InitializeResult = serde_json::from_value(serde_json::json!({
            "protocolVersion": 1,
            "agentCapabilities": {
                "loadSession": true,
                "promptCapabilities": {"image": true},
                "sessionCapabilities": {"list": {}, "resume": null},
                "mcpCapabilities": {},
                "auth": {}
            },
            "authMethods": []
        }))
        .expect("projection");
        let names = capability_names(&value.agent_capabilities);
        assert_eq!(
            names,
            vec![
                "session/load".to_owned(),
                "prompt/image".to_owned(),
                "session/list".to_owned(),
            ]
        );
    }
    #[test]
    fn signed_report_has_identity_shape_and_all_fields() {
        let key_pair = KeyPair::generate();
        let packet = ScanAgentsRequest {
            agent_id: "agent-1".to_owned(),
            bin: Some("manual".to_owned()),
        };
        let probe = ProbeResult {
            state: AgentState::Ready,
            capabilities: vec!["session/load".to_owned(), "prompt/image".to_owned()],
            note: Some("ok".to_owned()),
        };
        let report = build_scan_report_from_probe(packet, &key_pair, &probe, 1234, true);
        let public_key =
            identity::verifying_key_from_bytes(&report.public_key).expect("public key");
        assert_eq!(report.node_id, identity::node_id(&public_key));
        assert_eq!(
            identity::fingerprint(&public_key),
            identity::node_id(&public_key)
        );
        assert_eq!(report.agent_id, "agent-1");
        assert_eq!(report.state, AgentState::Ready);
        assert_eq!(report.capabilities, vec!["prompt/image", "session/load"]);
        assert_eq!(report.note.as_deref(), Some("ok"));
        assert_eq!(report.detected_bin.as_deref(), Some("manual"));
        assert!(report.is_custom);
        assert_eq!(report.scanned_at, 1234);
        assert_eq!(report.signature.len(), 64);
        assert!(identity::verify_agent_scan(&identity::AgentScanClaim {
            public_key: &report.public_key,
            signature: &report.signature,
            claimed_node_id: &report.node_id,
            agent_id: &report.agent_id,
            state: report.state.as_str(),
            capabilities: &report.capabilities,
            note: report.note.as_deref(),
            detected_bin: report.detected_bin.as_deref(),
            is_custom: report.is_custom,
            scanned_at: report.scanned_at,
        })
        .expect("valid scan report"));
        assert!(!identity::verify(
            &public_key,
            b"tampered",
            &identity::signature_from_bytes(&report.signature).expect("signature")
        ));
    }
    #[test]
    fn scan_agents_probes_manual_bin_and_signs_report() {
        let tmp = ScanTmp::new();
        let bin = tmp.write_script(
            "manual-agent",
            &format!("head -n 1 >/dev/null; echo '{}'", READY_RESPONSE),
        );
        let key_pair = KeyPair::generate();
        let reports = scan_agents(
            ScanAgentsRequest {
                agent_id: "agent-3".to_owned(),
                bin: Some(bin.clone()),
            },
            &key_pair,
        )
        .expect("scan reports");
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].state, AgentState::Ready);
        assert!(reports[0].is_custom);
        assert_eq!(reports[0].detected_bin.as_deref(), Some(bin.as_str()));
        assert!(!reports[0].signature.is_empty());
    }
    #[test]
    fn scan_agents_without_bin_reports_all_compiled_in_bins() {
        let key_pair = KeyPair::generate();
        let reports = scan_agents(
            ScanAgentsRequest {
                agent_id: "agent-4".to_owned(),
                bin: None,
            },
            &key_pair,
        )
        .expect("scan reports");
        assert_eq!(reports.len(), acp_support_list().len());
        for (report, bin) in reports.iter().zip(acp_support_list().iter()) {
            assert!(!report.is_custom);
            assert_eq!(report.agent_id.as_str(), *bin);
            assert_eq!(report.detected_bin.as_deref(), Some(*bin));
            assert_eq!(report.public_key.len(), 32);
            assert_eq!(report.signature.len(), 64);
        }
    }
}
