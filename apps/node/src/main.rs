mod acp_client;

use acp::{AgentProbe, RegistryEntry, SessionSummary};
use identity::KeyPair;
use protocol::{
    AgentReportRequest, CommandResult, CommandResultRequest, HeartbeatRequest, HeartbeatResponse,
    JoinRequest, NodeCommand, SessionCommand, SessionEventInput, SessionEventReport,
    SessionReportRequest, COMMAND_PERMISSION_DECISION, COMMAND_RESUME_SESSION,
    COMMAND_START_SESSION, NODE_AGENTS_PATH, NODE_COMMANDS_PATH, NODE_EVENTS_PATH,
    NODE_HEARTBEAT_PATH, NODE_JOIN_PATH, NODE_KEY_HEADER, NODE_PERMISSION_PATH,
    NODE_REGISTRY_BINS_PATH, NODE_REGISTRY_PATH, NODE_SESSIONS_PATH, NODE_SIGNATURE_HEADER,
    SESSION_NEW, SESSION_RESUME,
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
            get_signed(client, hub, NODE_REGISTRY_BINS_PATH, key).await?;
        let entries =
            get_signed::<Vec<RegistryEntry>>(client, hub, NODE_REGISTRY_PATH, key).await?;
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
    Scan(u64),
    Command(NodeCommand),
}

/// Decisions already applied on this node for the current run: lets an
/// in-flight prompt answer a permission request without waiting for a
/// heartbeat round trip.
type DecisionTable = Arc<Mutex<std::collections::HashMap<String, String>>>;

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
pub struct ScanAck(Arc<Mutex<Option<ScanOutcome>>>);

