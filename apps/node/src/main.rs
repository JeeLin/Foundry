mod acp_client;

use acp::{AgentProbe, RegistryEntry, SessionSummary};
use identity::KeyPair;
use protocol::{
    AgentReportRequest, CommandResult, CommandResultRequest, HeartbeatRequest, HeartbeatResponse,
    JoinRequest, NodeCommand, SessionReportRequest, COMMAND_CONFIG_SYNC, COMMAND_RESUME_SESSION,
    COMMAND_START_SESSION, NODE_KEY_HEADER, NODE_SIGNATURE_HEADER,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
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

/// Payload of the session commands: the Hub names the session and the agent,
/// the node resolves the binary and runs ACP there.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SessionCommand {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub agent: String,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub hub: String,
    pub token: String,
    pub name: String,
    pub base: PathBuf,
    pub resume_session: Option<String>,
    pub resume_bin: Option<PathBuf>,
    pub heartbeat_interval: Duration,
}

impl Config {
    pub fn from_env() -> Result<Self, Box<dyn std::error::Error>> {
        let hub = parse_hub_url(
            &std::env::var("FDHUB_URL").unwrap_or_else(|_| "http://127.0.0.1:8080".to_string()),
        );
        let token = std::env::var("FDJOIN_TOKEN").unwrap_or_default();
        if token.is_empty() {
            return Err("FDJOIN_TOKEN is required".into());
        }
        let name = std::env::var("FDNODE_NAME").unwrap_or_else(|_| "fdnode".to_string());
        let base = PathBuf::from(
            std::env::var("FDNODE_DATA_DIR").unwrap_or_else(|_| "data/node".to_string()),
        );
        Ok(Self {
            hub,
            token,
            name,
            base,
            resume_session: std::env::var("FDRESUME_SESSION").ok(),
            resume_bin: std::env::var("FDRESUME_BIN").ok().map(PathBuf::from),
            heartbeat_interval: heartbeat_interval(),
        })
    }
}

pub fn identity_key_path(base: &Path) -> PathBuf {
    base.join("node.key")
}

pub fn load_or_create_key(base: &Path) -> Result<KeyPair, Box<dyn std::error::Error>> {
    let path = identity_key_path(base);
    if path.is_file() {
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
    let status = response.status();
    let text = body_or_placeholder(response).await;
    if !status.is_success() {
        return Err(format!("POST {url} failed: {status} {text}").into());
    }
    Ok(text)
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

pub fn parse_hub_url(hub: &str) -> String {
    hub.trim_end_matches('/').to_string()
}

/// Path and query of an absolute URL: exactly what the Hub sees as the
/// request target, and what the signature has to cover.
fn request_target(url: &str) -> String {
    let after_scheme = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    match after_scheme.find('/') {
        Some(index) => after_scheme[index..].to_string(),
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
    let status = response.status();
    let text = body_or_placeholder(response).await;
    if !status.is_success() {
        return Err(format!("GET {path} failed: {status} {text}").into());
    }
    Ok(serde_json::from_str(&text)?)
}

pub async fn fetch_json<T: serde::de::DeserializeOwned>(
    client: &reqwest::Client,
    url: &str,
) -> Result<T, Box<dyn std::error::Error>> {
    let response = client.get(url).send().await?;
    let status = response.status();
    let text = body_or_placeholder(response).await;
    if !status.is_success() {
        return Err(format!("GET {url} failed: {status} {text}").into());
    }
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
        });
    }
    entries
}

pub async fn registry_entries(
    client: &reqwest::Client,
    hub: &str,
    manual_bins: &[String],
    key: &KeyPair,
) -> Result<Vec<RegistryEntry>, Box<dyn std::error::Error>> {
    let entries = get_signed::<Vec<RegistryEntry>>(client, hub, "/api/nodes/registry", key).await?;
    Ok(merge_registry(entries, manual_bins))
}

pub fn bin_for_entry<'a>(entry: &'a RegistryEntry, manual_bins: &'a [String]) -> Option<&'a str> {
    if Path::new(&entry.distribution).is_file() {
        return Some(entry.distribution.as_str());
    }
    manual_bins
        .iter()
        .find(|bin| {
            Path::new(bin).file_name().and_then(|name| name.to_str()) == Some(entry.id.as_str())
        })
        .map(|bin| bin.as_str())
}

