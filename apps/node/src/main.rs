mod acp_client;
mod session;
mod upgrade;
mod workbench;
mod workspace;

#[cfg(test)]
use protocol::{
    SessionCommand, COMMAND_PERMISSION_DECISION, NODE_EVENTS_PATH, NODE_PERMISSION_PATH,
};
use session::*;

use acp::{AgentProbe, RegistryEntry, SessionSummary};
use identity::KeyPair;
use protocol::{
    AgentReportRequest, CommandResult, CommandResultRequest, HeartbeatRequest, HeartbeatResponse,
    JoinRequest, NodeCommand, SessionReportRequest, COMMAND_RESUME_SESSION, COMMAND_START_SESSION,
    COMMAND_SWITCH_AGENT, COMMAND_SWITCH_MODEL, NODE_AGENTS_PATH, NODE_COMMANDS_PATH,
    NODE_HEARTBEAT_PATH, NODE_JOIN_PATH, NODE_KEY_HEADER, NODE_REGISTRY_BINS_PATH,
    NODE_REGISTRY_PATH, NODE_SESSIONS_PATH, NODE_SIGNATURE_HEADER, SESSION_RESUME,
};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Hub calls must never hang forever: a silent or unreachable Hub would
/// otherwise keep the node waiting with no heartbeat and no error.
const HUB_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const HUB_READ_TIMEOUT: Duration = Duration::from_secs(30);
const HUB_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
/// Retrying a failed heartbeat backs off up to this long, so a long Hub
/// outage neither spams requests nor gives up on the node.
const MAX_HEARTBEAT_BACKOFF: Duration = Duration::from_secs(60);

fn hub_client(
    connect_timeout: Duration,
    read_timeout: Duration,
    request_timeout: Duration,
) -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .connect_timeout(connect_timeout)
        .read_timeout(read_timeout)
        .timeout(request_timeout)
        .build()
}

#[derive(Clone, Debug)]
pub struct Config {
    pub hub: String,
    pub token: String,
    pub name: String,
    pub base: PathBuf,
    pub work_dir: PathBuf,
    pub bin_path: PathBuf,
    pub resume_session: Option<String>,
    pub resume_bin: Option<PathBuf>,
    pub heartbeat_interval: Duration,
    pub tags: Vec<String>,
}

impl Config {
    pub fn from_env() -> Result<Self, Box<dyn std::error::Error>> {
        let hub = parse_hub_url(
            &std::env::var("FDHUB_URL")
                .unwrap_or_else(|_| format!("http://127.0.0.1:{}", protocol::DEFAULT_HUB_PORT)),
        );
        let token = std::env::var("FDJOIN_TOKEN").unwrap_or_default();
        let name = std::env::var("FDNODE_NAME").unwrap_or_else(|_| "fdnode".to_string());
        // `base` stores the node's key, log and skills; `work_dir` is what
        // agents receive as their cwd. ACP agents reject relative cwd, so
        // resolve both once here.
        let base = std::path::absolute(PathBuf::from(
            std::env::var("FDNODE_DATA_DIR").unwrap_or_else(|_| "data/node".to_string()),
        ))?;
        // The admission token is consumed on the first join. A node that
        // already has its identity key re-joins with a signature, so the
        // token is no longer required after that.
        if token.is_empty() && !identity_key_path(&base).is_file() {
            return Err("FDJOIN_TOKEN is required for the first join".into());
        }
        let work_dir = match std::env::var("FDNODE_WORK_DIR") {
            Ok(value) => {
                let dir = std::path::absolute(PathBuf::from(value))?;
                if !dir.is_dir() {
                    return Err(
                        format!("FDNODE_WORK_DIR {} is not a directory", dir.display()).into(),
                    );
                }
                dir
            }
            Err(_) => {
                let dir = base.join("work");
                std::fs::create_dir_all(&dir)?;
                dir
            }
        };
        let bin_path = std::env::current_exe()?;
        Ok(Self {
            hub,
            token,
            name,
            base,
            work_dir,
            bin_path,
            resume_session: std::env::var("FDRESUME_SESSION").ok(),
            resume_bin: std::env::var("FDRESUME_BIN").ok().map(PathBuf::from),
            heartbeat_interval: heartbeat_interval(),
            tags: parse_tags(&std::env::var("FDNODE_TAGS").unwrap_or_default()),
        })
    }
}

pub fn parse_tags(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .map(str::to_string)
        .collect()
}

pub fn identity_key_path(base: &Path) -> PathBuf {
    base.join("node.key")
}

pub fn load_or_create_key(base: &Path) -> Result<KeyPair, Box<dyn std::error::Error>> {
    let path = identity_key_path(base);
    if path.is_file() {
        // The key may come from a backup or an older version; never keep
        // using it while other accounts can read it.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path)?.permissions().mode() & 0o777;
            if mode != 0o600 {
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
            }
        }
        let bytes = std::fs::read(&path)?;
        let private = hex::decode(bytes)?;
        let key_bytes: [u8; 32] = private
            .try_into()
            .map_err(|_| "invalid private key length")?;
        return Ok(KeyPair::from_bytes(key_bytes));
    }
    let key = KeyPair::generate();
    std::fs::create_dir_all(base)?;
    // Write to a sibling file with owner-only permissions, then rename, so a
    // partially written or world-readable key never exists at the final path.
    let staging = path.with_extension(format!("tmp-{}", std::process::id()));
    if staging.exists() {
        // Leftover from a crashed run; it may have been created world-readable.
        std::fs::remove_file(&staging)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // The mode applies at creation, so the key is never readable by others
        // even for the instant between writing and chmod.
        options.mode(0o600);
    }
    {
        use std::io::Write;
        let mut file = options.open(&staging)?;
        file.write_all(key.private_hex().as_bytes())?;
        // Renaming before the bytes reach the disk could leave an empty key.
        file.sync_all()?;
    }
    std::fs::rename(&staging, &path)?;
    Ok(key)
}