/// Locks the shared slot, recovering a poisoned lock. Only plain assignments
/// happen while the lock is held, so a poisoned lock still holds a complete
/// value and recovering it cannot hide a failed scan.
fn lock<'a, T>(mutex: &'a Mutex<T>) -> std::sync::MutexGuard<'a, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl ScanAck {
    /// Stores a new result, replacing any result the heartbeat has not read
    /// yet: only the latest scan matters.
    pub fn record(&self, outcome: ScanOutcome) {
        *lock(&self.0) = Some(outcome);
    }

    fn take(&self) -> Option<ScanOutcome> {
        lock(&self.0).take()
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
) {
    // The epoch a scan was dispatched for but not answered yet. While it is
    // set no second scan is queued, and a failed scan clears it so the next
    // heartbeat retries the same epoch.
    let mut pending_scan: Option<u64> = None;
    let mut interval = tokio::time::interval(interval_duration);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut backoff = interval_duration;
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
        let url = format!("{hub}{NODE_HEARTBEAT_PATH}");
        // The error is flattened to a string right away: a boxed error is not
        // Send, and this loop runs as a spawned task.
        let outcome = post_signed_json(&client, &url, &request, &key)
            .await
            .map_err(|error| format!("heartbeat request failed: {error}"));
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

/// Resolve the binary to run plus the agent label to report for it. An empty
/// label means "pick one", and the picked agent is returned so the session row
/// carries the real agent instead of the blank the web sent.
async fn agent_bin(
    client: &reqwest::Client,
    hub: &str,
    agent: &str,
    key: &KeyPair,
) -> Result<(PathBuf, String), Box<dyn std::error::Error>> {
    let registry = Registry::fetch(client, hub, key).await?;
    // An empty agent means "pick one": the web sends no label for its auto
    // option, so matching display text here would be a second source of truth.
    let entry = if agent.is_empty() {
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
    Ok((PathBuf::from(bin), entry.id.clone()))
}

/// Parse a session command payload, resolve the agent binary and start it.
async fn start_agent(
    payload: &str,
    config: &Config,
    client: &reqwest::Client,
    key: &KeyPair,
) -> Result<(SessionCommand, String, acp_client::AcpProcess), Box<dyn std::error::Error>> {
    let request: SessionCommand = serde_json::from_str(payload)?;
    let (bin, agent) = agent_bin(client, &config.hub, &request.agent, key).await?;
    let env = session_env(&request, &config.base)?;
    Ok((
        request,
        agent,
        acp_client::AcpProcess::start_with_env(&bin, &env)?,
    ))
}

/// Builds the environment for the agent process started for one session:
/// the provider credential and model travel only in memory, and skills are
/// written out as files each session start instead of being pre-synced.
fn session_env(
    request: &SessionCommand,
    base: &Path,
) -> Result<Vec<(String, String)>, Box<dyn std::error::Error>> {
    let mut env = Vec::new();
    if !request.fd_model.is_empty() {
        env.push(("FD_MODEL".to_string(), request.fd_model.clone()));
    }
    if let Some(provider) = &request.fd_provider {
        env.push(("FD_PROVIDER_NAME".to_string(), provider.name.clone()));
        env.push((
            "FD_PROVIDER_ENDPOINT".to_string(),
            provider.endpoint.clone(),
        ));
        env.push(("FD_PROVIDER_MODEL".to_string(), {
            if request.fd_model.is_empty() {
                provider.default_model.clone()
            } else {
                request.fd_model.clone()
            }
        }));
        if !provider.credential.is_empty() {
            env.push((
                "FD_PROVIDER_CREDENTIAL".to_string(),
                provider.credential.clone(),
            ));
        }
    }
    if !request.fd_skills.is_empty() {
        let dir = base.join("skills");
        std::fs::create_dir_all(&dir)?;
        for skill in &request.fd_skills {
            std::fs::write(dir.join(skill_file_name(&skill.name)), &skill.body)?;
        }
        env.push((
            "FD_SKILLS_DIR".to_string(),
            dir.to_string_lossy().into_owned(),
        ));
    }
    Ok(env)
}

/// Keeps a skill name safe as a single file name so a name delivered by the
/// Hub can never write outside the skills directory.
fn skill_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "skill".to_string()
    } else {
        format!("{cleaned}.md")
    }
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
///
/// A live row and a scanned row for the same session both belong to this
/// node, and the live row is the newer look, so it replaces the scanned row
/// instead of showing the same session twice.
fn merged_sessions(scanned: &[SessionSummary], live: &[SessionSummary]) -> Vec<SessionSummary> {
    let mut merged: Vec<SessionSummary> = scanned
        .iter()
        .filter(|row| !live.iter().any(|session| session.id == row.id))
        .cloned()
        .collect();
    merged.extend(live.iter().cloned());
    merged
}

/// The scan sees `updatedAt` from the agent; `live` rows are written when the
/// session was started, so the node stamps them itself.
fn session_summary(id: &str, title: &str, config: &Config, agent: Option<&str>) -> SessionSummary {
    SessionSummary {
        id: id.to_string(),
        title: title.to_string(),
        cwd: config.base.to_string_lossy().into_owned(),
        fd_node: Some(config.name.clone()),
        fd_agent: agent.map(str::to_string),
        fd_updated_at: Some(acp_client::now_unix_seconds()),
    }
}

/// Sends one prompt and collects the projected events the agent produced. An
/// agent-level prompt error becomes an error event and a failed command so the
/// Hub shows it; the events collected before the error are still returned.
fn prompt_session(
    process: &mut acp_client::AcpProcess,
    session_id: &str,
    message: &str,
    hub_ctx: (&reqwest::Client, &str, &str, &KeyPair, &DecisionTable),
) -> (Result<(), String>, Vec<SessionEventInput>) {
    let mut events = Vec::new();
    let outcome = process.session_prompt(
        session_id,
        message,
        &mut |event| {
            events.push(SessionEventInput {
                kind: event.kind,
                body: event.body,
                tool_name: event.tool_name,
                tool_detail: event.tool_detail,
            });
        },
        &mut |rpc_id, params| {
            let (client, hub, node, key, decisions) = hub_ctx;
            match ask_permission(
                client, hub, node, key, decisions, session_id, rpc_id, params,
            ) {
                Ok(option_id) => Some(serde_json::json!({
                    "outcome": { "outcome": "selected", "optionId": option_id }
                })),
                Err(error) => {
                    tracing::warn!(%error, "permission request failed; denying");
                    Some(serde_json::json!({ "outcome": { "outcome": "cancelled" } }))
                }
            }
        },
    );
    let result = match outcome {
        Ok(response) => match response.error {
            Some(error) => {
                events.push(SessionEventInput {
                    kind: "error".to_string(),
                    body: error.message.clone(),
                    tool_name: String::new(),
                    tool_detail: String::new(),
                });
                Err(format!("session/prompt failed: {}", error.message))
            }
            None => Ok(()),
        },
        Err(error) => Err(format!("session/prompt failed: {error}")),
    };
    (result, events)
}

async fn report_events(
    client: &reqwest::Client,
    hub: &str,
    node: &str,
    key: &KeyPair,
    session_id: &str,
    events: &[SessionEventInput],
) -> Result<(), Box<dyn std::error::Error>> {
    let report = SessionEventReport {
        node_name: node.to_string(),
        session_id: session_id.to_string(),
        events: events.to_vec(),
    };
    post_signed(client, &format!("{hub}{NODE_EVENTS_PATH}"), &report, key).await?;
    Ok(())
}

/// Where a session command sends its projected events. In the running node
/// events travel to the Hub over HTTP; tests use an in-memory sink to assert
/// the exact ordering of events and command results.
type ReportFuture<'a> = std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<(), Box<dyn std::error::Error>>> + Send + 'a>,
>;

trait EventSink: Send + Sync {
    fn report(&self, session_id: &str, events: &[SessionEventInput]) -> ReportFuture<'_>;
}

struct HubEventSink<'a> {
    client: &'a reqwest::Client,
    hub: &'a str,
    node: &'a str,
    key: &'a KeyPair,
}

