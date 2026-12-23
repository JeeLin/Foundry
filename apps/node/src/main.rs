mod acp_client;

use acp::{AgentProbe, RegistryEntry, SessionSummary};
use identity::KeyPair;
use protocol::{
    AgentReportRequest, CommandResult, CommandResultRequest, HeartbeatRequest, HeartbeatResponse,
    JoinRequest, NodeCommand, SessionCommand, SessionReportRequest, COMMAND_CONFIG_SYNC,
    COMMAND_RESUME_SESSION, COMMAND_START_SESSION, NODE_KEY_HEADER, NODE_SIGNATURE_HEADER,
    SESSION_NEW, SESSION_RESUME,
};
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
        // Agents receive this directory as their cwd, and they reject a
        // relative path, so resolve it once here.
        let base = std::path::absolute(PathBuf::from(
            std::env::var("FDNODE_DATA_DIR").unwrap_or_else(|_| "data/node".to_string()),
        ))?;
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
            get_signed(client, hub, "/api/nodes/registry/bins", key).await?;
        let entries =
            get_signed::<Vec<RegistryEntry>>(client, hub, "/api/nodes/registry", key).await?;
        Ok(Self {
            entries: merge_registry(entries, &manual_bins),
            manual_bins,
        })
    }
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
    /// The Hub announced a new scan epoch: rescan the registry.
    Scan,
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
    let mut backoff = interval_duration;
    loop {
        // The first tick is immediate, so the node reports in right after
        // joining; later ticks wait one period each.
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
            if events.send(HeartbeatEvent::Scan).await.is_err() {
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
    let registry = Registry::fetch(client, hub, key).await?;
    let mut report = ScanReport {
        probes: Vec::new(),
        sessions: Vec::new(),
        errors: Vec::new(),
    };
    for entry in &registry.entries {
        let bin = bin_for_entry(entry, &registry.manual_bins).map(PathBuf::from);
        let id = entry.id.clone();
        let entry = entry.clone();
        let node = node.to_string();
        // Probing spawns a process and waits on its handshake, so it must not
        // run on the runtime thread that also drives heartbeats.
        let cwd = cwd.to_string();
        let scan = tokio::task::spawn_blocking(move || {
            acp_client::scan_entry(bin.as_deref(), &entry, &node, &cwd)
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
    report.sessions = merged_sessions(&report.sessions, live);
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
    let registry = Registry::fetch(client, hub, key).await?;
    let entry = if agent.is_empty() || agent == "自动选择" {
        registry
            .entries
            .iter()
            .find(|entry| bin_for_entry(entry, &registry.manual_bins).is_some())
    } else {
        registry
            .entries
            .iter()
            .find(|entry| entry.id == agent || entry.name == agent)
    };
    let entry = entry.ok_or_else(|| format!("agent {agent} not found"))?;
    let bin = bin_for_entry(entry, &registry.manual_bins)
        .ok_or_else(|| format!("agent {} has no binary", entry.id))?;
    Ok(PathBuf::from(bin))
}

/// Parse a session command payload, resolve the agent binary and start it.
async fn start_agent(
    payload: &str,
    config: &Config,
    client: &reqwest::Client,
    key: &KeyPair,
) -> Result<(SessionCommand, acp_client::AcpProcess), Box<dyn std::error::Error>> {
    let request: SessionCommand = serde_json::from_str(payload)?;
    let bin = agent_bin(client, &config.hub, &request.agent, key).await?;
    Ok((request, acp_client::AcpProcess::start(&bin)?))
}

/// Turn an agent-level RPC error into a failed command. The process is then
/// dropped by the caller, so a failed handshake never leaves a zombie agent.
fn session_reply(
    method: &str,
    response: acp_client::RpcResponse,
) -> Result<acp_client::RpcResponse, Box<dyn std::error::Error>> {
    if let Some(error) = &response.error {
        return Err(format!("{method} failed: {}", error.message).into());
    }
    Ok(response)
}

/// A started agent process plus the session row the Hub should see for it.
struct LiveSession {
    summary: SessionSummary,
    process: acp_client::AcpProcess,
}

fn live_summaries(sessions: &[LiveSession]) -> Vec<SessionSummary> {
    sessions
        .iter()
        .map(|session| session.summary.clone())
        .collect()
}

/// A session report replaces the Hub's whole list, so live sessions must ride
/// along with every scan result or the Hub would drop them.
fn merged_sessions(scanned: &[SessionSummary], live: &[SessionSummary]) -> Vec<SessionSummary> {
    let mut merged = scanned.to_vec();
    for session in live {
        if !merged
            .iter()
            .any(|row| row.id == session.id && row.fd_agent == session.fd_agent)
        {
            merged.push(session.clone());
        }
    }
    merged
}

fn session_summary(id: &str, title: &str, config: &Config, agent: Option<&str>) -> SessionSummary {
    SessionSummary {
        id: id.to_string(),
        title: title.to_string(),
        cwd: config.base.to_string_lossy().into_owned(),
        fd_node: Some(config.name.clone()),
        fd_agent: agent.map(str::to_string),
        fd_status: None,
    }
}

async fn start_session(
    payload: &str,
    config: &Config,
    client: &reqwest::Client,
    key: &KeyPair,
    sessions: &mut Vec<LiveSession>,
) -> Result<String, Box<dyn std::error::Error>> {
    let (request, mut process) = start_agent(payload, config, client, key).await?;
    let response = session_reply(
        SESSION_NEW,
        process.session_new(&config.base.to_string_lossy())?,
    )?;
    // A reply without a session id means the agent did not start anything;
    // reporting success would hand the user a session that does not exist.
    let agent_session = response
        .result
        .as_ref()
        .and_then(|result| result.get("sessionId"))
        .and_then(serde_json::Value::as_str)
        .ok_or("session/new did not return a sessionId")?;
    sessions.push(LiveSession {
        summary: session_summary(agent_session, &request.title, config, Some(&request.agent)),
        process,
    });
    Ok(format!("会话 {} 已启动：{agent_session}", request.title))
}

async fn resume_command(
    payload: &str,
    config: &Config,
    client: &reqwest::Client,
    key: &KeyPair,
    sessions: &mut Vec<LiveSession>,
) -> Result<String, Box<dyn std::error::Error>> {
    let (request, mut process) = start_agent(payload, config, client, key).await?;
    session_reply(SESSION_RESUME, process.session_resume(&request.session_id)?)?;
    sessions.push(LiveSession {
        summary: session_summary(
            &request.session_id,
            &request.session_id,
            config,
            Some(&request.agent),
        ),
        process,
    });
    Ok(format!("会话 {} 已恢复", request.session_id))
}

/// Execute one Hub command on this node. A failure is reported back rather
/// than aborting the node: the Hub shows what went wrong to the user.
async fn execute_command(
    command: &NodeCommand,
    config: &Config,
    client: &reqwest::Client,
    key: &KeyPair,
    sessions: &mut Vec<LiveSession>,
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
fn reap_sessions(sessions: &mut Vec<LiveSession>) {
    sessions.retain_mut(|session| !session.process.has_exited());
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
    let mut sessions: Vec<LiveSession> = Vec::new();
    if let (Some(session_id), Some(bin)) = (&config.resume_session, &config.resume_bin) {
        let mut process = acp_client::AcpProcess::start(bin)?;
        session_reply(SESSION_RESUME, process.session_resume(session_id)?)?;
        sessions.push(LiveSession {
            summary: session_summary(session_id, session_id, &config, None),
            process,
        });
    }
    reap_sessions(&mut sessions);
    let report = scan_and_report(
        &client,
        &config.hub,
        &config.name,
        &key,
        &config.base.to_string_lossy(),
        &live_summaries(&sessions),
    )
    .await?;
    log_scan_errors(&report);
    let mut scanned_sessions = report.sessions;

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
                HeartbeatEvent::Scan => {
                    match scan_and_report(&client, &config.hub, &config.name, &key, &config.base.to_string_lossy(), &live_summaries(&sessions)).await {
                        Ok(report) => {
                            log_scan_errors(&report);
                            scanned_sessions = report.sessions;
                        }
                        Err(error) => return Err(error),
                    }
                }
                HeartbeatEvent::Command(command) => {
                    reap_sessions(&mut sessions);
                    let session_command = matches!(
                        command.kind.as_str(),
                        COMMAND_START_SESSION | COMMAND_RESUME_SESSION
                    );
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
                    if ok && session_command {
                        // The Hub's session list is a projection of these
                        // reports; without this the started session stays
                        // invisible until the next scan.
                        post_signed(
                            &client,
                            &format!("{}/api/nodes/sessions", config.hub),
                            &SessionReportRequest {
                                node_name: config.name.clone(),
                                sessions: merged_sessions(
                                    &scanned_sessions,
                                    &live_summaries(&sessions),
                                ),
                            },
                            &key,
                        )
                        .await?;
                    }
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
mod tests;