async fn body_or_placeholder(response: reqwest::Response) -> String {
    match response.text().await {
        Ok(text) => text,
        Err(error) => format!("<unreadable body: {error}>"),
    }
}

/// The body of a Hub reply that must be a success: a non-2xx status becomes an
/// error naming the request and the Hub's message, so every caller reports
/// failures the same way.
async fn checked_body(
    response: reqwest::Response,
    label: &str,
) -> Result<String, Box<dyn std::error::Error>> {
    let status = response.status();
    let text = body_or_placeholder(response).await;
    if !status.is_success() {
        return Err(format!("{label} failed: {status} {text}").into());
    }
    Ok(text)
}

async fn send_signed<T: serde::Serialize>(
    client: &reqwest::Client,
    url: &str,
    body: &T,
    key: &KeyPair,
) -> Result<String, Box<dyn std::error::Error>> {
    let bytes = serde_json::to_vec(body)?;
    let target = request_target(url);
    let signature = key.sign(&protocol::signing_payload("POST", &target, &bytes));
    let response = client
        .post(url)
        .header("content-type", "application/json")
        .header(NODE_KEY_HEADER, key.public_hex())
        .header(NODE_SIGNATURE_HEADER, signature)
        .body(bytes)
        .send()
        .await?;
    checked_body(response, &format!("POST {url}")).await
}

pub async fn post_signed<T: serde::Serialize>(
    client: &reqwest::Client,
    url: &str,
    body: &T,
    key: &KeyPair,
) -> Result<(), Box<dyn std::error::Error>> {
    send_signed(client, url, body, key).await.map(|_text| ())
}

pub async fn post_signed_json<T: serde::Serialize, R: serde::de::DeserializeOwned>(
    client: &reqwest::Client,
    url: &str,
    body: &T,
    key: &KeyPair,
) -> Result<R, Box<dyn std::error::Error>> {
    Ok(serde_json::from_str(
        &send_signed(client, url, body, key).await?,
    )?)
}

/// Formats an error together with its source chain. `reqwest`'s display text
/// omits the connect/timeout/DNS cause, which is exactly what a node operator
/// needs when a Hub endpoint stops answering.
pub fn error_chain(error: &(dyn std::error::Error + 'static)) -> String {
    let mut text = error.to_string();
    let mut current = error.source();
    while let Some(source) = current {
        text.push_str(": ");
        text.push_str(&source.to_string());
        current = source.source();
    }
    text
}

/// Adds up to ±20% jitter so nodes that lost the same Hub do not reconnect in
/// lockstep. The returned duration is always positive.
pub fn jittered_backoff(base: Duration) -> Duration {
    let millis = base.as_millis() as f64;
    let factor = 0.8 + rand::random::<f64>() * 0.4;
    Duration::from_millis((millis * factor).max(1.0) as u64)
}

pub fn parse_hub_url(hub: &str) -> String {
    hub.trim_end_matches('/').to_string()
}

/// Path and query of an absolute URL: exactly what the Hub sees as the
/// request target, and what the signature has to cover.
fn request_target(url: &str) -> String {
    let after_scheme = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    match after_scheme.split_once('/') {
        Some((_, rest)) => format!("/{rest}"),
        None => "/".to_string(),
    }
}

/// Signed GET for node-facing reads: a node has no web cookie, so the
/// signature covers method, request path and the (empty) body.
async fn get_signed<T: serde::de::DeserializeOwned>(
    client: &reqwest::Client,
    hub: &str,
    path: &str,
    key: &KeyPair,
) -> Result<T, Box<dyn std::error::Error>> {
    let signature = key.sign(&protocol::signing_payload("GET", path, b""));
    let response = client
        .get(format!("{hub}{path}"))
        .header(NODE_KEY_HEADER, key.public_hex())
        .header(NODE_SIGNATURE_HEADER, signature)
        .send()
        .await?;
    let text = checked_body(response, &format!("GET {path}")).await?;
    Ok(serde_json::from_str(&text)?)
}

/// Manual bins are exposed as registry entries too, but an entry that already
/// exists in the registry keeps its id: duplicate ids would make the same agent
/// appear twice and break binary lookup.
pub fn merge_registry(
    mut entries: Vec<RegistryEntry>,
    manual_bins: &[String],
) -> Vec<RegistryEntry> {
    for bin in manual_bins {
        let id = Path::new(bin)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(bin.as_str());
        if entries.iter().any(|entry| entry.id == id) {
            continue;
        }
        entries.push(RegistryEntry {
            id: id.to_string(),
            name: id.to_string(),
            version: String::new(),
            description: String::new(),
            repository: String::new(),
            license: String::new(),
            icon: String::new(),
            distribution: bin.clone(),
            auth_methods: Vec::new(),
            fd_bin: std::path::Path::new(&bin)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(id)
                .to_string(),
            fd_args: Vec::new(),
        });
    }
    entries
}

/// The node's view of the agent registry: the Hub's entries plus the manual
/// binaries, and the manual binaries themselves, which are needed to resolve
/// an entry to a path.
pub struct Registry {
    pub entries: Vec<RegistryEntry>,
    pub manual_bins: Vec<String>,
}

impl Registry {
    pub async fn fetch(
        client: &reqwest::Client,
        hub: &str,
        key: &KeyPair,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let manual_bins: Vec<String> =
            get_signed(client, hub, NODE_REGISTRY_BINS_PATH, key).await?;
        let entries =
            get_signed::<Vec<RegistryEntry>>(client, hub, NODE_REGISTRY_PATH, key).await?;
        Ok(Self {
            entries: merge_registry(entries, &manual_bins),
            manual_bins,
        })
    }
}

/// How one registry entry is launched on this node: the executable to spawn,
/// the arguments that follow it, and a dedupe key that keeps distinct launcher
/// packages (for example two different `npx` agents) from collapsing into one
/// entry just because they share the `npx` binary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentLaunch {
    pub bin: PathBuf,
    pub args: Vec<String>,
    pub key: String,
}