impl EventSink for HubEventSink<'_> {
    fn report(&self, session_id: &str, events: &[SessionEventInput]) -> ReportFuture<'_> {
        let session_id = session_id.to_string();
        let events = events.to_vec();
        Box::pin(async move {
            report_events(
                self.client,
                self.hub,
                self.node,
                self.key,
                &session_id,
                &events,
            )
            .await
        })
    }
}

struct CommandOutcome {
    ok: bool,
    detail: String,
    fd_agent_session_id: Option<String>,
}

async fn start_session(
    payload: &str,
    config: &Config,
    client: &reqwest::Client,
    key: &KeyPair,
    sessions: &mut Vec<LiveSession>,
    decisions: &DecisionTable,
    sink: &dyn EventSink,
) -> Result<CommandOutcome, Box<dyn std::error::Error>> {
    let (request, agent, mut process) = start_agent(payload, config, client, key).await?;
    let response = session_reply(
        SESSION_NEW,
        process.session_new(&config.base.to_string_lossy(), &request.fd_mcp_servers)?,
    )?;
    // A reply without a session id means the agent did not start anything;
    // reporting success would hand the user a session that does not exist.
    let agent_session = response
        .result
        .as_ref()
        .and_then(|result| result.get("sessionId"))
        .and_then(serde_json::Value::as_str)
        .ok_or("session/new did not return a sessionId")?;
    if !request.fd_message.is_empty() {
        let (outcome, events) = prompt_session(
            &mut process,
            agent_session,
            &request.fd_message,
            (client, &config.hub, &config.name, key, decisions),
        );
        if let Err(reason) = outcome {
            return Err(reason.into());
        }
        if !events.is_empty() {
            sink.report(agent_session, &events).await?;
        }
    }
    sessions.push(LiveSession {
        summary: session_summary(agent_session, &request.title, config, Some(&agent)),
        process,
    });
    Ok(CommandOutcome {
        ok: true,
        detail: format!("会话 {} 已启动：{agent_session}", request.title),
        fd_agent_session_id: Some(agent_session.to_string()),
    })
}

async fn resume_command(
    payload: &str,
    config: &Config,
    client: &reqwest::Client,
    key: &KeyPair,
    sessions: &mut Vec<LiveSession>,
    decisions: &DecisionTable,
    sink: &dyn EventSink,
) -> Result<CommandOutcome, Box<dyn std::error::Error>> {
    let (request, agent, mut process) = start_agent(payload, config, client, key).await?;
    let agent_session = if request.fd_agent_session_id.is_empty() {
        request.session_id.clone()
    } else {
        request.fd_agent_session_id.clone()
    };
    session_reply(
        SESSION_RESUME,
        process.session_resume(&agent_session, &config.base.to_string_lossy())?,
    )?;
    if !request.fd_message.is_empty() {
        let (outcome, events) = prompt_session(
            &mut process,
            &agent_session,
            &request.fd_message,
            (client, &config.hub, &config.name, key, decisions),
        );
        if let Err(reason) = outcome {
            return Err(reason.into());
        }
        if !events.is_empty() {
            sink.report(&agent_session, &events).await?;
        }
    }
    sessions.push(LiveSession {
        summary: session_summary(&agent_session, &request.title, config, Some(&agent)),
        process,
    });
    Ok(CommandOutcome {
        ok: true,
        detail: format!("会话 {} 已恢复", agent_session),
        fd_agent_session_id: Some(agent_session),
    })
}

fn apply_permission_decision(
    payload: &str,
    decisions: &DecisionTable,
) -> Result<String, Box<dyn std::error::Error>> {
    let parsed: protocol::PermissionDecisionCommand = serde_json::from_str(payload)?;
    lock(decisions).insert(parsed.request_id.clone(), parsed.decision.clone());
    Ok(format!("权限决策 {} 已记录", parsed.decision))
}