pub fn heartbeat_interval() -> Duration {
    Duration::from_secs(10)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeartbeatEvent {
    Scan(u64),
    Command(NodeCommand),
}

pub async fn run_heartbeat_loop(
    client: reqwest::Client,
    hub: String,
    mut request: HeartbeatRequest,
    key: KeyPair,
    events: tokio::sync::mpsc::Sender<HeartbeatEvent>,
    interval_duration: Duration,
) {
    let mut interval = tokio::time::interval(interval_duration);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // `interval` ticks immediately; the first heartbeat was already sent by
    // the caller, so wait one period before the next one.
    interval.tick().await;
    let mut backoff = interval_duration;
    loop {
        interval.tick().await;
        let url = format!("{hub}/api/nodes/heartbeat");
        // The error is flattened to a string right away: a boxed error is not
        // Send, and this loop runs as a spawned task.
        let outcome = post_signed_json(&client, &url, &request, &key)
            .await
            .map_err(|error| error.to_string());
        let response: HeartbeatResponse = match outcome {
            Ok(response) => {
                backoff = interval_duration;
                response
            }
            Err(reason) => {
                // One failed heartbeat must not end the node: the Hub may be
                // restarting while agents keep running here.
                tracing::warn!(%reason, retry_in = ?backoff, "heartbeat failed; retrying");
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(MAX_HEARTBEAT_BACKOFF);
                continue;
            }
        };
        if response.scan_epoch > request.last_scan_epoch {
            request.last_scan_epoch = response.scan_epoch;
            if events
                .send(HeartbeatEvent::Scan(response.scan_epoch))
                .await
                .is_err()
            {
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
) -> Result<ScanReport, Box<dyn std::error::Error>> {
    let manual_bins: Vec<String> = get_signed(client, hub, "/api/nodes/registry/bins", key).await?;
    let entries = registry_entries(client, hub, &manual_bins, key).await?;
    let mut report = ScanReport {
        probes: Vec::new(),
        sessions: Vec::new(),
        errors: Vec::new(),
    };
    for entry in &entries {
        let bin = bin_for_entry(entry, &manual_bins).map(PathBuf::from);
        let id = entry.id.clone();
        let entry = entry.clone();
        let node = node.to_string();
        // Probing spawns a process and waits on its handshake, so it must not
        // run on the runtime thread that also drives heartbeats.
        let scan = tokio::task::spawn_blocking(move || {
            acp_client::scan_entry(bin.as_deref(), &entry, &node)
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
        &format!("{hub}/api/nodes/agents"),
        &AgentReportRequest {
            node_name: node.to_string(),
            agents: report.probes.clone(),
        },
        key,
    )
    .await?;
    post_signed(
        client,
        &format!("{hub}/api/nodes/sessions"),
        &SessionReportRequest {
            node_name: node.to_string(),
            sessions: report.sessions.clone(),
        },
        key,
    )
    .await?;
    Ok(report)
}

fn log_scan_errors(report: &ScanReport) {
    for error in &report.errors {
        tracing::warn!(%error, "scan failed");
    }
}

/// Write the environment configuration delivered by the Hub next to the node
/// data, so agents started here read exactly what the Hub shows.
fn sync_config(payload: &str, base: &Path) -> Result<String, Box<dyn std::error::Error>> {
    let value: serde_json::Value = serde_json::from_str(payload)?;
    let environment = value
        .get("environment")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    std::fs::create_dir_all(base)?;
    let path = base.join("agent-config.json");
    let contents = serde_json::to_vec_pretty(&value)?;
    write_private(&path, &contents)?;
    Ok(format!("已写入 {}（{environment}）", path.display()))
}

/// The delivered configuration can contain provider credentials, so the file
/// is owner-only. The mode is re-applied because `create` ignores it when the
/// file already exists from an earlier sync; it is applied before any content
/// is written or truncated, so a failed sync never leaves a readable secret.
fn write_private(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    file.set_len(0)?;
    file.write_all(contents)?;
    Ok(())
}

async fn agent_bin(
    client: &reqwest::Client,
    hub: &str,
    agent: &str,
    key: &KeyPair,
) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let manual_bins: Vec<String> = get_signed(client, hub, "/api/nodes/registry/bins", key).await?;
    let entries = registry_entries(client, hub, &manual_bins, key).await?;
    let entry = if agent.is_empty() || agent == "自动选择" {
        entries
            .iter()
            .find(|entry| bin_for_entry(entry, &manual_bins).is_some())
    } else {
        entries
            .iter()
            .find(|entry| entry.id == agent || entry.name == agent)
    };
    let entry = entry.ok_or_else(|| format!("agent {agent} not found"))?;
    let bin = bin_for_entry(entry, &manual_bins)
        .ok_or_else(|| format!("agent {} has no binary", entry.id))?;
    Ok(PathBuf::from(bin))
}

async fn start_session(
    payload: &str,
    config: &Config,
    client: &reqwest::Client,
    key: &KeyPair,
    sessions: &mut Vec<acp_client::AcpProcess>,
) -> Result<String, Box<dyn std::error::Error>> {
    let request: SessionCommand = serde_json::from_str(payload)?;
    let bin = agent_bin(client, &config.hub, &request.agent, key).await?;
    let mut process = acp_client::AcpProcess::start(&bin)?;
    let response = process.session_new(&config.base.to_string_lossy())?;
    if let Some(error) = response.error {
        return Err(format!("session/new failed: {}", error.message).into());
    }
    let agent_session = response
        .result
        .as_ref()
        .and_then(|result| result.get("sessionId"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    sessions.push(process);
    Ok(format!("会话 {} 已启动：{agent_session}", request.title))
}

async fn resume_command(
    payload: &str,
    config: &Config,
    client: &reqwest::Client,
    key: &KeyPair,
    sessions: &mut Vec<acp_client::AcpProcess>,
) -> Result<String, Box<dyn std::error::Error>> {
    let request: SessionCommand = serde_json::from_str(payload)?;
    let bin = agent_bin(client, &config.hub, &request.agent, key).await?;
    let mut process = acp_client::AcpProcess::start(&bin)?;
    let response = process.session_resume(&request.session_id)?;
    if let Some(error) = response.error {
        return Err(format!("session/resume failed: {}", error.message).into());
    }
    sessions.push(process);
    Ok(format!("会话 {} 已恢复", request.session_id))
}

/// Execute one Hub command on this node. A failure is reported back rather
/// than aborting the node: the Hub shows what went wrong to the user.
pub async fn execute_command(
    command: &NodeCommand,
    config: &Config,
    client: &reqwest::Client,
    key: &KeyPair,
    sessions: &mut Vec<acp_client::AcpProcess>,
) -> (bool, String) {
    let outcome = match command.kind.as_str() {
        COMMAND_CONFIG_SYNC => sync_config(&command.payload, &config.base),
        COMMAND_START_SESSION => {
            start_session(&command.payload, config, client, key, sessions).await
        }
        COMMAND_RESUME_SESSION => {
            resume_command(&command.payload, config, client, key, sessions).await
        }
        other => Err(format!("unknown command: {other}").into()),
    };
    match outcome {
        Ok(detail) => (true, detail),
        Err(error) => (false, error.to_string()),
    }
}

/// Agent processes can exit on their own and the Hub only tracks sessions, so
/// exited ones are dropped here: Drop reaps the child and frees its queues.
fn reap_sessions(sessions: &mut Vec<acp_client::AcpProcess>) {
    sessions.retain_mut(|session| !session.has_exited());
}

pub async fn run(
    config: Config,
    shutdown: impl std::future::Future<Output = ()>,
) -> Result<(), Box<dyn std::error::Error>> {
    let key = load_or_create_key(&config.base)?;
    let client = hub_client(HUB_CONNECT_TIMEOUT, HUB_READ_TIMEOUT, HUB_REQUEST_TIMEOUT)?;
    post_signed(
        &client,
        &format!("{}/api/nodes/join", config.hub),
        &JoinRequest {
            token: config.token.clone(),
            node_name: config.name.clone(),
        },
        &key,
    )
    .await?;
    tracing::info!(node = %config.name, hub = %config.hub, "node joined hub");
    // The resumed process must stay in `sessions`, otherwise dropping it here
    // kills the agent session the user asked to resume.
    let mut sessions: Vec<acp_client::AcpProcess> = Vec::new();
    if let (Some(session_id), Some(bin)) = (&config.resume_session, &config.resume_bin) {
        let mut process = acp_client::AcpProcess::start(bin)?;
        let response = process.session_resume(session_id)?;
        if let Some(error) = response.error {
            return Err(format!("session/resume failed: {}", error.message).into());
        }
        sessions.push(process);
    }
    reap_sessions(&mut sessions);
    log_scan_errors(&scan_and_report(&client, &config.hub, &config.name, &key).await?);

    let (scan_sender, mut scan_receiver) = tokio::sync::mpsc::channel::<HeartbeatEvent>(4);
    // The heartbeat runs as its own task so a long registry scan in this loop
    // cannot stop it from reporting the node as online.
    let heartbeat = tokio::spawn(run_heartbeat_loop(
        client.clone(),
        config.hub.clone(),
        HeartbeatRequest {
            node_name: config.name.clone(),
            last_scan_epoch: 0,
        },
        key.clone(),
        scan_sender,
        config.heartbeat_interval,
    ));
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            () = &mut shutdown => {
                heartbeat.abort();
                return Ok(());
            }
            Some(event) = scan_receiver.recv() => match event {
                HeartbeatEvent::Scan(_epoch) => {
                    match scan_and_report(&client, &config.hub, &config.name, &key).await {
                        Ok(report) => log_scan_errors(&report),
                        Err(error) => return Err(error),
                    }
                }
                HeartbeatEvent::Command(command) => {
                    reap_sessions(&mut sessions);
                    let (ok, detail) =
                        execute_command(&command, &config, &client, &key, &mut sessions).await;
                    post_signed(
                        &client,
                        &format!("{}/api/nodes/commands", config.hub),
                        &CommandResultRequest {
                            node_name: config.name.clone(),
                            results: vec![CommandResult { id: command.id, ok, detail }],
                        },
                        &key,
                    )
                    .await?;
                }
            }
        }
    }
}

#[tokio::main]
#[cfg(not(test))]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::from_env()?;
    let _log = logging::init("node", &config.base)?;
    run(config, async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::error!(%error, "failed to listen for shutdown signal");
        }
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    static SCRIPT_ID: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn parse_hub_url_removes_trailing_slash() {
        assert_eq!(parse_hub_url("http://hub:8080/"), "http://hub:8080");
    }

    #[test]
    fn request_target_is_the_path_and_query() {
        assert_eq!(
            request_target("http://hub:8080/api/nodes/join?retry=1"),
            "/api/nodes/join?retry=1"
        );
        assert_eq!(request_target("http://hub:8080"), "/");
    }

    #[test]
    fn merge_registry_adds_manual_bins_without_duplicate_ids() {
        let entry = RegistryEntry {
            id: "amp".to_string(),
            name: "Amp".to_string(),
            version: "1".to_string(),
            description: String::new(),
            repository: String::new(),
            license: String::new(),
            icon: String::new(),
            distribution: "binary".to_string(),
            auth_methods: Vec::new(),
        };
        let merged = merge_registry(
            vec![entry],
            &[
                "/usr/local/bin/amp".to_string(),
                "/usr/local/bin/other".to_string(),
            ],
        );
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].id, "amp");
        assert_eq!(merged[1].id, "other");
        assert_eq!(merged[1].distribution, "/usr/local/bin/other");

        let root = merge_registry(Vec::new(), &["/".to_string()]);
        assert_eq!(root[0].id, "/");
    }

    #[test]
    fn key_file_is_created_private_and_reloaded() {
        let dir = std::env::temp_dir().join(format!("foundry-node-key-{}", std::process::id()));
        let cleared = std::fs::remove_dir_all(&dir).is_ok();
        assert!(
            cleared || !dir.exists(),
            "stale key dir could not be cleared"
        );
        let key = load_or_create_key(&dir).unwrap();
        let reloaded = load_or_create_key(&dir).unwrap();
        assert_eq!(key.fingerprint(), reloaded.fingerprint());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(identity_key_path(&dir))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        std::fs::write(identity_key_path(&dir), b"not-hex").unwrap();
        assert!(load_or_create_key(&dir).is_err());
        std::fs::write(identity_key_path(&dir), b"aabb").unwrap();
        assert!(load_or_create_key(&dir).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn key_creation_replaces_a_leftover_staging_file() {
        let dir = temp_dir("key-leftover");
        let staging = identity_key_path(&dir).with_extension(format!("tmp-{}", std::process::id()));
        std::fs::write(&staging, b"leftover").unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        let key = load_or_create_key(&dir).unwrap();
        let reloaded = load_or_create_key(&dir).unwrap();
        assert_eq!(key.fingerprint(), reloaded.fingerprint());
        assert!(!staging.exists(), "the leftover staging file was kept");
        assert_eq!(mode_of(&identity_key_path(&dir)), 0o600);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Runs the whole check in a child with a zero file-size limit: the write
    /// fails before the parent inspects the leftover file's mode.
    #[cfg(unix)]
    #[test]
    fn key_staging_is_owner_only_when_the_write_fails() {
        let limited_dir = std::env::var_os("FD_KEY_STAGING_LIMIT_DIR").map(PathBuf::from);
        let limited = limited_dir.is_some();
        let dir = limited_dir.unwrap_or_else(|| temp_dir("key-staging-limit"));
        let mut child = None;
        if !limited {
            child = Some(spawn_limited_test(
                "tests::key_staging_is_owner_only_when_the_write_fails",
                ("FD_KEY_STAGING_LIMIT_DIR", &dir),
            ));
        }
        let waited = child.map(|mut child| (child.wait().unwrap(), child.id()));
        let result = load_or_create_key(&dir);
        raise_file_size_limit();
        assert_eq!(result.is_err(), limited, "unexpected key write result");
        if let Some((status, pid)) = waited {
            assert!(status.success(), "the limited child failed: {status:?}");
            let staging = identity_key_path(&dir).with_extension(format!("tmp-{pid}"));
            assert_eq!(
                mode_of(&staging),
                0o600,
                "the staging key was readable by others"
            );
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn write_private_tightens_the_mode_before_writing() {
        use std::os::unix::fs::PermissionsExt;
        let limited_path = std::env::var_os("FD_WRITE_PRIVATE_LIMIT_FILE").map(PathBuf::from);
        let limited = limited_path.is_some();
        let child_path =
            limited_path.unwrap_or_else(|| temp_dir("write-private").join("secret.json"));
        let own_dir = temp_dir("write-private-own");
        let mut child = None;
        if !limited {
            // A stale config with loose permissions and old content.
            std::fs::write(&child_path, b"stale").unwrap();
            std::fs::set_permissions(&child_path, std::fs::Permissions::from_mode(0o644)).unwrap();
            child = Some(spawn_limited_test(
                "tests::write_private_tightens_the_mode_before_writing",
                ("FD_WRITE_PRIVATE_LIMIT_FILE", &child_path),
            ));
        }
        let waited = child.map(|mut child| child.wait().unwrap());
        // In the child this write runs under the zero limit on the stale file;
        // the parent writes a healthy file so both outcomes run.
        let target = if limited {
            child_path.clone()
        } else {
            own_dir.join("secret.json")
        };
        let result = write_private(&target, b"new secret contents");
        raise_file_size_limit();
        assert_eq!(result.is_err(), limited, "unexpected write result");
        std::fs::remove_dir_all(own_dir).unwrap();
        if let Some(status) = waited {
            assert!(status.success(), "the limited child failed: {status:?}");
            assert_eq!(
                mode_of(&child_path),
                0o600,
                "the old permissions survived a failed write"
            );
            std::fs::remove_dir_all(child_path.parent().unwrap()).unwrap();
        }
    }

    #[test]
    fn bin_for_entry_prefers_real_file_and_matches_manual_bins() {
        let dir = std::env::temp_dir().join(format!("foundry-bin-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let direct = dir.join("direct-bin");
        std::fs::write(&direct, b"").unwrap();
        let manual = dir.join("manual-bin");
        std::fs::write(&manual, b"").unwrap();
        let mut entry = RegistryEntry {
            id: "manual-bin".to_string(),
            name: "Manual".to_string(),
            version: String::new(),
            description: String::new(),
            repository: String::new(),
            license: String::new(),
            icon: String::new(),
            distribution: direct.to_string_lossy().to_string(),
            auth_methods: Vec::new(),
        };
        let manual_bins = vec![manual.to_string_lossy().to_string()];
        assert_eq!(
            bin_for_entry(&entry, &manual_bins),
            Some(direct.to_str().unwrap())
        );
        entry.distribution = "missing".to_string();
        assert_eq!(
            bin_for_entry(&entry, &manual_bins),
            Some(manual.to_str().unwrap())
        );
        entry.id = "unknown".to_string();
        assert_eq!(bin_for_entry(&entry, &manual_bins), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn heartbeat_loop_retries_after_hub_errors() {
        let (hub, calls) = stub_hub(|_| StubReply::error(500, "hub down")).await;
        let (scan, _scan_receiver) = tokio::sync::mpsc::channel(1);
        let task = tokio::spawn(run_heartbeat_loop(
            reqwest::Client::new(),
            hub,
            HeartbeatRequest {
                node_name: "n".to_string(),
                last_scan_epoch: 0,
            },
            KeyPair::from_bytes([1u8; 32]),
            scan,
            Duration::from_millis(10),
        ));
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while calls.lock().unwrap().len() < 3 && std::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(
            calls.lock().unwrap().len() >= 3,
            "the heartbeat did not retry after hub errors"
        );
        assert!(
            !task.is_finished(),
            "one hub error ended the heartbeat loop"
        );
        task.abort();
    }

    #[test]
    fn join_request_uses_expected_fields() {
        let request = JoinRequest {
            token: "t".into(),
            node_name: "n".into(),
        };
        let value = serde_json::to_value(request).unwrap();
        assert_eq!(value["node_name"], "n");
        assert_eq!(value["token"], "t");
    }

    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn config_requires_a_token_and_reads_overrides() {
        let _guard = ENV_LOCK.lock().unwrap();
        std::env::remove_var("FDJOIN_TOKEN");
        assert!(Config::from_env().is_err());
        std::env::set_var("FDJOIN_TOKEN", "join-token");
        std::env::set_var("FDHUB_URL", "http://hub:8080/");
        std::env::set_var("FDNODE_NAME", "devbox");
        std::env::set_var("FDNODE_DATA_DIR", "/tmp/fdnode-data");
        std::env::set_var("FDRESUME_SESSION", "s1");
        std::env::set_var("FDRESUME_BIN", "/bin/agent");
        let config = Config::from_env().unwrap();
        assert_eq!(config.hub, "http://hub:8080");
        assert_eq!(config.token, "join-token");
        assert_eq!(config.name, "devbox");
        assert_eq!(config.base, PathBuf::from("/tmp/fdnode-data"));
        assert_eq!(config.resume_session.as_deref(), Some("s1"));
        assert_eq!(config.resume_bin, Some(PathBuf::from("/bin/agent")));
        for key in [
            "FDHUB_URL",
            "FDNODE_NAME",
            "FDNODE_DATA_DIR",
            "FDRESUME_SESSION",
            "FDRESUME_BIN",
        ] {
            std::env::remove_var(key);
        }
        let config = Config::from_env().unwrap();
        assert_eq!(config.hub, "http://127.0.0.1:8080");
        assert_eq!(config.name, "fdnode");
        assert_eq!(config.base, PathBuf::from("data/node"));
        assert!(config.resume_session.is_none());
        assert!(config.resume_bin.is_none());
        for key in [
            "FDJOIN_TOKEN",
            "FDHUB_URL",
            "FDNODE_NAME",
            "FDNODE_DATA_DIR",
            "FDRESUME_SESSION",
            "FDRESUME_BIN",
        ] {
            std::env::remove_var(key);
        }
    }

    struct StubReply {
        status: u16,
        body: String,
        truncated: bool,
    }

    impl StubReply {
        fn ok(body: impl Into<String>) -> Self {
            Self {
                status: 200,
                body: body.into(),
                truncated: false,
            }
        }

        fn error(status: u16, body: impl Into<String>) -> Self {
            Self {
                status,
                body: body.into(),
                truncated: false,
            }
        }

        fn truncated() -> Self {
            Self {
                status: 500,
                body: "partial".to_string(),
                truncated: true,
            }
        }
    }

    type StubHandler = dyn Fn(&str) -> StubReply + Send + Sync;

    /// Minimal HTTP hub: one request per connection, `connection: close`, and
    /// a path-driven reply, so node network code can run without a real hub.
    async fn stub_hub(
        handler: impl Fn(&str) -> StubReply + Send + Sync + 'static,
    ) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let hub = format!("http://{}", listener.local_addr().unwrap());
        let calls = Arc::new(Mutex::new(Vec::new()));
        let handler: Arc<StubHandler> = Arc::new(handler);
        let listener_calls = calls.clone();
        tokio::spawn(async move {
            loop {
                let (socket, _) = listener.accept().await.unwrap();
                let handler = handler.clone();
                let calls = listener_calls.clone();
                tokio::spawn(async move { serve_http(socket, &*handler, &calls).await });
            }
        });
        (hub, calls)
    }

    async fn serve_http(
        mut socket: tokio::net::TcpStream,
        handler: &StubHandler,
        calls: &Mutex<Vec<String>>,
    ) {
        use tokio::io::AsyncWriteExt;
        let mut buffer = Vec::new();
        if !read_until(&mut socket, &mut buffer, |data| {
            data.windows(4).any(|window| window == b"\r\n\r\n")
        })
        .await
        {
            return;
        }
        let head_end = buffer
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .unwrap()
            + 4;
        let head = String::from_utf8_lossy(&buffer[..head_end]).to_string();
        let mut request_line = head.lines().next().unwrap_or_default().split_whitespace();
        let method = request_line.next().unwrap_or_default().to_string();
        let path = request_line.next().unwrap_or_default().to_string();
        let length = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())
                    .flatten()
            })
            .unwrap_or(0);
        read_until(&mut socket, &mut buffer, |data| {
            data.len() >= head_end + length
        })
        .await;
        calls.lock().unwrap().push(format!("{method} {path}"));
        let reply = handler(&path);
        let body = reply.body.as_bytes();
        let length = if reply.truncated {
            body.len() + 8
        } else {
            body.len()
        };
        let head = format!(
            "HTTP/1.1 {} X\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n",
            reply.status
        );
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(body).await.unwrap();
        socket.shutdown().await.unwrap();
    }

    async fn read_until(
        socket: &mut tokio::net::TcpStream,
        buffer: &mut Vec<u8>,
        done: impl Fn(&[u8]) -> bool,
    ) -> bool {
        use tokio::io::AsyncReadExt;
        let mut chunk = [0u8; 4096];
        while !done(buffer) {
            let read = socket.read(&mut chunk).await.unwrap_or(0);
            if read == 0 {
                return false;
            }
            buffer.extend_from_slice(&chunk[..read]);
        }
        true
    }

    fn temp_dir(name: &str) -> PathBuf {
        let id = SCRIPT_ID.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("foundry-node-{name}-{}-{id}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn node_script(body: &str) -> PathBuf {
        let path = temp_dir("script").join("agent.sh");
        std::fs::write(&path, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    }

    /// ACP agent that answers `initialize` and `session/resume`, and replies to
    /// `session/list` with `list_result`.
    fn agent_script(list_result: &str) -> PathBuf {
        node_script(&format!(
            r#"#!/bin/sh
while read line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"protocolVersion\":1}}}}" ;;
    *'"session/list"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{list_result}}}" ;;
    *'"session/new"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"sessionId\":\"new-s1\"}}}}" ;;
    *'"session/resume"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"sessionId\":\"s1\"}}}}" ;;
  esac
done
"#
        ))
    }

    fn agent_with_resume_error() -> PathBuf {
        node_script(
            r#"#!/bin/sh
while read line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/resume"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-1,\"message\":\"cannot resume\"}}" ;;
  esac
done
"#,
        )
    }

    fn registry_entry_json(id: &str, distribution: &str) -> serde_json::Value {
        serde_json::json!({
            "id": id,
            "name": id,
            "version": "1",
            "description": "",
            "repository": "",
            "license": "",
            "icon": "",
            "distribution": distribution,
            "authMethods": [],
        })
    }

    fn test_config(hub: &str, base: PathBuf) -> Config {
        Config {
            hub: hub.to_string(),
            token: "join".to_string(),
            name: "node-a".to_string(),
            base,
            resume_session: None,
            resume_bin: None,
            heartbeat_interval: Duration::from_millis(20),
        }
    }

    /// Re-runs one test of this binary in a child process whose file-size
    /// limit is zero, so the next file write fails. SIGXFSZ is ignored so the
    /// failed write is an ordinary error and the child can finish normally.
    #[cfg(unix)]
    fn spawn_limited_test(name: &str, env: (&str, &Path)) -> std::process::Child {
        let exe = std::env::current_exe().unwrap();
        std::process::Command::new("sh")
            .arg("-c")
            // Only the soft limit, so the child can lift it again before it
            // writes its coverage profile.
            .arg(format!(
                "trap '' XFSZ; ulimit -S -f 0; exec \"$0\" --exact {name}"
            ))
            .arg(exe)
            .env(env.0, env.1)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap()
    }

    /// Undoes the child's zero file-size limit so it can write its coverage
    /// profile. A no-op in the parent, whose limit is already at the maximum.
    #[cfg(unix)]
    fn raise_file_size_limit() {
        let mut current = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        if unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut current) } == 0
            && current.rlim_cur < current.rlim_max
        {
            let raised = libc::rlimit {
                rlim_cur: current.rlim_max,
                rlim_max: current.rlim_max,
            };
            assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &raised) }, 0);
        }
    }

    #[cfg(unix)]
    fn mode_of(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[tokio::test]
    async fn agent_bin_resolves_auto_and_reports_missing_binaries() {
        let key = KeyPair::from_bytes([1u8; 32]);
        let agent = node_script("#!/bin/sh\n");
        let (hub, _calls) = stub_hub({
            let agent = agent.to_string_lossy().to_string();
            move |path| match path {
                "/api/nodes/registry/bins" => StubReply::ok("[]"),
                "/api/nodes/registry" => StubReply::ok(
                    serde_json::json!([
                        registry_entry_json("amp", &agent),
                        registry_entry_json("nobin", ""),
                    ])
                    .to_string(),
                ),
                other => StubReply::error(404, format!("unexpected {other}")),
            }
        })
        .await;
        let client = reqwest::Client::new();
        assert_eq!(
            agent_bin(&client, &hub, "自动选择", &key).await.unwrap(),
            agent
        );
        assert_eq!(agent_bin(&client, &hub, "amp", &key).await.unwrap(), agent);
        let error = agent_bin(&client, &hub, "nobin", &key).await.unwrap_err();
        assert!(error.to_string().contains("has no binary"));
        let unknown = fetch_json::<serde_json::Value>(&client, &format!("{hub}/nope")).await;
        assert!(unknown.is_err());
    }

    #[tokio::test]
    async fn run_joins_scans_reports_and_stops_on_shutdown() {
        let agent = agent_script(r#"{"sessions":[]}"#);
        let list_error = agent_script(r#"{}"#);
        let base = temp_dir("run");
        let heartbeats = Arc::new(AtomicU64::new(0));
        let (hub, calls) = stub_hub({
            let agent = agent.to_string_lossy().to_string();
            let list_error = list_error.to_string_lossy().to_string();
            let heartbeats = heartbeats.clone();
            move |path| match path {
                "/api/nodes/join" => StubReply::ok("{}"),
                "/api/nodes/registry/bins" => StubReply::ok(serde_json::json!([agent]).to_string()),
                "/api/nodes/registry" => StubReply::ok(
                    serde_json::json!([
                        registry_entry_json("amp", &agent),
                        registry_entry_json("broken", &list_error),
                    ])
                    .to_string(),
                ),
                "/api/nodes/agents" | "/api/nodes/sessions" => StubReply::ok("{}"),
                "/api/nodes/heartbeat" => {
                    let epoch = if heartbeats.fetch_add(1, Ordering::Relaxed) < 2 {
                        1
                    } else {
                        2
                    };
                    StubReply::ok(format!("{{\"ok\":true,\"scan_epoch\":{epoch}}}"))
                }
                other => StubReply::error(404, format!("unexpected {other}")),
            }
        })
        .await;
        let config = Config {
            resume_session: Some("s1".to_string()),
            resume_bin: Some(agent),
            ..test_config(&hub, base)
        };
        let shutdown_calls = calls.clone();
        let shutdown = async move {
            loop {
                let scans = shutdown_calls
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|call| call.as_str() == "POST /api/nodes/agents")
                    .count();
                if scans >= 3 {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let result = tokio::time::timeout(Duration::from_secs(10), run(config, shutdown))
            .await
            .unwrap();
        assert!(result.is_ok(), "{:?}", result.err());
        let calls = calls.lock().unwrap().clone();
        assert!(calls.iter().any(|call| call == "POST /api/nodes/join"));
        assert!(calls.iter().any(|call| call == "POST /api/nodes/sessions"));
        let unknown =
            fetch_json::<serde_json::Value>(&reqwest::Client::new(), &format!("{hub}/nope")).await;
        assert!(unknown.is_err());
    }

    #[tokio::test]
    async fn heartbeats_continue_while_a_registry_scan_runs() {
        // The agent takes a second to answer the handshake, so the scan that
        // the first heartbeat triggers is long enough to observe.
        let slow_agent = node_script(
            r#"#!/bin/sh
sleep 1
while read line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/list"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessions\":[]}}" ;;
  esac
done
"#,
        );
        let heartbeats = Arc::new(AtomicU64::new(0));
        let heartbeats_during_scan = Arc::new(AtomicU64::new(u64::MAX));
        let (hub, _calls) = stub_hub({
            let slow_agent = slow_agent.to_string_lossy().to_string();
            let heartbeats = heartbeats.clone();
            let heartbeats_during_scan = heartbeats_during_scan.clone();
            let agents = Arc::new(AtomicU64::new(0));
            move |path| match path {
                "/api/nodes/join" => StubReply::ok("{}"),
                "/api/nodes/registry/bins" => StubReply::ok("[]"),
                "/api/nodes/registry" => StubReply::ok(
                    serde_json::json!([registry_entry_json("slow", &slow_agent)]).to_string(),
                ),
                "/api/nodes/agents" => {
                    if agents.fetch_add(1, Ordering::Relaxed) == 1 {
                        // Second report: the heartbeat-triggered scan is done.
                        heartbeats_during_scan
                            .store(heartbeats.load(Ordering::Relaxed), Ordering::Relaxed);
                    }
                    StubReply::ok("{}")
                }
                "/api/nodes/sessions" => StubReply::ok("{}"),
                "/api/nodes/heartbeat" => {
                    heartbeats.fetch_add(1, Ordering::Relaxed);
                    StubReply::ok("{\"ok\":true,\"scan_epoch\":1}")
                }
                other => StubReply::error(404, format!("unexpected {other}")),
            }
        })
        .await;
        let observed = heartbeats_during_scan.clone();
        let shutdown = async move {
            while observed.load(Ordering::Relaxed) == u64::MAX {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let result = tokio::time::timeout(
            Duration::from_secs(10),
            run(test_config(&hub, temp_dir("scan-offload")), shutdown),
        )
        .await
        .unwrap();
        assert!(result.is_ok(), "{:?}", result.err());
        let during = heartbeats_during_scan.load(Ordering::Relaxed);
        assert!(
            during >= 3,
            "only {during} heartbeats ran while the scan blocked the loop"
        );
        let unknown =
            fetch_json::<serde_json::Value>(&reqwest::Client::new(), &format!("{hub}/nope")).await;
        assert!(unknown.is_err());
    }

    /// The kernel closes the agent's pipe before the child becomes waitable,
    /// so exit checks poll instead of trusting a single try_wait.
    async fn wait_until_exited(process: &mut acp_client::AcpProcess, attempts: usize) -> bool {
        for _ in 0..attempts {
            if process.has_exited() {
                return true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        process.has_exited()
    }

    #[tokio::test]
    async fn exited_agent_sessions_are_reaped() {
        let exited = node_script("#!/bin/sh\nexit 0\n");
        let alive = node_script("#!/bin/sh\nsleep 30\n");
        let mut sessions = vec![
            acp_client::AcpProcess::start(&exited).unwrap(),
            acp_client::AcpProcess::start(&alive).unwrap(),
        ];
        // The request fails only once the agent's output closes, which means
        // the process has exited.
        assert!(sessions[0].session_list().is_err());
        assert!(
            wait_until_exited(&mut sessions[0], 100).await,
            "the agent should have exited"
        );
        assert!(
            !wait_until_exited(&mut sessions[1], 2).await,
            "the live agent should be kept"
        );
        reap_sessions(&mut sessions);
        assert_eq!(sessions.len(), 1, "the exited agent was kept");
        assert!(!sessions[0].has_exited());
    }

    #[tokio::test]
    async fn run_executes_hub_commands() {
        let agent = agent_script(r#"{\"sessions\":[]}"#);
        let base = temp_dir("commands");
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("agent-config.json"), b"{}").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                base.join("agent-config.json"),
                std::fs::Permissions::from_mode(0o644),
            )
            .unwrap();
        }
        let heartbeats = Arc::new(AtomicU64::new(0));
        let (hub, calls) = stub_hub({
            let agent = agent.to_string_lossy().to_string();
            let heartbeats = heartbeats.clone();
            move |path| match path {
                "/api/nodes/join" => StubReply::ok("{}"),
                "/api/nodes/registry/bins" => StubReply::ok(serde_json::json!([agent]).to_string()),
                "/api/nodes/registry" => StubReply::ok(
                    serde_json::json!([registry_entry_json("amp", &agent)]).to_string(),
                ),
                "/api/nodes/agents" | "/api/nodes/sessions" | "/api/nodes/commands" => {
                    StubReply::ok("{}")
                }
                "/api/nodes/heartbeat" => {
                    let first = heartbeats.fetch_add(1, Ordering::Relaxed) == 0;
                    let commands = if first {
                        serde_json::json!([
                            { "id": 1, "kind": "配置同步", "payload": serde_json::json!({"environment":"主环境","config_version":2,"config":{}}).to_string() },
                            { "id": 2, "kind": "启动会话", "payload": serde_json::json!({"session_id":"s1","title":"新会话","agent":"amp"}).to_string() },
                            { "id": 3, "kind": "恢复会话", "payload": serde_json::json!({"session_id":"s1","agent":"amp"}).to_string() },
                            { "id": 4, "kind": "未知命令", "payload": "{}" },
                        ])
                    } else {
                        serde_json::json!([])
                    };
                    StubReply::ok(
                        serde_json::json!({"ok": true, "scan_epoch": 0, "commands": commands})
                            .to_string(),
                    )
                }
                other => StubReply::error(404, format!("unexpected {other}")),
            }
        })
        .await;
        let config = test_config(&hub, base.clone());
        let shutdown_calls = calls.clone();
        let shutdown_heartbeats = heartbeats.clone();
        let shutdown = async move {
            loop {
                let posted = shutdown_calls
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|call| call.as_str() == "POST /api/nodes/commands")
                    .count();
                // The second heartbeat is the empty-command reply, so waiting
                // for it also proves a quiet heartbeat is harmless.
                if posted >= 4 && shutdown_heartbeats.load(Ordering::Relaxed) >= 2 {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let result = tokio::time::timeout(Duration::from_secs(10), run(config, shutdown))
            .await
            .unwrap();
        assert!(result.is_ok(), "{:?}", result.err());
        let delivered: serde_json::Value =
            serde_json::from_slice(&std::fs::read(base.join("agent-config.json")).unwrap())
                .unwrap();
        assert_eq!(delivered["environment"], "主环境");
        assert_eq!(delivered["config_version"], 2);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(base.join("agent-config.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        let unknown =
            fetch_json::<serde_json::Value>(&reqwest::Client::new(), &format!("{hub}/nope")).await;
        assert!(unknown.is_err());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[tokio::test]
    async fn session_commands_report_agent_and_payload_errors() {
        let key = KeyPair::from_bytes([1u8; 32]);
        let broken = node_script(
            r#"#!/bin/sh
while read line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/new"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-1,\"message\":\"cannot create\"}}" ;;
    *'"session/resume"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-1,\"message\":\"cannot resume\"}}" ;;
  esac
done
"#,
        );
        let (hub, _calls) = stub_hub({
            let broken = broken.to_string_lossy().to_string();
            move |path| match path {
                "/api/nodes/registry/bins" => StubReply::ok("[]"),
                "/api/nodes/registry" => StubReply::ok(
                    serde_json::json!([registry_entry_json("bad", &broken)]).to_string(),
                ),
                other => StubReply::error(404, format!("unexpected {other}")),
            }
        })
        .await;
        let config = test_config(&hub, temp_dir("session-errors"));
        let client = reqwest::Client::new();
        let mut sessions = Vec::new();
        let start = NodeCommand {
            id: 1,
            kind: "启动会话".to_string(),
            payload: serde_json::json!({ "title": "t", "agent": "bad" }).to_string(),
        };
        let (ok, detail) = execute_command(&start, &config, &client, &key, &mut sessions).await;
        assert!(!ok);
        assert!(detail.contains("session/new failed: cannot create"));
        let resume = NodeCommand {
            id: 2,
            kind: "恢复会话".to_string(),
            payload: serde_json::json!({ "session_id": "s1", "agent": "bad" }).to_string(),
        };
        let (ok, detail) = execute_command(&resume, &config, &client, &key, &mut sessions).await;
        assert!(!ok);
        assert!(detail.contains("session/resume failed: cannot resume"));
        let missing = NodeCommand {
            id: 3,
            kind: "启动会话".to_string(),
            payload: serde_json::json!({ "agent": "missing" }).to_string(),
        };
        let (ok, detail) = execute_command(&missing, &config, &client, &key, &mut sessions).await;
        assert!(!ok);
        assert!(detail.contains("agent missing not found"));
        let bad_payload = NodeCommand {
            id: 4,
            kind: "配置同步".to_string(),
            payload: "not-json".to_string(),
        };
        let (ok, detail) =
            execute_command(&bad_payload, &config, &client, &key, &mut sessions).await;
        assert!(!ok);
        assert!(!detail.is_empty());
        assert!(sessions.is_empty());
        let unknown =
            fetch_json::<serde_json::Value>(&reqwest::Client::new(), &format!("{hub}/nope")).await;
        assert!(unknown.is_err());
        std::fs::remove_dir_all(config.base).unwrap();
    }

    #[tokio::test]
    async fn run_reports_resume_errors() {
        let (hub, _calls) = stub_hub(|_| StubReply::ok("{}")).await;
        let config = Config {
            resume_session: Some("s1".to_string()),
            resume_bin: Some(agent_with_resume_error()),
            ..test_config(&hub, temp_dir("resume"))
        };
        let error = run(config, std::future::pending::<()>()).await.unwrap_err();
        assert!(error
            .to_string()
            .contains("session/resume failed: cannot resume"));
    }

    #[tokio::test]
    async fn startup_resume_keeps_the_agent_process_alive() {
        let (hub, calls) = stub_hub(|path| match path {
            "/api/nodes/join" => StubReply::ok("{}"),
            "/api/nodes/registry/bins" => StubReply::ok("[]"),
            "/api/nodes/registry" => StubReply::ok("[]"),
            "/api/nodes/agents" | "/api/nodes/sessions" => StubReply::ok("{}"),
            "/api/nodes/heartbeat" => {
                StubReply::ok("{\"ok\":true,\"scan_epoch\":0,\"commands\":[]}".to_string())
            }
            other => StubReply::error(404, format!("unexpected {other}")),
        })
        .await;
        let base = temp_dir("resume-kept");
        let marker = base.join("agent.pid");
        let agent = node_script(&format!(
            r#"#!/bin/sh
echo $$ > "{marker}"
while read line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"protocolVersion\":1}}}}" ;;
    *'"session/resume"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"sessionId\":\"s1\"}}}}" ;;
  esac
done
"#,
            marker = marker.display()
        ));
        let config = Config {
            resume_session: Some("s1".to_string()),
            resume_bin: Some(agent),
            ..test_config(&hub, base.clone())
        };
        let shutdown = async move {
            loop {
                let pid = std::fs::read_to_string(&marker).unwrap_or_default();
                let pid = pid.trim().to_string();
                let heartbeats = calls
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|call| call.as_str() == "POST /api/nodes/heartbeat")
                    .count();
                // Wait for a heartbeat so the quiet-command reply is exercised
                // while the resumed process must still be alive.
                if !pid.is_empty() && heartbeats >= 1 {
                    #[cfg(unix)]
                    {
                        // Dropping the process handle at startup would kill it.
                        let alive = std::process::Command::new("kill")
                            .args(["-0", &pid])
                            .status()
                            .map(|status| status.success())
                            .unwrap_or(false);
                        assert!(alive, "the resumed agent process was stopped");
                    }
                    return;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let result = tokio::time::timeout(Duration::from_secs(10), run(config, shutdown))
            .await
            .unwrap();
        assert!(result.is_ok(), "{:?}", result.err());
        let unknown =
            fetch_json::<serde_json::Value>(&reqwest::Client::new(), &format!("{hub}/nope")).await;
        assert!(unknown.is_err());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[tokio::test]
    async fn hub_client_times_out_on_a_silent_hub() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let hub = format!("http://{}", listener.local_addr().unwrap());
        let client = hub_client(
            Duration::from_millis(50),
            Duration::from_millis(50),
            Duration::from_millis(200),
        )
        .unwrap();
        let started = std::time::Instant::now();
        let url = format!("{hub}/api/registry");
        // The accepted connection is held open and never answered, so only the
        // client timeouts can end the request.
        let (result, accepted) = tokio::join!(
            tokio::time::timeout(
                Duration::from_secs(5),
                fetch_json::<serde_json::Value>(&client, &url),
            ),
            listener.accept(),
        );
        let (held, _) = accepted.unwrap();
        assert!(result.is_ok(), "the request never returned");
        assert!(result.unwrap().is_err(), "a silent hub must fail");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the request took {:?}",
            started.elapsed()
        );
        drop(held);
    }

    #[tokio::test]
    async fn signed_post_reports_unparsable_replies() {
        let (hub, _calls) = stub_hub(|_| StubReply::ok("not-json")).await;
        let key = KeyPair::from_bytes([1u8; 32]);
        let error = post_signed_json::<_, serde_json::Value>(
            &reqwest::Client::new(),
            &format!("{hub}/api/nodes/heartbeat"),
            &serde_json::json!({}),
            &key,
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("expected"), "{error}");
    }

    #[tokio::test]
    async fn run_propagates_hub_failures() {
        let base = temp_dir("errors");

        let (hub, _calls) = stub_hub(|_| StubReply::error(500, "join refused")).await;
        let error = run(
            test_config(&hub, base.clone()),
            std::future::pending::<()>(),
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("join refused"));

        let (hub, _calls) = stub_hub(|_| StubReply::truncated()).await;
        let error = run(
            test_config(&hub, base.clone()),
            std::future::pending::<()>(),
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("unreadable body"));

        let (hub, _calls) = stub_hub(|path| match path {
            "/api/nodes/join" => StubReply::ok("{}"),
            _ => StubReply::error(500, "registry down"),
        })
        .await;
        let error = run(
            test_config(&hub, base.clone()),
            std::future::pending::<()>(),
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("registry down"));

        let (hub, _calls) = stub_hub(|path| match path {
            "/api/nodes/join" => StubReply::ok("{}"),
            _ => StubReply::ok("not-json"),
        })
        .await;
        let error = run(
            test_config(&hub, base.clone()),
            std::future::pending::<()>(),
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("expected"));

        // A failing heartbeat must not end the node: agents keep running here
        // while the Hub is unreachable.
        let (hub, _calls) = stub_hub(|path| match path {
            "/api/nodes/join" => StubReply::ok("{}"),
            "/api/nodes/registry/bins" => StubReply::ok("[]"),
            "/api/nodes/registry" => StubReply::ok("[]"),
            "/api/nodes/agents" | "/api/nodes/sessions" => StubReply::ok("{}"),
            _ => StubReply::error(500, "heartbeat down"),
        })
        .await;
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            run(test_config(&hub, base.clone()), async {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }),
        )
        .await
        .unwrap();
        assert!(
            result.is_ok(),
            "one heartbeat failure ended the node: {:?}",
            result.err()
        );

        let scans = Arc::new(AtomicU64::new(0));
        let (hub, _calls) = stub_hub({
            let scans = scans.clone();
            move |path| match path {
                "/api/nodes/join" => StubReply::ok("{}"),
                "/api/nodes/registry/bins" => StubReply::ok("[]"),
                "/api/nodes/registry" => StubReply::ok("[]"),
                "/api/nodes/agents" => {
                    if scans.fetch_add(1, Ordering::Relaxed) == 0 {
                        StubReply::ok("{}")
                    } else {
                        StubReply::error(500, "scan down")
                    }
                }
                "/api/nodes/sessions" => StubReply::ok("{}"),
                _ => StubReply::ok("{\"ok\":true,\"scan_epoch\":1}"),
            }
        })
        .await;
        let error = run(
            test_config(&hub, base.clone()),
            std::future::pending::<()>(),
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("scan down"), "{error}");

        std::fs::remove_dir_all(base).unwrap();
    }

    #[tokio::test]
    async fn heartbeat_loop_ignores_unchanged_epochs_and_stops_without_a_scan_receiver() {
        let (hub, calls) = stub_hub(|_| StubReply::ok("{\"ok\":true,\"scan_epoch\":0}")).await;
        let (scan, _scan_receiver) = tokio::sync::mpsc::channel(1);
        let task = tokio::spawn(run_heartbeat_loop(
            reqwest::Client::new(),
            hub,
            HeartbeatRequest {
                node_name: "n".to_string(),
                last_scan_epoch: 0,
            },
            KeyPair::from_bytes([1u8; 32]),
            scan,
            Duration::from_millis(10),
        ));
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(calls.lock().unwrap().len() >= 2);
        assert!(!task.is_finished());
        task.abort();

        let (hub, _calls) = stub_hub(|_| StubReply::ok("{\"ok\":true,\"scan_epoch\":5}")).await;
        let (scan, scan_receiver) = tokio::sync::mpsc::channel(1);
        drop(scan_receiver);
        // A closed event channel ends the loop instead of spinning forever.
        run_heartbeat_loop(
            reqwest::Client::new(),
            hub,
            HeartbeatRequest {
                node_name: "n".to_string(),
                last_scan_epoch: 0,
            },
            KeyPair::from_bytes([1u8; 32]),
            scan,
            Duration::from_millis(10),
        )
        .await;

        let (hub, _calls) = stub_hub(|_| {
            StubReply::ok(
                "{\"ok\":true,\"scan_epoch\":0,\"commands\":[{\"id\":1,\"kind\":\"配置同步\",\"payload\":\"{}\"}]}",
            )
        })
        .await;
        let (events, event_receiver) = tokio::sync::mpsc::channel(1);
        drop(event_receiver);
        run_heartbeat_loop(
            reqwest::Client::new(),
            hub,
            HeartbeatRequest {
                node_name: "n".to_string(),
                last_scan_epoch: 0,
            },
            KeyPair::from_bytes([1u8; 32]),
            events,
            Duration::from_millis(10),
        )
        .await;
    }

    #[tokio::test]
    async fn stub_hub_survives_a_client_that_disconnects_mid_request() {
        let (hub, _calls) = stub_hub(|_| StubReply::ok("{}")).await;
        let mut socket = tokio::net::TcpStream::connect(hub.trim_start_matches("http://"))
            .await
            .unwrap();
        use tokio::io::AsyncWriteExt;
        socket
            .write_all(b"GET /partial HTTP/1.1\r\n")
            .await
            .unwrap();
        socket.shutdown().await.unwrap();
        let reply: serde_json::Value = fetch_json(&reqwest::Client::new(), &format!("{hub}/after"))
            .await
            .unwrap();
        assert_eq!(reply, serde_json::json!({}));
    }
}