fn launcher_for(distribution: &str) -> Option<(&'static str, &str)> {
    let trimmed = distribution.trim();
    let (kind, package) = trimmed.split_once(' ')?;
    let package = package.trim();
    match kind {
        "npx" => Some(("npx", package)),
        "uvx" => Some(("uvx", package)),
        _ => None,
    }
}

/// Resolves the command for a registry entry. A binary entry runs the file
/// directly; an `npx <package>` / `uvx <package>` entry runs the launcher that
/// is actually installed on this node (`npx -y <package> <fd_args...>` or
/// `uvx <package> <fd_args...>`). Discovery never runs the launcher, so no
/// package is installed or upgraded just by scanning.
pub fn launch_for_entry(entry: &RegistryEntry, manual_bins: &[String]) -> Option<AgentLaunch> {
    launch_for_entry_in(entry, manual_bins, &search_dirs())
}

fn launch_for_entry_in(
    entry: &RegistryEntry,
    manual_bins: &[String],
    dirs: &[PathBuf],
) -> Option<AgentLaunch> {
    if Path::new(&entry.distribution).is_file() {
        return Some(AgentLaunch {
            bin: PathBuf::from(&entry.distribution),
            args: entry.fd_args.clone(),
            key: entry.distribution.clone(),
        });
    }
    if let Some(bin) = manual_bin_for_entry(entry, manual_bins) {
        let key = format!("manual:{}", bin.display());
        return Some(AgentLaunch {
            bin,
            args: entry.fd_args.clone(),
            key,
        });
    }
    if !entry.fd_bin.is_empty() {
        let bin = find_in_scan_dirs(&entry.fd_bin, dirs)?;
        return Some(AgentLaunch {
            key: bin.display().to_string(),
            bin,
            args: entry.fd_args.clone(),
        });
    }
    if let Some((launcher, package)) = launcher_for(&entry.distribution) {
        return launcher_launch(launcher, package, &entry.fd_args, dirs);
    }
    let fallback = if entry.distribution.is_empty() || entry.distribution == "binary" {
        entry.id.as_str()
    } else if !entry.distribution.contains('/')
        && !entry.distribution.contains('\\')
        && !is_bare_launcher(&entry.distribution)
    {
        entry.distribution.as_str()
    } else {
        return None;
    };
    let bin = find_in_scan_dirs(fallback, dirs)?;
    Some(AgentLaunch {
        key: bin.display().to_string(),
        bin,
        args: entry.fd_args.clone(),
    })
}

/// `npx` / `uvx` without a package name is malformed registry metadata, not a
/// command to run: spawning bare `npx` would both fail and touch the network.
fn is_bare_launcher(distribution: &str) -> bool {
    matches!(distribution.trim(), "npx" | "uvx")
}

/// A manual bin configured by the user for this entry. It wins over the
/// registry distribution, so a user who already installed the agent locally
/// never goes through `npx` / `uvx`.
fn manual_bin_for_entry(entry: &RegistryEntry, manual_bins: &[String]) -> Option<PathBuf> {
    manual_bins
        .iter()
        .find(|bin| {
            let name = Path::new(bin).file_name().and_then(|name| name.to_str());
            name == Some(entry.id.as_str())
                || (!entry.fd_bin.is_empty() && name == Some(entry.fd_bin.as_str()))
        })
        .map(PathBuf::from)
}

/// The launcher distribution of an entry that has no local override. Such an
/// entry must not be spawned during discovery: `npx` / `uvx` would fetch the
/// package from the network, which Stage 0 decision 5 forbids for scans.
fn unprobed_launcher(entry: &RegistryEntry, manual_bins: &[String]) -> Option<&'static str> {
    if Path::new(&entry.distribution).is_file()
        || !entry.fd_bin.is_empty()
        || manual_bin_for_entry(entry, manual_bins).is_some()
    {
        return None;
    }
    launcher_for(&entry.distribution).map(|(launcher, _package)| launcher)
}

/// The probe verdict for a launcher distribution, or `None` when the entry is
/// launched as a normal binary and must go through the real ACP handshake.
/// A launcher entry is never spawned here, so discovery cannot trigger a
/// network install.
fn scan_launcher_probe(
    entry: &RegistryEntry,
    manual_bins: &[String],
    node: &str,
    dirs: &[PathBuf],
) -> Option<AgentProbe> {
    let launcher = unprobed_launcher(entry, manual_bins)?;
    Some(launcher_probe_in(entry, launcher, node, dirs))
}

fn search_dirs() -> Vec<PathBuf> {
    let path = std::env::var_os("PATH");
    let home = user_home();
    scan_dirs(path.as_deref(), home.as_deref())
}