#[allow(clippy::too_many_arguments)]
fn ask_permission(
    client: &reqwest::Client,
    hub: &str,
    node: &str,
    key: &KeyPair,
    decisions: &DecisionTable,
    session_id: &str,
    rpc_id: u64,
    params: &serde_json::Value,
) -> Result<String, Box<dyn std::error::Error>> {
    let request = protocol::PermissionRequest {
        request_id: format!("{session_id}:{rpc_id}"),
        title: permission_title(params),
        options: permission_options(params),
        fd_tool: params
            .get("toolCall")
            .and_then(|tc| tc.get("kind"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string(),
        fd_session_id: session_id.to_string(),
    };
    if request.options.is_empty() {
        return Err("permission request has no options".into());
    }
    let report = protocol::PermissionReport {
        node_name: node.to_string(),
        request: request.clone(),
    };
    let url = format!("{hub}{NODE_PERMISSION_PATH}");
    let client = client.clone();
    let key = key.clone();
    // This runs on a tokio worker thread inside block_in_place; using
    // block_in_place + block_on bridges the blocking ACP loop to async HTTP.
    let bridge = tokio::task::block_in_place(|| {
        tokio::runtime::Handle::current()
            .block_on(async { post_signed(&client, &url, &report, &key).await })
    });
    bridge?;
    let kinds = option_kinds(params);
    let started = std::time::Instant::now();
    loop {
        if let Some(decision) = lock(decisions).get(&request.request_id).cloned() {
            return Ok(if decision == protocol::DECISION_DENY {
                deny_pick(&request.options, &kinds)
            } else {
                allow_option(&request.options, &kinds)
            });
        }
        if started.elapsed() >= permission_wait_timeout() {
            return Ok(deny_pick(&request.options, &kinds));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn permission_title(params: &serde_json::Value) -> String {
    if let Some(title) = params.get("title").and_then(serde_json::Value::as_str) {
        return title.to_string();
    }
    let fallback = params
        .get("toolCall")
        .and_then(|tc| tc.get("title"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("权限确认");
    fallback.to_string()
}

fn option_id(opt: &serde_json::Value) -> Option<String> {
    if let Some(id) = opt.get("optionId").and_then(serde_json::Value::as_str) {
        return Some(id.to_string());
    }
    opt.get("id")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
}

fn permission_options(params: &serde_json::Value) -> Vec<String> {
    option_kinds(params).into_iter().map(|(id, _)| id).collect()
}

fn option_kinds(params: &serde_json::Value) -> Vec<(String, String)> {
    params
        .get("options")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|opt| {
            let id = option_id(opt)?;
            if id.is_empty() {
                return None;
            }
            let kind = opt
                .get("kind")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_string();
            Some((id, kind))
        })
        .collect()
}

fn permission_wait_timeout() -> Duration {
    std::env::var("FDNODE_PERMISSION_TIMEOUT_MS")
        .ok()
        .and_then(|raw| raw.parse::<u64>().ok())
        .map(Duration::from_millis)
        .unwrap_or(Duration::from_secs(120))
}

fn deny_option(options: &[String]) -> String {
    options
        .iter()
        .find(|id| id.contains("reject") || id.contains("deny"))
        .or_else(|| options.last())
        .cloned()
        .unwrap_or_default()
}

fn allow_option(options: &[String], kinds: &[(String, String)]) -> String {
    if let Some((id, _)) = kinds.iter().find(|(_, kind)| kind == "allow_once") {
        return id.clone();
    }
    options
        .iter()
        .find(|id| id.contains("allow"))
        .cloned()
        .or_else(|| options.first().cloned())
        .unwrap_or_default()
}

fn deny_pick(options: &[String], kinds: &[(String, String)]) -> String {
    if let Some((id, _)) = kinds.iter().find(|(_, kind)| kind.starts_with("reject")) {
        return id.clone();
    }
    deny_option(options)
}

/// Execute one Hub command on this node. A failure is reported back rather
/// than aborting the node: the Hub shows what went wrong to the user.
async fn execute_command(
    command: &NodeCommand,
    config: &Config,
    client: &reqwest::Client,
    key: &KeyPair,
    sessions: &mut Vec<LiveSession>,
    decisions: &DecisionTable,
    sink: &dyn EventSink,
) -> CommandOutcome {
    // Each command names the operation it wanted, and its own failure prefix:
    // the boxed error is flattened below, so the prefix keeps the operation
    // visible next to the concrete cause.
    let (context, outcome) = match command.kind.as_str() {
        COMMAND_START_SESSION => (
            "session command failed",
            start_session(
                &command.payload,
                config,
                client,
                key,
                sessions,
                decisions,
                sink,
            )
            .await,
        ),
        COMMAND_RESUME_SESSION => (
            "session command failed",
            resume_command(
                &command.payload,
                config,
                client,
                key,
                sessions,
                decisions,
                sink,
            )
            .await,
        ),
        COMMAND_PERMISSION_DECISION => (
            "permission decision failed",
            apply_permission_decision(&command.payload, decisions).map(|detail| CommandOutcome {
                ok: true,
                detail,
                fd_agent_session_id: None,
            }),
        ),
        other => (
            "command failed",
            Err(format!("unknown command: {other}").into()),
        ),
    };
    match outcome {
        Ok(outcome) => outcome,
        Err(error) => CommandOutcome {
            ok: false,
            detail: format!("{context}: {error}"),
            fd_agent_session_id: None,
        },
    }
}

/// Ends the heartbeat task on shutdown and turns a lost report into the exit
/// error the Hub needs to see.
fn stop_heartbeat(
    heartbeat: &tokio::task::JoinHandle<()>,
    report_failed: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    heartbeat.abort();
    if report_failed {
        Err(Box::new(ReportFailure::new()))
    } else {
        Ok(())
    }
}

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
                process.session_resume(session_id, &config.base.to_string_lossy())?,
            )?;
            Ok(process)
        });
        match resumed {
            Ok(process) => sessions.push(LiveSession {
                summary: session_summary(session_id, session_id, &config, None),
                process,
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
        },
        key.clone(),
        scan_sender,
        scan_done.clone(),
        config.heartbeat_interval,
    ));
    let mut report_failed = false;
    loop {
        tokio::select! {
            () = &mut shutdown => {
                return stop_heartbeat(&heartbeat, report_failed);
            }
            Some(event) = scan_receiver.recv() => match event {
                HeartbeatEvent::Scan(epoch) => {
                    // A scan can run for seconds. A shutdown during it must
                    // not wait for the slow agent to answer.
                    let base = config.base.to_string_lossy().to_string();
                    let live = live_summaries(&sessions);
                    let scan = tokio::select! {
                        () = &mut shutdown => {
                            return stop_heartbeat(&heartbeat, report_failed);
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
                HeartbeatEvent::Command(command) => {
                    reap_sessions(&mut sessions);
                    let session_command = matches!(
                        command.kind.as_str(),
                        COMMAND_START_SESSION | COMMAND_RESUME_SESSION
                    );
                    let sink = HubEventSink {
                        client: &client,
                        hub: &config.hub,
                        node: &config.name,
                        key: &key,
                    };
                    let outcome =
                        execute_command(&command, &config, &client, &key, &mut sessions, &decisions, &sink).await;
                    let result = CommandResultRequest {
                        node_name: config.name.clone(),
                        results: vec![CommandResult {
                            id: command.id,
                            ok: outcome.ok,
                            detail: outcome.detail,
                            fd_agent_session_id: outcome.fd_agent_session_id,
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
                        // The Hub only tracks the commands it saw a result for,
                        // so a lost result must be visible in the exit status
                        // instead of leaving the command stuck as delivered.
                        tracing::warn!(%error, "command report failed; continuing");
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
mod test_support;
#[cfg(test)]
mod tests;

/// Runs a session command and captures the events it would report, so tests
/// can assert the event order against the command result without a real Hub.
#[cfg(test)]
pub(crate) struct RecordingSink {
    events: std::sync::Mutex<Vec<(String, Vec<SessionEventInput>)>>,
}

#[cfg(test)]
impl RecordingSink {
    pub(crate) fn new() -> Self {
        Self {
            events: std::sync::Mutex::new(Vec::new()),
        }
    }

    pub(crate) fn events(&self) -> Vec<(String, Vec<SessionEventInput>)> {
        self.events
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }
}

#[cfg(test)]
impl EventSink for RecordingSink {
    fn report(&self, session_id: &str, events: &[SessionEventInput]) -> ReportFuture<'_> {
        let session_id = session_id.to_string();
        let events = events.to_vec();
        Box::pin(async move {
            if let Ok(mut guard) = self.events.lock() {
                guard.push((session_id, events));
            }
            Ok(())
        })
    }
}

#[cfg(test)]
pub(crate) struct NoopSink;

#[cfg(test)]
impl EventSink for NoopSink {
    fn report(&self, _session_id: &str, _events: &[SessionEventInput]) -> ReportFuture<'_> {
        Box::pin(async { Ok(()) })
    }
}