/// Resolves a launcher distribution to the exact command that will be spawned:
/// `npx -y <package> <args...>` or `uvx <package> <args...>`. The launcher must
/// already be installed; nothing here downloads it.
fn launcher_launch(
    launcher: &str,
    package: &str,
    fd_args: &[String],
    dirs: &[PathBuf],
) -> Option<AgentLaunch> {
    let bin = find_in_scan_dirs(launcher, dirs)?;
    let mut args = Vec::new();
    if launcher == "npx" {
        args.push("-y".to_string());
    }
    args.push(package.to_string());
    args.extend(fd_args.iter().cloned());
    Some(AgentLaunch {
        key: format!("{launcher} {package}"),
        bin,
        args,
    })
}

fn launcher_probe_in(
    entry: &RegistryEntry,
    launcher: &str,
    node: &str,
    dirs: &[PathBuf],
) -> AgentProbe {
    if find_in_scan_dirs(launcher, dirs).is_some() {
        AgentProbe {
            id: entry.id.clone(),
            name: entry.name.clone(),
            status: protocol::PROBE_READY.to_string(),
            fd_node: node.to_string(),
            fd_reason: None,
        }
    } else {
        AgentProbe {
            id: entry.id.clone(),
            name: entry.name.clone(),
            status: protocol::PROBE_NOT_FOUND.to_string(),
            fd_node: node.to_string(),
            fd_reason: Some(format!(
                "节点未找到 {launcher}（npx / uvx 分发的 agent 需要装有 {launcher}）"
            )),
        }
    }
}

/// Registry entries can share one real binary (for example an old `-v2` id and
/// its canonical id). Probe the binary once so the node does not advertise the
/// same executable twice.
pub fn dedupe_entries_by_bin(
    entries: Vec<RegistryEntry>,
    manual_bins: &[String],
) -> Vec<RegistryEntry> {
    let mut seen = Vec::new();
    let mut unique = Vec::new();
    for entry in entries {
        if let Some(launch) = launch_for_entry(&entry, manual_bins) {
            if seen.contains(&launch.key) {
                continue;
            }
            seen.push(launch.key);
        }
        unique.push(entry);
    }
    unique
}

/// Executable suffixes probed when a name has no extension. Windows agents are
/// installed as `.cmd` / `.bat` shims or `.exe` files, while Unix commands have
/// no suffix. Keeping this as data lets Linux tests exercise the Windows search
/// without compiling a platform-only branch.
#[cfg(windows)]
fn executable_extensions() -> &'static [&'static str] {
    &[".exe", ".cmd", ".bat", ".com", ""]
}

#[cfg(not(windows))]
fn executable_extensions() -> &'static [&'static str] {
    &[""]
}

#[cfg(test)]
fn find_in_path_var(name: &str, path: &std::ffi::OsStr) -> Option<PathBuf> {
    find_in_scan_dirs(name, &std::env::split_paths(path).collect::<Vec<_>>())
}

fn find_in_scan_dirs(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    find_in_scan_dirs_with_extensions(name, dirs, executable_extensions())
}

fn find_in_scan_dirs_with_extensions(
    name: &str,
    dirs: &[PathBuf],
    extensions: &[&str],
) -> Option<PathBuf> {
    for directory in dirs {
        for extension in extensions {
            let candidate = directory.join(format!("{name}{extension}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// The user's home directory. `HOME` is the Unix convention; a Windows service
/// or scheduled task usually exposes `USERPROFILE` instead, and a node started
/// by systemd with a stripped environment may have neither, so fall back to the
/// account database on Unix.
fn user_home() -> Option<PathBuf> {
    home_from_values(std::env::var_os("HOME"), std::env::var_os("USERPROFILE"))
}

fn home_from_values(
    home: Option<std::ffi::OsString>,
    userprofile: Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    [home, userprofile]
        .into_iter()
        .flatten()
        .find(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Directories probed for agent executables. Nodes installed as a service get
/// a minimal `PATH` from systemd/launchd, which hides agents installed under
/// the user's home (mise, npm global, nvm, bun, ...). Adding these locations
/// keeps discovery consistent with an interactive shell.
fn scan_dirs(path: Option<&std::ffi::OsStr>, home: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = path
        .map(std::env::split_paths)
        .map(|paths| paths.collect())
        .unwrap_or_default();
    if let Some(home) = home {
        for relative in [
            ".local/bin",
            ".npm-global/bin",
            ".bin",
            "bin",
            ".cargo/bin",
            ".bun/bin",
            ".volta/bin",
            ".asdf/shims",
            ".local/share/mise/shims",
            "AppData/Roaming/npm",
            "AppData/Local/Programs",
            "AppData/Local/Microsoft/WindowsApps",
            "AppData/Local/mise/shims",
        ] {
            dirs.push(home.join(relative));
        }
        for root in [
            home.join(".local/share/mise/installs"),
            home.join(".nvm/versions/node"),
            home.join("AppData/Local/mise/installs"),
        ] {
            let Ok(entries) = std::fs::read_dir(&root) else {
                continue;
            };
            for entry in entries.flatten() {
                let base = entry.path();
                let direct = base.join("bin");
                if direct.is_dir() {
                    dirs.push(direct);
                    continue;
                }
                let Ok(versions) = std::fs::read_dir(&base) else {
                    continue;
                };
                for version in versions.flatten() {
                    let bin = version.path().join("bin");
                    if bin.is_dir() {
                        dirs.push(bin);
                    }
                }
            }
        }
    }
    dirs.sort();
    dirs.dedup();
    dirs
}

pub fn heartbeat_interval() -> Duration {
    Duration::from_secs(10)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeartbeatEvent {
    /// The Hub announced a new scan epoch: rescan the registry.
    Scan(u64),
    Command(NodeCommand),
    /// The Hub is running a different version than this node.
    Upgrade(String),
}

/// Decisions already applied on this node for the current run: lets an
/// in-flight prompt answer a permission request without waiting for a
/// heartbeat round trip.
pub(crate) type DecisionTable = Arc<Mutex<std::collections::HashMap<String, String>>>;

/// Result of one registry scan, handed back so the heartbeat knows whether
/// the epoch may be acknowledged or has to be retried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanOutcome {
    pub epoch: u64,
    pub ok: bool,
}

/// The last scan result, shared between the heartbeat task and the run loop.
/// It is a plain value rather than a channel so reporting a scan never blocks:
/// a slow scan cannot hold up shutdown, and the heartbeat reads the latest
/// result on each tick.
#[derive(Clone, Default)]
pub struct ScanAck {
    scan: Arc<Mutex<Option<ScanOutcome>>>,
    upgrade_failed: Arc<Mutex<bool>>,
}

/// Locks the shared slot, recovering a poisoned lock. Only plain assignments
/// happen while the lock is held, so a poisoned lock still holds a complete
/// value and recovering it cannot hide a failed scan.
pub(crate) fn lock<'a, T>(mutex: &'a Mutex<T>) -> std::sync::MutexGuard<'a, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl ScanAck {
    /// Stores a new result, replacing any result the heartbeat has not read
    /// yet: only the latest scan matters.
    pub fn record(&self, outcome: ScanOutcome) {
        *lock(&self.scan) = Some(outcome);
    }

    fn take(&self) -> Option<ScanOutcome> {
        lock(&self.scan).take()
    }

    /// Lets the next heartbeat retry an upgrade that could not be downloaded
    /// or installed, so a transient Hub outage does not strand the node on
    /// the old binary until it restarts.
    pub fn record_upgrade_failed(&self) {
        *lock(&self.upgrade_failed) = true;
    }

    fn take_upgrade_failed(&self) -> bool {
        let mut failed = lock(&self.upgrade_failed);
        let value = *failed;
        *failed = false;
        value
    }
}

/// Retries a startup step until it succeeds. The Hub may still be starting
/// when the node comes up, so one refused request must not end the node: it
/// backs off like a failed heartbeat and tries again. `None` means a shutdown
/// arrived during the wait, so the node was never able to start.
async fn retry_with_backoff<T, E, F, Fut>(
    mut step: F,
    mut backoff: Duration,
    description: &str,
    shutdown: impl std::future::Future<Output = ()>,
) -> Option<T>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, E>>,
    E: std::fmt::Display,
{
    tokio::pin!(shutdown);
    loop {
        // A long probe must not hold up a shutdown: the step is abandoned the
        // moment the node is asked to stop.
        let step_result = tokio::select! {
            () = &mut shutdown => return None,
            outcome = step() => outcome,
        };
        match step_result {
            Ok(value) => return Some(value),
            Err(error) => {
                tracing::warn!(error = %error, retry_in = ?backoff, "{} failed; retrying", description);
                tokio::select! {
                    () = tokio::time::sleep(backoff) => {}
                    () = &mut shutdown => return None,
                }
                backoff = (backoff * 2).min(MAX_HEARTBEAT_BACKOFF);
            }
        }
    }
}

/// Joins the Hub, waiting out a Hub that is not up yet. A shutdown during the
/// wait ends the node instead of joining it later.
async fn join_hub(
    client: &reqwest::Client,
    config: &Config,
    key: &KeyPair,
    shutdown: impl std::future::Future<Output = ()>,
) -> Option<()> {
    let url = format!("{}{NODE_JOIN_PATH}", config.hub);
    let request = JoinRequest {
        token: config.token.clone(),
        node_name: config.name.clone(),
    };
    retry_with_backoff(
        || post_signed(client, &url, &request, key),
        config.heartbeat_interval,
        "node join",
        shutdown,
    )
    .await?;
    tracing::info!(node = %config.name, hub = %config.hub, "node joined hub");
    Some(())
}

/// One startup scan; the node keeps retrying instead of exiting, exactly like
/// a scan that fails later in the run loop.
async fn startup_scan(
    client: &reqwest::Client,
    config: &Config,
    key: &KeyPair,
    sessions: &[LiveSession],
    shutdown: impl std::future::Future<Output = ()>,
) -> Option<ScanReport> {
    let base = config.base.to_string_lossy().to_string();
    let live = live_summaries(sessions);
    retry_with_backoff(
        || scan_and_report(client, &config.hub, &config.name, key, &base, &live),
        config.heartbeat_interval,
        "startup scan",
        shutdown,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn run_heartbeat_loop(
    client: reqwest::Client,
    hub: String,
    mut request: HeartbeatRequest,
    key: KeyPair,
    events: tokio::sync::mpsc::Sender<HeartbeatEvent>,
    scan_done: ScanAck,
    interval_duration: Duration,
    log_dir: std::path::PathBuf,
) {
    // The epoch a scan was dispatched for but not answered yet. While it is
    // set no second scan is queued, and a failed scan clears it so the next
    // heartbeat retries the same epoch.
    let mut pending_scan: Option<u64> = None;
    let mut interval = tokio::time::interval(interval_duration);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut backoff = interval_duration;
    let mut had_failure = false;
    let mut upgrade_requested = false;
    loop {
        // The first tick is immediate, so the node reports in right after
        // joining; later ticks wait one period each.
        interval.tick().await;
        while let Some(outcome) = scan_done.take() {
            if outcome.ok {
                request.last_scan_epoch = request.last_scan_epoch.max(outcome.epoch);
            }
            pending_scan = None;
        }
        if scan_done.take_upgrade_failed() {
            upgrade_requested = false;
        }
        request.log_tail = logging::read_tail(&log_dir, logging::MAX_LOG_TAIL_BYTES);
        let url = format!("{hub}{NODE_HEARTBEAT_PATH}");
        // The error is flattened to a string right away: a boxed error is not
        // Send, and this loop runs as a spawned task.
        let outcome = post_signed_json(&client, &url, &request, &key)
            .await
            .map_err(|error| format!("heartbeat request failed: {}", error_chain(&*error)));
        let response: HeartbeatResponse = match outcome {
            Ok(response) => {
                if had_failure {
                    tracing::info!("heartbeat recovered");
                    had_failure = false;
                }
                backoff = interval_duration;
                response
            }
            Err(reason) => {
                // One failed heartbeat must not end the node: the Hub may be
                // restarting while agents keep running here.
                had_failure = true;
                let retry_in = jittered_backoff(backoff);
                tracing::warn!(%reason, retry_in = ?retry_in, "heartbeat failed; retrying");
                tokio::time::sleep(retry_in).await;
                backoff = (backoff * 2).min(MAX_HEARTBEAT_BACKOFF);
                continue;
            }
        };
        if pending_scan.is_none() && response.scan_epoch > request.last_scan_epoch {
            // The epoch is acknowledged only after the scan succeeds: a
            // failed scan must be retried on the next heartbeat instead of
            // waiting for the Hub to bump the epoch again.
            pending_scan = Some(response.scan_epoch);
            if events
                .send(HeartbeatEvent::Scan(response.scan_epoch))
                .await
                .is_err()
            {
                return;
            }
        }
        if !upgrade_requested && upgrade::is_newer(upgrade::NODE_VERSION, &response.hub_version) {
            upgrade_requested = true;
            let version = response.hub_version.clone();
            tracing::info!(hub_version = %version, node_version = %upgrade::NODE_VERSION, "Hub version differs; scheduling node self-upgrade");
            if events.send(HeartbeatEvent::Upgrade(version)).await.is_err() {
                return;
            }
        }
        for command in response.commands {
            if events.send(HeartbeatEvent::Command(command)).await.is_err() {
                return;
            }
        }
    }
}

pub struct ScanReport {
    pub probes: Vec<AgentProbe>,
    pub sessions: Vec<SessionSummary>,
    pub errors: Vec<String>,
}

pub async fn scan_and_report(
    client: &reqwest::Client,
    hub: &str,
    node: &str,
    key: &KeyPair,
    cwd: &str,
    live: &[SessionSummary],
) -> Result<ScanReport, Box<dyn std::error::Error>> {
    scan_and_report_in(client, hub, node, key, cwd, live, &search_dirs()).await
}

async fn scan_and_report_in(
    client: &reqwest::Client,
    hub: &str,
    node: &str,
    key: &KeyPair,
    cwd: &str,
    live: &[SessionSummary],
    dirs: &[PathBuf],
) -> Result<ScanReport, Box<dyn std::error::Error>> {
    let registry = Registry::fetch(client, hub, key).await?;
    let entries = dedupe_entries_by_bin(registry.entries, &registry.manual_bins);
    let mut report = ScanReport {
        probes: Vec::new(),
        sessions: Vec::new(),
        errors: Vec::new(),
    };
    for entry in &entries {
        if let Some(probe) = scan_launcher_probe(entry, &registry.manual_bins, node, dirs) {
            // Scanning must not spawn npx / uvx: that would install the
            // package on the node during discovery. Only the launcher's
            // presence is checked; the user starts it explicitly later.
            report.probes.push(probe);
            continue;
        }
        let launch = launch_for_entry_in(entry, &registry.manual_bins, dirs);
        let bin = launch.as_ref().map(|launch| launch.bin.clone());
        let args = launch
            .map(|launch| launch.args)
            .unwrap_or_else(|| entry.fd_args.clone());
        let id = entry.id.clone();
        let entry = entry.clone();
        let node = node.to_string();
        // Probing spawns a process and waits on its handshake, so it must not
        // run on the runtime thread that also drives heartbeats.
        let cwd = cwd.to_string();
        let scan = tokio::task::spawn_blocking(move || {
            acp_client::scan_entry(bin.as_deref(), &args, &entry, &node, &cwd)
        })
        .await?;
        report.probes.push(scan.probe);
        report.sessions.extend(scan.sessions);
        report
            .errors
            .extend(scan.error.map(|error| format!("{id}: {error}")));
    }
    post_signed(
        client,
        &format!("{hub}{NODE_AGENTS_PATH}"),
        &AgentReportRequest {
            node_name: node.to_string(),
            agents: report.probes.clone(),
        },
        key,
    )
    .await
    .map_err(|error| format!("agent report failed: {error}"))?;
    report.sessions = merged_sessions(&report.sessions, live);
    report_sessions(client, hub, node, key, &report.sessions)
        .await
        .map_err(|error| format!("session report failed: {error}"))?;
    Ok(report)
}

/// POSTs the session list the Hub shows for this node. Both the scan and the
/// post-command refresh use it, so the request shape has one definition.
async fn report_sessions(
    client: &reqwest::Client,
    hub: &str,
    node: &str,
    key: &KeyPair,
    sessions: &[SessionSummary],
) -> Result<(), Box<dyn std::error::Error>> {
    post_signed(
        client,
        &format!("{hub}{NODE_SESSIONS_PATH}"),
        &SessionReportRequest {
            node_name: node.to_string(),
            sessions: sessions.to_vec(),
        },
        key,
    )
    .await
}

fn log_scan_errors(report: &ScanReport) {
    for error in &report.errors {
        tracing::warn!(error = %format!("agent scan failed: {error}"), "scan failed");
    }
}

/// Turn an agent-level RPC error into a failed command. The process is then
/// dropped by the caller, so a failed handshake never leaves a zombie agent.
pub(crate) fn session_reply(
    method: &str,
    response: acp_client::RpcResponse,
) -> Result<acp_client::RpcResponse, Box<dyn std::error::Error>> {
    if let Some(error) = &response.error {
        return Err(format!("{method} failed: {}", error.message).into());
    }
    Ok(response)
}

/// Ends the heartbeat task on shutdown and turns a lost report into the exit
/// error the Hub needs to see.
fn stop_background(
    heartbeat: &tokio::task::JoinHandle<()>,
    tunnel: &tokio::task::JoinHandle<()>,
    report_failed: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    heartbeat.abort();
    tunnel.abort();
    if report_failed {
        Err(Box::new(ReportFailure::new()))
    } else {
        Ok(())
    }
}

/// Returned by `run` after the executable on disk was replaced: `main`
/// re-execs the new binary in place so a service manager keeps the same PID.
#[derive(Debug)]
pub struct RestartRequired(pub PathBuf);

impl std::fmt::Display for RestartRequired {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "restart required after upgrading {}",
            self.0.display()
        )
    }
}

impl std::error::Error for RestartRequired {}

/// Reports the node lost on the way out: the Hub only moves a command out of
/// delivered when it sees a result, so the exit status must say one was lost.
#[derive(Debug)]
pub struct ReportFailure(String);

impl ReportFailure {
    fn new() -> Self {
        Self("a command or session report never reached the Hub".to_string())
    }
}

impl std::fmt::Display for ReportFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for ReportFailure {}

pub async fn run(
    config: Config,
    shutdown: impl std::future::Future<Output = ()>,
) -> Result<(), Box<dyn std::error::Error>> {
    let key = load_or_create_key(&config.base)?;
    upgrade::cleanup_leftovers(&config.bin_path);
    let client = hub_client(HUB_CONNECT_TIMEOUT, HUB_READ_TIMEOUT, HUB_REQUEST_TIMEOUT)?;
    let mut shutdown = std::pin::pin!(shutdown);
    let Some(()) = join_hub(&client, &config, &key, &mut shutdown).await else {
        return Ok(());
    };
    // The resumed process must stay in `sessions`, otherwise dropping it here
    // kills the agent session the user asked to resume. A bad resume bin is
    // reported and skipped instead of ending the node: session commands treat
    // a failed start the same way, and the node is still useful without it.
    let mut sessions: Vec<LiveSession> = Vec::new();
    if let (Some(session_id), Some(bin)) = (&config.resume_session, &config.resume_bin) {
        let resumed = acp_client::AcpProcess::start(bin).and_then(|mut process| {
            session_reply(
                SESSION_RESUME,
                process.session_resume(session_id, &config.work_dir.to_string_lossy(), None)?,
            )?;
            Ok(process)
        });
        match resumed {
            Ok(process) => sessions.push(LiveSession {
                summary: session_summary(
                    session_id,
                    session_id,
                    &config.work_dir.to_string_lossy(),
                    &config,
                    None,
                ),
                process,
                chat_id: String::new(),
                base_commit: String::new(),
                work_branch: String::new(),
                models: Vec::new(),
                model_option_id: None,
            }),
            Err(error) => tracing::warn!(%error, "resume failed; continuing without it"),
        }
    }
    reap_sessions(&mut sessions);
    // The Hub may not answer the first report yet, so the startup scan keeps
    // retrying instead of ending the node, exactly like a later scan.
    let Some(report) = startup_scan(&client, &config, &key, &sessions, &mut shutdown).await else {
        return Ok(());
    };
    log_scan_errors(&report);
    let mut scanned_sessions = report.sessions;
    let decisions: DecisionTable = Arc::new(Mutex::new(std::collections::HashMap::new()));

    let (scan_sender, mut scan_receiver) = tokio::sync::mpsc::channel::<HeartbeatEvent>(4);
    let scan_done = ScanAck::default();
    // The heartbeat runs as its own task so a long registry scan in this loop
    // cannot stop it from reporting the node as online.
    let heartbeat = tokio::spawn(run_heartbeat_loop(
        client.clone(),
        config.hub.clone(),
        HeartbeatRequest {
            node_name: config.name.clone(),
            last_scan_epoch: 0,
            tags: config.tags.clone(),
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            hostname: local_hostname(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            log_tail: String::new(),
        },
        key.clone(),
        scan_sender,
        scan_done.clone(),
        config.heartbeat_interval,
        logging::log_dir(&config.base),
    ));
    let tunnel = tokio::spawn(workbench::run_tunnel_loop(config.hub.clone(), key.clone()));
    let mut report_failed = false;
    loop {
        tokio::select! {
            () = &mut shutdown => {
                return stop_background(&heartbeat, &tunnel, report_failed);
            }
            Some(event) = scan_receiver.recv() => match event {
                HeartbeatEvent::Scan(epoch) => {
                    // A scan can run for seconds. A shutdown during it must
                    // not wait for the slow agent to answer.
                    let base = config.base.to_string_lossy().to_string();
                    let live = live_summaries(&sessions);
                    let scan = tokio::select! {
                        () = &mut shutdown => {
                            return stop_background(&heartbeat, &tunnel, report_failed);
                        }
                        outcome = scan_and_report(&client, &config.hub, &config.name, &key, &base, &live) => outcome,
                    };
                    let outcome = match scan {
                        Ok(report) => {
                            log_scan_errors(&report);
                            scanned_sessions = report.sessions;
                            ScanOutcome { epoch, ok: true }
                        }
                        // A failed scan keeps the node alive: the heartbeat
                        // retries the same epoch on its next tick.
                        Err(error) => {
                            tracing::warn!(error = %format!("agent scan and report failed: {error}"), "registry scan failed; retrying");
                            ScanOutcome { epoch, ok: false }
                        }
                    };
                    scan_done.record(outcome);
                }
                HeartbeatEvent::Upgrade(version) => {
                    tracing::info!(%version, "upgrading fdnode from the Hub");
                    match upgrade::self_upgrade(&client, &config.hub, &config.bin_path).await {
                        Ok(()) => {
                            tracing::info!(%version, "fdnode upgraded; restarting");
                            // Live agents belong to the old binary; drop them
                            // now that the replacement succeeded.
                            sessions.clear();
                            heartbeat.abort();
                            return Err(Box::new(RestartRequired(config.bin_path.clone())));
                        }
                        Err(error) => {
                            tracing::warn!(%error, "node self-upgrade failed; continuing on the current version");
                            scan_done.record_upgrade_failed();
                        }
                    }
                }
                HeartbeatEvent::Command(command) => {
                    reap_sessions(&mut sessions);
                    let session_command = matches!(
                        command.kind.as_str(),
                        COMMAND_START_SESSION
                            | COMMAND_RESUME_SESSION
                            | COMMAND_SWITCH_MODEL
                            | COMMAND_SWITCH_AGENT
                    );
                    let outcome =
                        execute_command(&command, &config, &client, &key, &mut sessions, &decisions).await;
                    if outcome.ok {
                        tracing::info!(
                            node = %config.name,
                            command = command.id,
                            kind = %command.kind,
                            "command completed"
                        );
                    } else {
                        tracing::warn!(
                            node = %config.name,
                            command = command.id,
                            kind = %command.kind,
                            detail = %outcome.detail,
                            "command failed"
                        );
                    }
                    let result = CommandResultRequest {
                        node_name: config.name.clone(),
                        results: vec![CommandResult {
                            id: command.id,
                            ok: outcome.ok,
                            detail: outcome.detail.clone(),
                            fd_agent_session_id: outcome.fd_agent_session_id.clone(),
                            fd_work_dir: outcome.fd_work_dir.clone(),
                            fd_base_commit: outcome.fd_base_commit.clone(),
                            fd_work_branch: outcome.fd_work_branch.clone(),
                        }],
                    };
                    if let Err(error) = post_signed(
                        &client,
                        &format!("{}{NODE_COMMANDS_PATH}", config.hub),
                        &result,
                        &key,
                    )
                    .await
                    {
                        // The Hub only tracks the commands it saw a result
                        // for, so a lost result must be visible in the exit
                        // status instead of leaving the command delivered.
                        tracing::warn!(%error, "command report failed; continuing");
                        report_failed = true;
                    }
                    if outcome.events_failed {
                        report_failed = true;
                    }
                    if outcome.ok && session_command {
                        // The Hub's session list is a projection of these
                        // reports; without this the started session stays
                        // invisible until the next scan.
                        let merged = merged_sessions(&scanned_sessions, &live_summaries(&sessions));
                        if let Err(error) =
                            report_sessions(&client, &config.hub, &config.name, &key, &merged).await
                        {
                            tracing::warn!(%error, "session report failed; continuing");
                            report_failed = true;
                        }
                    }
                }
            }
        }
    }
}

fn wants_version<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<std::ffi::OsStr>,
{
    args.into_iter().any(|arg| {
        let arg = arg.as_ref();
        arg == std::ffi::OsStr::new("--version") || arg == std::ffi::OsStr::new("-V")
    })
}

fn version_text() -> String {
    format!(
        "fdnode {}\ncommit: {}\ntarget: {}\nbuilt: {}",
        env!("CARGO_PKG_VERSION"),
        env!("FD_BUILD_COMMIT"),
        env!("FD_BUILD_TARGET"),
        format_build_epoch(env!("FD_BUILD_EPOCH")),
    )
}

fn format_build_epoch(epoch: &str) -> String {
    epoch
        .parse::<i64>()
        .ok()
        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds, 0))
        .map(|time| time.to_rfc3339())
        .unwrap_or_else(|| epoch.to_string())
}

fn decode_hostname(result: libc::c_int, buffer: &[u8]) -> String {
    if result != 0 {
        return "unknown".to_string();
    }
    let end = buffer
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(buffer.len());
    String::from_utf8_lossy(buffer.get(..end).unwrap_or(buffer)).to_string()
}

fn local_hostname() -> String {
    let mut buffer = [0u8; 256];
    // SAFETY: buffer is valid for writes of its full length and libc does not
    // retain the pointer after the call.
    let result = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) };
    decode_hostname(result, &buffer)
}

#[tokio::main]
#[cfg(not(test))]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if wants_version(std::env::args_os().skip(1)) {
        println!("{}", version_text());
        return Ok(());
    }
    let config = Config::from_env()?;
    let _log = logging::init("node", &config.base)?;
    let result = run(config, async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::error!(%error, "failed to listen for shutdown signal");
        }
    })
    .await;
    match result {
        Err(error) => {
            if let Some(restart) = error.downcast_ref::<RestartRequired>() {
                restart_process(&restart.0)?;
                return Ok(());
            }
            Err(error)
        }
        Ok(()) => Ok(()),
    }
}

#[cfg(not(test))]
fn restart_process(binary: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let error = std::process::Command::new(binary).args(args).exec();
        Err(format!("failed to restart {}: {error}", binary.display()).into())
    }
    #[cfg(windows)]
    {
        std::process::Command::new(binary).args(args).spawn()?;
        Ok(())
    }
}

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
