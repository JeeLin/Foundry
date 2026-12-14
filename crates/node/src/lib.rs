//! `fdnode` node process: device identity, hub connection and heartbeat loop.

pub mod materialize;
pub mod session;
pub mod task;
pub mod update;

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

use futures_util::{SinkExt, StreamExt};
use identity::KeyPair;
use protocol::{
    AgentScanReportPacket, AgentState, Command, Heartbeat, HeartbeatPacket, Hello, HelloPacket,
    JoinRequest, ScanAgentsRequest,
};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

/// Errors reported by the node process.
#[derive(Debug)]
pub enum NodeError {
    /// Device key or hello packet could not be built.
    Identity(String),
    /// Hub address or URL was malformed.
    Address(String),
    /// WebSocket connection or frame I/O failed.
    Transport(String),
    /// Frame encoding or decoding failed.
    Protocol(String),
    /// Task execution or task report construction failed with a readable reason.
    Task(String),
    /// Node update download, verification or state staging failed.
    Update(String),
    /// Worker staged a verified update and handed off to the supervisor.
    UpdateStaged,
}

impl std::fmt::Display for NodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Identity(msg)
            | Self::Address(msg)
            | Self::Transport(msg)
            | Self::Protocol(msg)
            | Self::Task(msg)
            | Self::Update(msg) => write!(f, "{msg}"),
            Self::UpdateStaged => write!(f, "node update staged; supervisor handoff"),
        }
    }
}

impl std::error::Error for NodeError {}

impl From<protocol::ProtocolError> for NodeError {
    fn from(error: protocol::ProtocolError) -> Self {
        Self::Protocol(error.to_string())
    }
}

impl From<identity::IdentityError> for NodeError {
    fn from(error: identity::IdentityError) -> Self {
        Self::Identity(error.to_string())
    }
}

impl From<acp::AcpError> for NodeError {
    fn from(error: acp::AcpError) -> Self {
        Self::Protocol(error.to_string())
    }
}

/// Build a signed hello packet from a device keypair.
pub fn build_hello(
    key_pair: &KeyPair,
    capabilities: Vec<String>,
) -> Result<HelloPacket, NodeError> {
    let vk = key_pair.public_key();
    let node_id = identity::node_id(&vk);
    let fingerprint = identity::fingerprint(&vk);
    let msg = identity::canonical_hello(&node_id, &fingerprint, &capabilities);
    let signature = identity::sign(key_pair, msg.as_bytes());
    Ok(HelloPacket {
        hello: Hello {
            node_id,
            fingerprint,
            capabilities,
        },
        signature: identity::signature_bytes(&signature),
        public_key: identity::public_key_bytes(&vk),
    })
}

/// Build a WebSocket URL from a `host:port` bind address.
pub fn hub_url(bind: &str) -> Result<String, NodeError> {
    let addr: std::net::SocketAddr = bind
        .parse()
        .map_err(|e| NodeError::Address(format!("invalid hub bind {bind}: {e}")))?;
    if addr.ip().is_unspecified() {
        // A wildcard bind is a server-side listening scope, not a connect
        // address. From this host, the Hub is reachable on its loopback
        // equivalent; keep the port unchanged.
        if addr.is_ipv4() {
            return Ok(format!("ws://127.0.0.1:{}", addr.port()));
        }
        return Ok(format!("ws://[::1]:{}", addr.port()));
    }
    Ok(format!("ws://{bind}"))
}

/// Resolve the hub URL from a `FDHUB_BIND`-style lookup, falling back to the
/// loopback default. The lookup is injected so every branch is testable without
/// mutating process-wide environment state.
pub fn hub_url_from(
    get_bind: impl FnOnce(&str) -> Result<String, std::env::VarError>,
) -> Result<String, NodeError> {
    match get_bind("FDHUB_BIND") {
        Ok(bind) => hub_url(&bind),
        Err(std::env::VarError::NotPresent) => hub_url(protocol::DEFAULT_HUB_BIND),
        Err(error) => Err(NodeError::Address(format!(
            "invalid FDHUB_BIND environment value: {error}"
        ))),
    }
}

/// Open a WebSocket connection to the hub.
pub async fn connect(
    url: &str,
) -> Result<WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>, NodeError> {
    let (stream, _response) = tokio_tungstenite::connect_async(url)
        .await
        .map_err(|error| NodeError::Transport(format!("cannot connect to {url}: {error}")))?;
    Ok(stream)
}

/// Decode and validate a hello acknowledgement frame.
///
/// Keeping this small parser in the library gives tests a stable entry point
/// for the ack contract without depending on the binary's `main` wiring.
pub fn parse_hello_ack(text: &str) -> Result<(), NodeError> {
    let ack: protocol::HelloAck = protocol::decode(text)?;
    if ack.ok {
        Ok(())
    } else {
        Err(NodeError::Transport("hub rejected hello".to_owned()))
    }
}

/// Persistent Hub address written after a successful join.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubConfig {
    pub hub_url: String,
}

fn hub_config_io_error(action: &str, path: &Path, error: std::io::Error) -> NodeError {
    NodeError::Transport(format!("{action} hub config {}: {error}", path.display()))
}

#[cfg(unix)]
fn private_text_open_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true).mode(0o600);
    options
}

#[cfg(not(unix))]
fn private_text_open_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    options
}

#[cfg(unix)]
fn secure_private_text_file(file: &fs::File, path: &Path) -> Result<(), NodeError> {
    file.set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(|error| hub_config_io_error("cannot secure", path, error))
}

#[cfg(not(unix))]
fn secure_private_text_file(_file: &fs::File, _path: &Path) -> Result<(), NodeError> {
    Ok(())
}

fn write_private_text(path: &Path, text: &str) -> Result<(), NodeError> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .map_err(|error| hub_config_io_error("cannot create", parent, error))?;
    let mut file = private_text_open_options()
        .open(path)
        .map_err(|error| hub_config_io_error("cannot write", path, error))?;
    secure_private_text_file(&file, path)?;
    file.write_all(text.as_bytes())
        .map_err(|error| hub_config_io_error("cannot write", path, error))?;
    file.flush()
        .map_err(|error| hub_config_io_error("cannot flush", path, error))?;
    file.sync_all()
        .map_err(|error| hub_config_io_error("cannot sync", path, error))
}

/// Persist the Hub URL next to the device key with owner-only permissions.
pub fn save_hub_config(key_path: &Path, config: &HubConfig) -> Result<(), NodeError> {
    let path = hub_config_path(key_path);
    let value = serde_json::json!({ "hub_url": config.hub_url });
    write_private_text(&path, &value.to_string())
}

fn parse_hub_config_value(value: &serde_json::Value) -> Result<HubConfig, NodeError> {
    let hub_url = value
        .get("hub_url")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| NodeError::Protocol("hub config needs a string hub_url".to_owned()))?;
    Ok(HubConfig {
        hub_url: hub_url.to_owned(),
    })
}

/// Load the Hub URL saved by `fdnode join`; a missing file means first use.
pub fn load_hub_config(key_path: &Path) -> Result<Option<HubConfig>, NodeError> {
    let path = hub_config_path(key_path);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(hub_config_io_error("cannot read", &path, error)),
    };
    let value: serde_json::Value = serde_json::from_str(&text)
        .map_err(|error| NodeError::Protocol(format!("invalid hub config: {error}")))?;
    parse_hub_config_value(&value).map(Some)
}

/// Resolve the sibling `hub.json` for a device key path.
pub fn hub_config_path(key_path: &Path) -> PathBuf {
    match key_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join("hub.json"),
        _ => PathBuf::from("hub.json"),
    }
}

/// Encode a join request through the protocol crate's canonical codec.
pub fn join_frame(token: &str) -> Result<String, NodeError> {
    Ok(protocol::encode(&Command::Join(JoinRequest {
        token: token.to_owned(),
    }))?)
}

/// Decode and validate the Hub's join acknowledgement.
pub fn parse_join_ack(text: &str) -> Result<(), NodeError> {
    let command: Command = protocol::decode(text)?;
    let ack = match command {
        Command::JoinAck(ack) => ack,
        _ => {
            return Err(NodeError::Protocol(
                "expected command=join_ack frame".to_owned(),
            ))
        }
    };
    if ack.ok {
        return Ok(());
    }
    let reason = ack.error.unwrap_or_else(|| "hub rejected join".to_owned());
    Err(NodeError::Transport(reason))
}

/// Wait for the Hub's join acknowledgement with a bounded timeout.
pub async fn perform_join<S>(
    stream: &mut WebSocketStream<S>,
    token: &str,
    timeout: Duration,
) -> Result<(), NodeError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let frame = join_frame(token)?;
    stream
        .send(Message::Text(frame.into()))
        .await
        .map_err(|error| NodeError::Transport(format!("join send failed: {error}")))?;
    join_ack_from_inbound(receive_join_ack(stream, timeout).await?)
}

async fn receive_join_ack<S>(
    stream: &mut WebSocketStream<S>,
    timeout: Duration,
) -> Result<JoinAckReply, NodeError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let ack = tokio::time::timeout(timeout, stream.next())
        .await
        .map_err(|_| NodeError::Transport("timed out waiting for join ack".to_owned()))?;
    classify_join_ack(ack)
}

fn classify_join_ack(
    ack: Option<Result<Message, tokio_tungstenite::tungstenite::Error>>,
) -> Result<JoinAckReply, NodeError> {
    match ack {
        Some(Ok(Message::Text(text))) => Ok(JoinAckReply::Text(text.to_string())),
        Some(Ok(Message::Close(_))) | None => Ok(JoinAckReply::Closed),
        Some(Ok(other)) => Ok(JoinAckReply::Unexpected(other.to_string())),
        Some(Err(error)) => Err(NodeError::Transport(format!("join reply failed: {error}"))),
    }
}

#[derive(Debug)]
enum JoinAckReply {
    Text(String),
    Closed,
    Unexpected(String),
}

fn join_ack_from_inbound(reply: JoinAckReply) -> Result<(), NodeError> {
    match reply {
        JoinAckReply::Text(text) => parse_join_ack(&text),
        JoinAckReply::Closed => Err(NodeError::Transport(
            "hub closed before join ack".to_owned(),
        )),
        JoinAckReply::Unexpected(other) => Err(NodeError::Transport(format!(
            "unexpected join reply: {other}"
        ))),
    }
}

/// Wait for the Hub's hello acknowledgement with a bounded timeout.
///
/// Keeping the wait in the library makes every failure branch testable without
/// depending on the binary's `main` wiring.
pub async fn wait_for_hello_ack<S>(
    stream: &mut WebSocketStream<S>,
    timeout: Duration,
) -> Result<(), NodeError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let ack = tokio::time::timeout(timeout, stream.next())
        .await
        .map_err(|_| NodeError::Transport("timed out waiting for hello ack".to_owned()))?;
    match ack {
        Some(Ok(Message::Text(text))) => parse_hello_ack(&text),
        Some(Ok(Message::Close(_))) | None => Err(NodeError::Transport(
            "hub closed before hello ack".to_owned(),
        )),
        Some(Ok(other)) => Err(NodeError::Transport(format!(
            "unexpected hello reply: {other}"
        ))),
        Some(Err(error)) => Err(NodeError::Transport(format!("hello reply failed: {error}"))),
    }
}

/// Build the signed heartbeat frame sent at each interval tick.
pub fn heartbeat_frame(
    key_pair: &KeyPair,
    capabilities: &[String],
    timestamp: i64,
) -> Result<String, NodeError> {
    let public_key = key_pair.public_key();
    let node_id = identity::node_id(&public_key);
    let fingerprint = identity::fingerprint(&public_key);
    let heartbeat = Heartbeat {
        node_id: node_id.clone(),
        timestamp,
        node_version: env!("CARGO_PKG_VERSION").to_owned(),
        capabilities: capabilities.to_vec(),
        load: Default::default(),
        sessions: Vec::new(),
    };
    let msg = identity::canonical_heartbeat(
        &node_id,
        &fingerprint,
        heartbeat.timestamp,
        &heartbeat.node_version,
        &heartbeat.capabilities,
        &heartbeat.load,
        &heartbeat.sessions,
    );
    let signature = identity::sign(key_pair, msg.as_bytes());
    let packet = HeartbeatPacket {
        heartbeat,
        signature: identity::signature_bytes(&signature),
        public_key: identity::public_key_bytes(&public_key),
    };
    Ok(protocol::encode(&Command::Heartbeat(packet))?)
}

/// Send a heartbeat frame every `interval` until the socket closes.
pub async fn send_heartbeat_loop(
    stream: &mut WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    key_pair: &KeyPair,
    capabilities: &[String],
    interval: Duration,
) -> Result<(), NodeError> {
    loop {
        let frame = heartbeat_frame(key_pair, capabilities, now_millis()?)?;
        if let Err(error) = stream
            .send(Message::Text(frame.into()))
            .await
            .map_err(heartbeat_send_error)
        {
            break Err(error);
        }
        tokio::time::sleep(interval).await;
    }
}

fn scan_report_send_error(error: impl std::fmt::Display) -> NodeError {
    NodeError::Transport(format!("scan report send failed: {error}"))
}

fn heartbeat_send_error(error: impl std::fmt::Display) -> NodeError {
    NodeError::Transport(format!("heartbeat send failed: {error}"))
}

fn inbound_step(
    inbound: Option<Result<Message, tokio_tungstenite::tungstenite::Error>>,
) -> Result<Message, NodeError> {
    match inbound {
        Some(Ok(frame)) => Ok(frame),
        Some(Err(error)) => Err(NodeError::Transport(format!("hub frame failed: {error}"))),
        None => Err(NodeError::Transport("hub closed the session".to_owned())),
    }
}

/// Handle one inbound frame from the Hub. Unknown commands are ignored; a
/// scan request runs synchronously and returns one signed report per agent.
async fn handle_inbound_command<S, E>(
    stream: &mut WebSocketStream<S>,
    frame: Message,
    key_pair: &KeyPair,
    sessions: &mut session::SessionManager,
    tasks: &mut task::TaskRunner<E>,
    current_exe: &Path,
    hub_base: &str,
) -> Result<(), NodeError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    E: task::TaskExecutor,
{
    let text = match frame {
        Message::Text(text) => text,
        Message::Close(_) => return Err(NodeError::Transport("hub closed the session".to_owned())),
        Message::Binary(_) | Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {
            return Ok(())
        }
    };
    let command: Command = match protocol::decode(text.as_str()) {
        Ok(command) => command,
        Err(error) => return Err(NodeError::Protocol(error.to_string())),
    };
    match command {
        Command::ScanAgents(request) => {
            for report in scan_agents(request, key_pair)? {
                let frame = protocol::encode(&Command::AgentScanReport(report))?;
                stream
                    .send(Message::Text(frame.into()))
                    .await
                    .map_err(scan_report_send_error)?;
            }
            Ok(())
        }
        Command::SessionNew {
            session_id,
            agent_bin,
            cwd,
        } => {
            match sessions.new_session(session_id.clone(), cwd, agent_bin) {
                Ok(agent_session_id) => {
                    // Keep the mapping observable without leaking it onto the wire.
                    let _agent_session_id = agent_session_id;
                }
                Err(error) => sessions.record_failure(&session_id, &error),
            }
            Ok(())
        }
        Command::SessionPrompt { session_id, text } => {
            if let Err(error) = sessions.prompt(&session_id, &text) {
                sessions.record_failure(&session_id, &error);
            }
            Ok(())
        }
        Command::SessionCancel { session_id } => {
            if let Err(error) = sessions.cancel(&session_id) {
                sessions.record_failure(&session_id, &error);
            }
            Ok(())
        }
        Command::SessionClose { session_id } => {
            if let Err(error) = sessions.close(&session_id) {
                sessions.record_failure(&session_id, &error);
            }
            Ok(())
        }
        Command::SessionList { agent_id } => {
            // The Hub does not require cwd filtering for the node answer; it
            // caches the raw projection list and applies its own view logic.
            match sessions.list_agent_sessions(None) {
                Ok(listed) => sessions.push_session_list_result(&agent_id, listed),
                Err(error) => sessions.record_list_error(&agent_id, &error),
            }
            Ok(())
        }
        Command::SessionResume {
            session_id,
            agent_id: _,
            agent_session_id,
            cwd,
        } => {
            match sessions.import_session(session_id.clone(), agent_session_id, cwd) {
                // The Hub already owns the Hub-side session id; only local
                // state frames are needed to converge on the imported session.
                Ok(_hub_session_id) => {}
                Err(error) => sessions.record_import_error(&session_id, &error),
            }
            Ok(())
        }
        Command::UpdateRequest {
            version,
            download_url,
            sha256,
        } => {
            // The Hub sends an opaque path such as `/api/node-binary`; resolve
            // it against the connected Hub base before the worker validates
            // the scheme. `run_worker_update` owns the rest of the download
            // pipeline and never exits the process itself.
            update::run_worker_update(&version, &download_url, &sha256, current_exe, hub_base)
                .await?;
            // A successful stage is an intentional worker→supervisor handoff,
            // not a transport error. The main process maps this signal to
            // NODE_UPDATE_EXIT_CODE and exits so the supervisor can replace
            // the binary. `main.rs` owns that process exit side effect.
            Err(NodeError::UpdateStaged)
        }
        Command::TaskAssign(request) => {
            let trusted_node_id = identity::node_id(&key_pair.public_key());
            let (report, bundle) =
                match task::run_assigned_with_bundle(tasks, sessions, &request, &trusted_node_id) {
                    Ok(pair) => pair,
                    Err(error) => (
                        task::failure_report(&request, &trusted_node_id, &error.to_string())?,
                        None,
                    ),
                };
            if let Some(bundle) = bundle {
                let frame = protocol::encode(&Command::TaskBranchBundle(bundle))?;
                stream
                    .send(Message::Text(frame.into()))
                    .await
                    .map_err(|error| {
                        NodeError::Transport(format!("task branch bundle send failed: {error}"))
                    })?;
            }
            let report_frame = protocol::encode(&Command::TaskStateReport(report))?;
            stream
                .send(Message::Text(report_frame.into()))
                .await
                .map_err(|error| {
                    NodeError::Transport(format!("task report send failed: {error}"))
                })?;
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Drain queued session frames onto the Hub socket.
async fn flush_sessions<S>(
    stream: &mut WebSocketStream<S>,
    sessions: &mut session::SessionManager,
) -> Result<(), NodeError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    sessions.poll();
    for command in sessions.take_outbound() {
        let frame = protocol::encode(&command)?;
        stream
            .send(Message::Text(frame.into()))
            .await
            .map_err(session_frame_send_error)?;
    }
    Ok(())
}

fn session_frame_send_error(error: impl std::fmt::Display) -> NodeError {
    NodeError::Transport(format!("session frame send failed: {error}"))
}

/// Run the long-lived node session: send heartbeats on a timer while handling
/// Hub commands from the same socket. The loop stops with a readable error on
/// transport close or protocol failure.
pub async fn run_node_session<S>(
    stream: &mut WebSocketStream<S>,
    key_pair: &KeyPair,
    capabilities: &[String],
    interval: Duration,
    current_exe: &Path,
    hub_base: &str,
) -> Result<(), NodeError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let mut sessions = session::SessionManager::new();
    let mut tasks = task::TaskRunner::new(task::SessionTaskExecutor);
    loop {
        tokio::select! {
            inbound = stream.next() => {
                let frame = inbound_step(inbound)?;
                handle_inbound_command(
                    stream,
                    frame,
                    key_pair,
                    &mut sessions,
                    &mut tasks,
                    current_exe,
                    hub_base,
                )
                .await?;
                flush_sessions(stream, &mut sessions).await?;
            }
            _ = tokio::time::sleep(interval) => {
                let frame = heartbeat_frame(key_pair, capabilities, now_millis()?)?;
                stream
                    .send(Message::Text(frame.into()))
                    .await
                    .map_err(heartbeat_send_error)?;
                flush_sessions(stream, &mut sessions).await?;
            }
        }
    }
}

/// Current Unix time in milliseconds, with a readable error on clock failure.
fn now_millis() -> Result<i64, NodeError> {
    protocol::now_millis().map_err(|error| NodeError::Transport(error.to_string()))
}

// ---------------------------------------------------------------------------
// ACP agent scan (subtask 2)
// ---------------------------------------------------------------------------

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
fn build_agent_support_manifest() -> Vec<AgentSupport> {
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
        use std::os::unix::fs::PermissionsExt;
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
fn path_env() -> String {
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
fn sanitized_environment(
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
    use futures_util::StreamExt;
    use protocol::JoinAckPacket;
    use std::net::TcpListener as StdTcpListener;
    use std::path::PathBuf;
    use tokio::io::{duplex, DuplexStream};
    use tokio::net::TcpListener;
    use tokio_tungstenite::{accept_async, client_async, WebSocketStream};

    #[cfg(unix)]
    fn config_file_mode(path: &std::path::Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .expect("config metadata")
            .permissions()
            .mode()
            & 0o777
    }

    #[cfg(unix)]
    fn make_script_executable(path: &std::path::Path) {
        use std::os::unix::fs::PermissionsExt;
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

    /// Fixture body for a runnable agent on Windows. `cmd.exe` needs `@echo off`
    /// plus a stdin drain for the initialize request the probe writes to the
    /// child; POSIX-only body commands are translated first (see [`cmd_fixture_body`]).
    ///
    /// IMPORTANT: never use `type con` here. `con` is the console device on
    /// Windows and ignores redirected stdin, so with a pipe or `Stdio::null()`
    /// it waits for keyboard input forever (observed as a hung test on the
    /// GitHub `windows-latest` runner). `find /v ""` drains redirected stdin
    /// to EOF and exits, which is what the fixtures need.
    fn windows_script_body(body: &str) -> String {
        format!(
            "@echo off\r\nfind /v \"\" >nul\r\n{}\r\n",
            cmd_fixture_body(body)
        )
    }

    #[cfg(windows)]
    fn script_body(body: &str) -> String {
        windows_script_body(body)
    }

    #[cfg(not(windows))]
    fn script_body(body: &str) -> String {
        format!("#!/bin/sh\n{body}\n")
    }

    /// Fixture body for a long-lived interactive agent that reads JSON-RPC
    /// requests from stdin and answers on stdout. Unlike the scan-probe
    /// fixtures, these must NOT drain stdin before the body runs: the drain
    /// would consume every request and leave the agent silent, which the
    /// Windows runner reports as "no agent initialized" / "does not support
    /// session/list" even though the dispatch logic is correct.
    #[cfg(windows)]
    fn interactive_script_body(body: &str) -> String {
        let normalized = body.replace("\r\n", "\n").replace('\n', "\r\n");
        format!("@echo off\r\n{normalized}\r\n")
    }

    #[cfg(not(windows))]
    fn interactive_script_body(body: &str) -> String {
        format!("#!/bin/sh\n{body}\n")
    }

    /// Translate a POSIX-authored fixture body into equivalent `cmd.exe`
    /// commands. Fixtures are written once in shell syntax and shared by both
    /// platforms; four constructs do not carry over to `cmd.exe`:
    ///   * `head -n 1 >/dev/null; ` reads one stdin line — the Windows wrapper
    ///     already does that with `find /v "" >nul`, so drop it.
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
    fn windows_script_body_drains_stdin_without_console_device() {
        let body = windows_script_body("head -n 1 >/dev/null; echo '{\"ok\":true}'");
        assert!(body.starts_with("@echo off\r\nfind /v \"\" >nul\r\n"));
        assert!(body.contains("echo {\"ok\":true}"));
        // Regression: `type con` reads the console and hangs under a pipe/null
        // stdin on windows-latest; it must never appear in a fixture.
        assert!(!body.contains("type con"), "console device drain hangs");
    }

    #[test]
    fn join_frame_uses_exact_wire_shape() {
        assert_eq!(
            join_frame("t").expect("encoded join"),
            r#"{"command":"join","token":"t"}"#
        );
    }

    #[test]
    fn parse_join_ack_accepts_ok_and_preserves_error_text() {
        let ok = protocol::encode(&Command::JoinAck(JoinAckPacket {
            ok: true,
            error: None,
        }))
        .expect("encode ok ack");
        assert!(
            ok.contains(r#""command":"join_ack""#),
            "join ack wire frame must carry command tag: {ok}"
        );
        parse_join_ack(&ok).expect("ok ack accepted");

        let rejected = protocol::encode(&Command::JoinAck(JoinAckPacket {
            ok: false,
            error: Some("token 无效或已被使用".to_owned()),
        }))
        .expect("encode rejected ack");
        let error = parse_join_ack(&rejected).expect_err("rejected ack");
        assert!(matches!(error, NodeError::Transport(_)));
        assert_eq!(error.to_string(), "token 无效或已被使用");

        let fallback = protocol::encode(&Command::JoinAck(JoinAckPacket {
            ok: false,
            error: None,
        }))
        .expect("encode fallback ack");
        let error = parse_join_ack(&fallback).expect_err("reason fallback");
        assert_eq!(error.to_string(), "hub rejected join");

        let wrong_command = protocol::encode(&Command::Shutdown).expect("encode shutdown");
        let error = parse_join_ack(&wrong_command).expect_err("non-ack command rejected");
        assert!(matches!(error, NodeError::Protocol(_)));
        assert!(error
            .to_string()
            .contains("expected command=join_ack frame"));
    }

    #[test]
    fn hub_config_path_uses_key_directory_or_current_directory() {
        assert_eq!(
            hub_config_path(std::path::Path::new("/tmp/keys/device.key")),
            std::path::PathBuf::from("/tmp/keys/hub.json")
        );
        assert_eq!(
            hub_config_path(std::path::Path::new("device.key")),
            std::path::PathBuf::from("hub.json")
        );
    }

    #[test]
    fn hub_config_round_trip_and_missing_file() {
        let tmp = ScanTmp::new();
        let key = tmp.dir.join("device.key");
        assert_eq!(load_hub_config(&key).expect("missing config"), None);

        let nested = tmp.dir.join("nested").join("keys").join("device.key");
        save_hub_config(
            &nested,
            &HubConfig {
                hub_url: "ws://127.0.0.1:9999".to_owned(),
            },
        )
        .expect("save config");
        let path = hub_config_path(&nested);
        assert!(path.is_file(), "config directory and file must exist");
        #[cfg(unix)]
        assert_eq!(config_file_mode(&path), 0o600);
        assert_eq!(
            load_hub_config(&nested).expect("load config"),
            Some(HubConfig {
                hub_url: "ws://127.0.0.1:9999".to_owned()
            })
        );
    }

    #[test]
    fn hub_config_errors_are_not_swallowed() {
        let tmp = ScanTmp::new();
        let bad_json = tmp.dir.join("hub.json");
        fs::write(&bad_json, "not-json").expect("write bad config");
        let error = load_hub_config(&tmp.dir.join("device.key")).expect_err("invalid json");
        assert!(matches!(error, NodeError::Protocol(_)));

        let wrong_shape = tmp.dir.join("hub.json");
        fs::write(&wrong_shape, r#"{"hub_url":42}"#).expect("write wrong shape");
        let error = load_hub_config(&tmp.dir.join("device.key")).expect_err("invalid shape");
        assert_eq!(error.to_string(), "hub config needs a string hub_url");

        let unreadable = tmp.dir.join("unreadable");
        fs::create_dir_all(unreadable.join("hub.json")).expect("create unreadable config path");
        let error = load_hub_config(&unreadable.join("device.key"))
            .expect_err("directory cannot be read as text");
        assert!(
            error.to_string().contains("cannot read hub config"),
            "actual error: {error}"
        );

        let blocked = tmp.dir.join("blocked").join("keys").join("device.key");
        fs::write(tmp.dir.join("blocked"), "not a directory").expect("block parent");
        let error = save_hub_config(
            &blocked,
            &HubConfig {
                hub_url: "ws://127.0.0.1:1".to_owned(),
            },
        )
        .expect_err("directory creation must fail");
        assert!(error.to_string().contains("cannot create hub config"));
    }

    #[test]
    fn parse_hello_ack_accepts_ok_true() {
        let text = protocol::encode(&protocol::HelloAck { ok: true }).expect("encode ack");
        parse_hello_ack(&text).expect("ack accepted");
    }

    #[test]
    fn parse_hello_ack_rejects_ok_false() {
        let text = protocol::encode(&protocol::HelloAck { ok: false }).expect("encode ack");
        let error = parse_hello_ack(&text).expect_err("ack rejected");
        assert_eq!(error.to_string(), "hub rejected hello");
    }

    #[test]
    fn parse_hello_ack_rejects_invalid_json() {
        let error = parse_hello_ack("not-json").expect_err("invalid ack");
        assert!(matches!(error, NodeError::Protocol(_)));
    }

    #[test]
    fn build_hello_produces_verifiable_signature() {
        let key_pair = KeyPair::generate();
        let capabilities = vec!["acp".to_owned(), "session/list".to_owned()];
        let packet = build_hello(&key_pair, capabilities.clone()).expect("build hello");
        let vk = key_pair.public_key();
        assert_eq!(packet.hello.node_id, identity::node_id(&vk));
        assert_eq!(packet.hello.fingerprint, identity::fingerprint(&vk));
        assert_eq!(packet.hello.capabilities, capabilities);
        assert_eq!(packet.public_key.len(), 32);
        assert_eq!(packet.signature.len(), 64);
        let verified = identity::verify_hello(
            &packet.public_key,
            &packet.signature,
            &packet.hello.node_id,
            &packet.hello.fingerprint,
            &packet.hello.capabilities,
        )
        .expect("verify hello");
        assert!(verified);
    }

    #[test]
    fn hub_url_validates_bind_address() {
        let url = hub_url("127.0.0.1:8080").expect("valid url");
        assert_eq!(url, "ws://127.0.0.1:8080");
        assert_eq!(hub_url("[::1]:9000").expect("ipv6 url"), "ws://[::1]:9000");
        assert_eq!(
            hub_url("0.0.0.0:8080").expect("ipv4 wildcard"),
            "ws://127.0.0.1:8080"
        );
        assert_eq!(
            hub_url("[::]:8080").expect("ipv6 wildcard"),
            "ws://[::1]:8080"
        );
        let error = hub_url("not-an-address").expect_err("invalid bind");
        assert!(error.to_string().contains("invalid hub bind"));
    }

    #[test]
    fn hub_url_from_uses_env_bind() {
        let url = hub_url_from(|_| Ok("127.0.0.1:9001".to_owned())).expect("env bind url");
        assert_eq!(url, "ws://127.0.0.1:9001");
        let url = hub_url_from(|_| Ok("0.0.0.0:9001".to_owned())).expect("wildcard env bind url");
        assert_eq!(url, "ws://127.0.0.1:9001");
    }

    #[test]
    fn hub_url_from_defaults_when_env_is_absent() {
        let url = hub_url_from(|_| Err(std::env::VarError::NotPresent)).expect("default url");
        assert_eq!(url, "ws://127.0.0.1:8080");
    }

    #[test]
    fn hub_url_from_reports_non_unicode_env_value() {
        let error = hub_url_from(|_| Err(std::env::VarError::NotUnicode("\u{FFFD}".into())))
            .expect_err("invalid env value");
        assert!(error
            .to_string()
            .contains("invalid FDHUB_BIND environment value"));
    }

    #[test]
    fn heartbeat_frame_round_trips_as_signed_command() {
        let key_pair = KeyPair::generate();
        let capabilities = vec!["acp".to_owned()];
        let frame = heartbeat_frame(&key_pair, &capabilities, 1234).expect("heartbeat frame");
        let packet: HeartbeatPacket = protocol::decode(&frame).expect("decode heartbeat frame");
        assert_eq!(
            packet.heartbeat.node_id,
            identity::node_id(&key_pair.public_key())
        );
        assert_eq!(packet.heartbeat.timestamp, 1234);
        assert_eq!(packet.heartbeat.node_version, env!("CARGO_PKG_VERSION"));
        assert_eq!(packet.heartbeat.capabilities, capabilities);
        assert_eq!(packet.heartbeat.load, serde_json::Value::Null);
        assert!(packet.heartbeat.sessions.is_empty());
        assert_eq!(packet.public_key.len(), 32);
        assert_eq!(packet.signature.len(), 64);
        let verified = identity::verify_heartbeat_claim(&identity::HeartbeatClaim {
            public_key_bytes: &packet.public_key,
            signature_bytes: &packet.signature,
            claimed_node_id: &packet.heartbeat.node_id,
            timestamp: packet.heartbeat.timestamp,
            node_version: &packet.heartbeat.node_version,
            capabilities: &packet.heartbeat.capabilities,
            load: &packet.heartbeat.load,
            sessions: &packet.heartbeat.sessions,
        })
        .expect("verify heartbeat");
        assert!(verified);
    }

    #[tokio::test]
    async fn connect_returns_error_for_closed_port() {
        let listener = StdTcpListener::bind("127.0.0.1:0").expect("bind probe");
        let port = listener.local_addr().expect("local addr").port();
        drop(listener);
        let url = format!("ws://127.0.0.1:{port}");
        let error = connect(&url).await.expect_err("connect must fail");
        assert!(error
            .to_string()
            .contains(&format!("cannot connect to {url}")));
    }

    #[tokio::test]
    async fn connect_and_heartbeat_loop_send_frames() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind websocket listener");
        let url = format!("ws://{}", listener.local_addr().expect("local addr"));
        let key_pair = KeyPair::generate();
        let capabilities = vec!["acp".to_owned(), "session/list".to_owned()];

        let (client, server) = tokio::join!(connect(&url), async {
            let (tcp, _) = listener.accept().await.expect("accept client");
            tokio_tungstenite::accept_async(tcp)
                .await
                .expect("websocket handshake")
        });
        let mut client = client.expect("connect to live listener");
        let mut server = server;

        let loop_keys = key_pair.clone();
        let loop_caps = capabilities.clone();
        let handle = tokio::spawn(async move {
            send_heartbeat_loop(
                &mut client,
                &loop_keys,
                &loop_caps,
                Duration::from_millis(20),
            )
            .await
        });

        for _ in 0..2 {
            let frame = tokio::time::timeout(Duration::from_secs(5), server.next())
                .await
                .expect("heartbeat must arrive")
                .expect("server stream must stay open")
                .expect("websocket frame must be valid")
                .into_text()
                .expect("heartbeat frame must be text");
            let packet: HeartbeatPacket =
                protocol::decode(frame.as_str()).expect("decode heartbeat frame");
            assert_eq!(
                packet.heartbeat.node_id,
                identity::node_id(&key_pair.public_key())
            );
            assert_eq!(packet.heartbeat.capabilities, capabilities);
            assert_eq!(packet.heartbeat.node_version, env!("CARGO_PKG_VERSION"));
            assert!(packet.heartbeat.timestamp > 1_600_000_000_000);
            assert_eq!(packet.public_key.len(), 32);
            assert_eq!(packet.signature.len(), 64);
        }

        drop(server);
        let result = tokio::time::timeout(Duration::from_secs(5), handle)
            .await
            .expect("heartbeat loop must stop after the socket closes")
            .expect("heartbeat task must not panic");
        assert!(result.is_err());
    }

    // The worker update branch needs an executable path and a Hub base; tests
    // use a throwaway path and loopback base because no update frame is sent.
    fn test_update_context() -> (PathBuf, &'static str) {
        (PathBuf::from("/tmp/fdnode-test"), "http://127.0.0.1:1")
    }

    #[tokio::test]
    async fn run_node_session_answers_hub_scan_and_stops_on_close() {
        let (mut node, mut hub) = ack_pair().await;
        let (test_exe, test_hub) = test_update_context();
        let tmp = ScanTmp::new();
        let bin = tmp.write_script(
            "hub-agent",
            &format!("head -n 1 >/dev/null; echo '{}'", READY_RESPONSE),
        );
        let key_pair = KeyPair::generate();
        let request = Command::ScanAgents(ScanAgentsRequest {
            agent_id: "hub-scan".to_owned(),
            bin: Some(bin.clone()),
        });
        let frame = protocol::encode(&request).expect("encode scan request");
        hub.send(Message::Text(frame.into()))
            .await
            .expect("send scan request");

        let session_keys = key_pair.clone();
        let session = tokio::spawn(async move {
            run_node_session(
                &mut node,
                &session_keys,
                &["acp".to_owned()],
                Duration::from_secs(3600),
                &test_exe,
                test_hub,
            )
            .await
        });

        let reply = tokio::time::timeout(Duration::from_secs(5), hub.next())
            .await
            .expect("scan report must arrive")
            .expect("session stream must stay open")
            .expect("valid frame")
            .into_text()
            .expect("scan report text");
        let report: AgentScanReportPacket =
            protocol::decode(reply.as_str()).expect("scan report packet");
        assert_eq!(report.state, AgentState::Ready);
        assert_eq!(report.detected_bin.as_deref(), Some(bin.as_str()));
        assert_eq!(report.agent_id, "hub-scan");
        assert_eq!(report.node_id, identity::node_id(&key_pair.public_key()));

        drop(hub);
        let result = tokio::time::timeout(Duration::from_secs(5), session)
            .await
            .expect("session must stop after close")
            .expect("session task must not panic");
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn update_request_dispatch_routes_to_worker_update() {
        // An unsafe URL exercises the branch without any network access: the
        // worker rejects it before attempting a download.
        let (mut node, _hub) = ack_pair().await;
        let key_pair = KeyPair::generate();
        let mut sessions = session::SessionManager::new();
        let (test_exe, test_hub) = test_update_context();
        let frame = protocol::encode(&Command::UpdateRequest {
            version: "0.9.0".to_owned(),
            download_url: "file:///etc/passwd".to_owned(),
            sha256: "x-sha256".to_owned(),
        })
        .expect("encode UpdateRequest");
        let error = handle_inbound_command(
            &mut node,
            Message::Text(frame.into()),
            &key_pair,
            &mut sessions,
            &mut task::TaskRunner::new(task::SessionTaskExecutor),
            &test_exe,
            test_hub,
        )
        .await
        .expect_err("unsafe update URL rejected");
        assert!(error.to_string().contains("unsafe update download URL"));
    }

    #[tokio::test]
    async fn update_request_success_signals_worker_handoff() {
        use sha2::{Digest, Sha256};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let (mut node, _hub) = ack_pair().await;
        let key_pair = KeyPair::generate();
        let mut sessions = session::SessionManager::new();
        let tmp = ScanTmp::new();
        let exe = tmp.dir.join("fdnode");
        fs::write(&exe, b"old fdnode").expect("write fake exe");
        let body = b"new fdnode";
        let digest = hex::encode(Sha256::digest(body));
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind fake update hub");
        let url = format!(
            "http://{}",
            listener.local_addr().expect("listener address")
        );
        let response_digest = digest.clone();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept update request");
            let mut request = vec![0u8; 4096];
            let used = socket.read(&mut request).await.expect("read request");
            assert!(used > 0, "request must not be empty");
            let headers = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nX-SHA256: {}\r\nConnection: close\r\n\r\n",
                body.len(),
                response_digest
            );
            socket
                .write_all(headers.as_bytes())
                .await
                .expect("write headers");
            socket.write_all(body).await.expect("write body");
            socket.flush().await.expect("flush response");
        });
        let frame = protocol::encode(&Command::UpdateRequest {
            version: "0.9.0".to_owned(),
            download_url: url,
            sha256: digest,
        })
        .expect("encode UpdateRequest");
        let error = handle_inbound_command(
            &mut node,
            Message::Text(frame.into()),
            &key_pair,
            &mut sessions,
            &mut task::TaskRunner::new(task::SessionTaskExecutor),
            &exe,
            "http://127.0.0.1:1",
        )
        .await
        .expect_err("successful stage must hand off to supervisor");
        assert!(matches!(error, NodeError::UpdateStaged));
        assert_eq!(error.to_string(), "node update staged; supervisor handoff");
        server.await.expect("fake hub task");
    }

    #[test]
    fn inbound_step_maps_close_error_and_none_distinctly() {
        let text = protocol::encode(&Command::Shutdown).expect("encode shutdown");
        let frame = inbound_step(Some(Ok(Message::Text(text.into())))).expect("text frame");
        assert!(matches!(frame, Message::Text(_)));
        let error = inbound_step(Some(Err(
            tokio_tungstenite::tungstenite::Error::ConnectionClosed,
        )))
        .expect_err("transport error");
        assert!(error.to_string().contains("hub frame failed"));
        let error = inbound_step(None).expect_err("stream end");
        assert_eq!(error.to_string(), "hub closed the session");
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

    #[test]
    fn send_error_helpers_preserve_context() {
        let scan = scan_report_send_error("closed");
        assert_eq!(scan.to_string(), "scan report send failed: closed");
        let heartbeat = heartbeat_send_error("closed");
        assert_eq!(heartbeat.to_string(), "heartbeat send failed: closed");
    }

    #[tokio::test]
    async fn run_node_session_handles_close_frame_and_non_text_frames() {
        let (mut node, mut hub) = ack_pair().await;
        let (test_exe, test_hub) = test_update_context();
        let key_pair = KeyPair::generate();
        hub.send(Message::Binary(
            tokio_tungstenite::tungstenite::Bytes::from_static(&[1, 2, 3]),
        ))
        .await
        .expect("send binary frame");
        hub.send(Message::Close(None))
            .await
            .expect("send close frame");
        let error = run_node_session(
            &mut node,
            &key_pair,
            &["acp".to_owned()],
            Duration::from_secs(3600),
            &test_exe,
            test_hub,
        )
        .await
        .expect_err("close frame stops session");
        assert_eq!(error.to_string(), "hub closed the session");
    }

    #[tokio::test]
    async fn run_node_session_reports_invalid_command() {
        let (mut node, mut hub) = ack_pair().await;
        let (test_exe, test_hub) = test_update_context();
        hub.send(Message::Text("not-json".into()))
            .await
            .expect("send invalid command");
        let error = run_node_session(
            &mut node,
            &KeyPair::generate(),
            &["acp".to_owned()],
            Duration::from_secs(3600),
            &test_exe,
            test_hub,
        )
        .await
        .expect_err("invalid command stops session");
        assert!(matches!(error, NodeError::Protocol(_)));
    }

    #[tokio::test]
    async fn run_node_session_ignores_unknown_command() {
        let (mut node, mut hub) = ack_pair().await;
        let (test_exe, test_hub) = test_update_context();
        let frame = protocol::encode(&Command::Shutdown).expect("encode unknown command");
        hub.send(Message::Text(frame.into()))
            .await
            .expect("send unknown command");
        hub.send(Message::Close(None))
            .await
            .expect("send close frame");
        let error = run_node_session(
            &mut node,
            &KeyPair::generate(),
            &["acp".to_owned()],
            Duration::from_secs(3600),
            &test_exe,
            test_hub,
        )
        .await
        .expect_err("close stops session after ignored command");
        assert_eq!(error.to_string(), "hub closed the session");
    }

    #[tokio::test]
    async fn run_node_session_sends_heartbeat_on_interval() {
        let (mut node, mut hub) = ack_pair().await;
        let (test_exe, test_hub) = test_update_context();
        let key_pair = KeyPair::generate();
        let session_keys = key_pair.clone();
        let session = tokio::spawn(async move {
            run_node_session(
                &mut node,
                &session_keys,
                &["acp".to_owned()],
                Duration::from_millis(20),
                &test_exe,
                test_hub,
            )
            .await
        });
        let frame = tokio::time::timeout(Duration::from_secs(5), hub.next())
            .await
            .expect("heartbeat must arrive")
            .expect("session stream must stay open")
            .expect("valid frame")
            .into_text()
            .expect("heartbeat text");
        let packet: HeartbeatPacket = protocol::decode(frame.as_str()).expect("heartbeat packet");
        assert_eq!(
            packet.heartbeat.node_id,
            identity::node_id(&key_pair.public_key())
        );
        drop(hub);
        let result = tokio::time::timeout(Duration::from_secs(5), session)
            .await
            .expect("session must stop")
            .expect("task must not panic");
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn run_node_session_returns_error_when_hub_stops_reading() {
        let (mut node, hub) = ack_pair().await;
        let (test_exe, test_hub) = test_update_context();
        drop(hub);
        let error = run_node_session(
            &mut node,
            &KeyPair::generate(),
            &["acp".to_owned()],
            Duration::from_secs(3600),
            &test_exe,
            test_hub,
        )
        .await
        .expect_err("closed socket stops session");
        assert!(
            error.to_string().contains("hub frame failed")
                || error.to_string() == "hub closed the session"
        );
    }

    async fn ack_pair() -> (WebSocketStream<DuplexStream>, WebSocketStream<DuplexStream>) {
        let (client_raw, server_raw) = duplex(4096);
        let (client_res, server_res) = tokio::join!(
            client_async("ws://localhost/", client_raw),
            accept_async(server_raw)
        );
        let (client, _) = client_res.expect("client websocket handshake");
        let server = server_res.expect("server websocket handshake");
        (client, server)
    }

    #[tokio::test]
    async fn wait_for_hello_ack_accepts_typed_ok() {
        let (mut client, mut server) = ack_pair().await;
        let text = protocol::encode(&protocol::HelloAck { ok: true }).expect("encode ack");
        server
            .send(Message::Text(text.into()))
            .await
            .expect("send ack");
        wait_for_hello_ack(&mut client, Duration::from_secs(2))
            .await
            .expect("ack accepted");
    }

    #[tokio::test]
    async fn wait_for_hello_ack_rejects_unexpected_binary() {
        let (mut client, mut server) = ack_pair().await;
        server
            .send(Message::Binary(
                tokio_tungstenite::tungstenite::Bytes::from_static(&[1, 2, 3]),
            ))
            .await
            .expect("send binary reply");
        let error = wait_for_hello_ack(&mut client, Duration::from_secs(2))
            .await
            .expect_err("binary reply rejected");
        assert!(error.to_string().starts_with("unexpected hello reply"));
    }

    #[tokio::test]
    async fn wait_for_hello_ack_rejects_ok_false() {
        let (mut client, mut server) = ack_pair().await;
        let text = protocol::encode(&protocol::HelloAck { ok: false }).expect("encode ack");
        server
            .send(Message::Text(text.into()))
            .await
            .expect("send ack");
        let error = wait_for_hello_ack(&mut client, Duration::from_secs(2))
            .await
            .expect_err("ack rejected");
        assert_eq!(error.to_string(), "hub rejected hello");
    }

    #[tokio::test]
    async fn wait_for_hello_ack_times_out() {
        let (mut client, _server) = ack_pair().await;
        let error = wait_for_hello_ack(&mut client, Duration::from_millis(20))
            .await
            .expect_err("timeout");
        assert_eq!(error.to_string(), "timed out waiting for hello ack");
    }

    #[tokio::test]
    async fn wait_for_hello_ack_rejects_closed_connection() {
        let (mut client, mut server) = ack_pair().await;
        server
            .send(Message::Close(None))
            .await
            .expect("send close frame");
        let error = wait_for_hello_ack(&mut client, Duration::from_secs(2))
            .await
            .expect_err("closed before ack");
        assert_eq!(error.to_string(), "hub closed before hello ack");
    }

    #[tokio::test]
    async fn wait_for_hello_ack_rejects_transport_error() {
        let (mut client, server) = ack_pair().await;
        drop(server);
        let error = wait_for_hello_ack(&mut client, Duration::from_secs(2))
            .await
            .expect_err("transport error");
        assert!(error.to_string().starts_with("hello reply failed"));
    }

    #[tokio::test]
    async fn perform_join_sends_join_and_accepts_ok_ack() {
        let (mut client, mut server) = ack_pair().await;
        let ack = protocol::encode(&Command::JoinAck(JoinAckPacket {
            ok: true,
            error: None,
        }))
        .expect("encode ack");
        assert!(
            ack.contains(r#""command":"join_ack""#),
            "join ack wire frame must carry command tag: {ack}"
        );
        let (result, ()) = tokio::join!(
            perform_join(&mut client, "join-token", Duration::from_secs(2)),
            async {
                let frame = server
                    .next()
                    .await
                    .expect("frame")
                    .expect("valid frame")
                    .into_text()
                    .expect("text frame");
                assert_eq!(frame, r#"{"command":"join","token":"join-token"}"#);
                server
                    .send(Message::Text(ack.into()))
                    .await
                    .expect("send ack");
            }
        );
        result.expect("join accepted");
    }

    #[tokio::test]
    async fn perform_join_reports_not_ok_ack() {
        let (mut client, mut server) = ack_pair().await;
        let ack = protocol::encode(&Command::JoinAck(JoinAckPacket {
            ok: false,
            error: Some("invalid or used join token".to_owned()),
        }))
        .expect("encode ack");
        let (result, ()) = tokio::join!(
            perform_join(&mut client, "bad-token", Duration::from_secs(2)),
            async {
                server.next().await.expect("frame").expect("valid frame");
                server
                    .send(Message::Text(ack.into()))
                    .await
                    .expect("send ack");
            }
        );
        let error = result.expect_err("join rejected");
        assert_eq!(error.to_string(), "invalid or used join token");
    }

    #[tokio::test]
    async fn perform_join_times_out_without_ack() {
        let (mut client, _server) = ack_pair().await;
        let error = perform_join(&mut client, "token", Duration::from_millis(20))
            .await
            .expect_err("timeout");
        assert_eq!(error.to_string(), "timed out waiting for join ack");
    }

    #[test]
    fn join_ack_inbound_maps_distinct_replies() {
        let text = protocol::encode(&Command::JoinAck(JoinAckPacket {
            ok: true,
            error: None,
        }))
        .expect("encode ack");
        join_ack_from_inbound(JoinAckReply::Text(text)).expect("text ack");
        let closed = join_ack_from_inbound(JoinAckReply::Closed).expect_err("closed");
        assert_eq!(closed.to_string(), "hub closed before join ack");
        let unexpected = join_ack_from_inbound(JoinAckReply::Unexpected("binary".to_owned()))
            .expect_err("unexpected frame");
        assert_eq!(unexpected.to_string(), "unexpected join reply: binary");
    }

    #[test]
    fn classify_join_ack_maps_every_inbound_shape() {
        let text = protocol::encode(&Command::JoinAck(JoinAckPacket {
            ok: true,
            error: None,
        }))
        .expect("encode ack");
        let text = classify_join_ack(Some(Ok(Message::Text(text.into())))).expect("text ack");
        assert!(matches!(text, JoinAckReply::Text(_)));
        let closed = classify_join_ack(Some(Ok(Message::Close(None)))).expect("close frame");
        assert!(matches!(closed, JoinAckReply::Closed));
        let none = classify_join_ack(None).expect("stream end");
        assert!(matches!(none, JoinAckReply::Closed));
        let unexpected =
            classify_join_ack(Some(Ok(Message::Binary(vec![1, 2].into())))).expect("binary frame");
        assert!(matches!(unexpected, JoinAckReply::Unexpected(_)));
        let error = classify_join_ack(Some(Err(
            tokio_tungstenite::tungstenite::Error::ConnectionClosed,
        )))
        .expect_err("transport error");
        assert!(
            error.to_string().starts_with("join reply failed"),
            "actual error: {error}"
        );
    }

    #[tokio::test]
    async fn perform_join_reports_transport_error() {
        let (mut client, server) = ack_pair().await;
        drop(server);
        let error = perform_join(&mut client, "token", Duration::from_secs(2))
            .await
            .expect_err("transport error");
        assert!(
            error.to_string().starts_with("join send failed")
                || error.to_string().starts_with("join reply failed"),
            "actual error: {}",
            error
        );
    }

    #[tokio::test]
    async fn handshake_helper_sends_hello_and_parses_typed_ack() {
        let key_pair = KeyPair::generate();
        let capabilities = vec!["acp".to_owned()];
        let packet = build_hello(&key_pair, capabilities.clone()).expect("build hello");
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind websocket listener");
        let url = format!("ws://{}", listener.local_addr().expect("local addr"));
        let ack_text = protocol::encode(&protocol::HelloAck { ok: true }).expect("encode ack");
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.expect("accept");
            let mut ws = accept_async(tcp).await.expect("handshake");
            let incoming = ws
                .next()
                .await
                .expect("frame")
                .expect("valid frame")
                .into_text()
                .expect("text");
            let decoded: protocol::HelloPacket = protocol::decode(&incoming).expect("hello frame");
            ws.send(Message::Text(ack_text.into()))
                .await
                .expect("send ack");
            decoded
        });
        let mut stream = connect(&url).await.expect("connect");
        let hello_frame = protocol::encode(&Command::Hello(packet.clone())).expect("encode hello");
        stream
            .send(Message::Text(hello_frame.into()))
            .await
            .expect("send hello");
        let reply = tokio::time::timeout(Duration::from_secs(5), stream.next())
            .await
            .expect("ack timeout")
            .expect("ack frame")
            .expect("valid frame")
            .into_text()
            .expect("ack text");
        parse_hello_ack(&reply).expect("ack ok");
        let received = server.await.expect("server task");
        assert_eq!(received, packet);
    }

    #[test]
    fn node_error_conversions_and_display_are_readable() {
        let error: NodeError = protocol::decode::<Command>("bad")
            .expect_err("decode fails")
            .into();
        assert!(!error.to_string().is_empty());
        let identity_error: NodeError = identity::verifying_key_from_bytes(&[0u8; 2])
            .expect_err("invalid key")
            .into();
        assert_eq!(identity_error.to_string(), "invalid Ed25519 public key");
        for error in [
            NodeError::Identity("identity".into()),
            NodeError::Address("address".into()),
            NodeError::Transport("transport".into()),
        ] {
            assert!(!error.to_string().is_empty());
        }
    }

    #[test]
    fn now_millis_returns_positive_epoch_millis() {
        let now = now_millis().expect("system clock");
        assert!(now > 1_600_000_000_000);
    }

    // -----------------------------------------------------------------------
    // Agent scan tests (subtask 2)
    // -----------------------------------------------------------------------

    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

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

        /// Write an interactive mock agent that keeps stdin available.
        fn write_interactive_script(&self, name: &str, body: &str) -> String {
            let path = self.dir.join(script_name(name));
            fs::write(&path, interactive_script_body(body)).expect("write script");
            make_script_executable(&path);
            path.to_string_lossy().into_owned()
        }

        fn path(&self) -> String {
            self.dir.to_string_lossy().into_owned()
        }
    }

    impl Drop for ScanTmp {
        fn drop(&mut self) {
            let _removed = fs::remove_dir_all(&self.dir);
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
        assert!(result
            .note
            .as_deref()
            .unwrap_or("")
            .contains("initialize deadline"));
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

    // ---- v0.8.0 subtask3: list / import dispatch ----

    const IMPORT_INIT_RESULT: &str = r#"{"protocolVersion":1,"agentCapabilities":{"loadSession":false,"promptCapabilities":{},"sessionCapabilities":{"list":{},"resume":{}},"mcpCapabilities":{},"auth":{}},"authMethods":[],"agentInfo":null,"_meta":null}"#;

    const EMPTY_CAPS_INIT: &str = r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":false,"promptCapabilities":{},"sessionCapabilities":{},"mcpCapabilities":{},"auth":{}},"authMethods":[],"agentInfo":null,"_meta":null}}"#;
    const NEW_SESSION_RESULT: &str = r#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"agent-1"}}"#;

    /// Mock agent that initializes with empty `sessionCapabilities` and answers
    /// `session/new`, used to prove the node refuses list/resume with a readable
    /// message when the agent did not advertise the capability.
    fn empty_caps_script_body() -> String {
        #[cfg(windows)]
        {
            format!(
                ":loop\r\nset \"line=\"\r\nset /p \"line=\"\r\nif not defined line exit /b 0\r\necho(%line%|findstr /c:initialize >nul && echo {INIT}\r\necho(%line%|findstr /c:\"session/new\" >nul && echo {NEW}\r\ngoto :loop",
                INIT = EMPTY_CAPS_INIT,
                NEW = NEW_SESSION_RESULT,
            )
        }
        #[cfg(not(windows))]
        {
            format!(
                "while IFS= read -r line; do\n  case \"$line\" in\n    *'\"id\":1'*) printf '%s\\n' '{INIT}' ;;\n    *'\"id\":2'*) printf '%s\\n' '{NEW}' ;;\n  esac\ndone",
                INIT = EMPTY_CAPS_INIT,
                NEW = NEW_SESSION_RESULT,
            )
        }
    }

    fn import_script_body(list_response: &str, resume_response: &str) -> String {
        #[cfg(windows)]
        {
            r#":loop
set "line="
set /p "line="
if not defined line exit /b 0
echo(%line%|findstr /c:initialize >nul && echo {"jsonrpc":"2.0","id":1,"result":@INIT@}
echo(%line%|findstr /c:"session/new" >nul && echo {"jsonrpc":"2.0","id":2,"result":{"sessionId":"agent-1"}}
echo(%line%|findstr /c:"session/list" >nul && echo {"jsonrpc":"2.0","id":9223372036854775806,@LIST@}
echo(%line%|findstr /c:"session/resume" >nul && echo {"jsonrpc":"2.0","id":2,@RESUME@}
goto :loop"#
            .replace("@INIT@", IMPORT_INIT_RESULT)
            .replace("@LIST@", list_response)
            .replace("@RESUME@", resume_response)
        }
        #[cfg(not(windows))]
        {
            r#"
while IFS= read -r line; do
  case "$line" in
    *'"id":1'*) printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":@INIT@}' ;;
    *'"method":"session/new"'*) printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"agent-1"}}' ;;
    *'"method":"session/list"'*) printf '%s\n' '{"jsonrpc":"2.0","id":9223372036854775806,@LIST@}' ;;
    *'"method":"session/resume"'*) printf '%s\n' '{"jsonrpc":"2.0","id":2,@RESUME@}' ;;
  esac
done
"#
        .replace("@INIT@", IMPORT_INIT_RESULT)
        .replace("@LIST@", list_response)
        .replace("@RESUME@", resume_response)
        }
    }

    async fn collect_session_commands(hub: &mut WebSocketStream<DuplexStream>) -> Vec<Command> {
        let mut commands = Vec::new();
        while let Ok(Some(Ok(Message::Text(text)))) =
            tokio::time::timeout(Duration::from_millis(200), hub.next()).await
        {
            if let Ok(command) = protocol::decode::<Command>(text.as_str()) {
                commands.push(command);
            }
        }
        commands
    }

    #[tokio::test]
    async fn session_list_dispatch_returns_hub_internal_result_frame() {
        let (mut node, mut hub) = ack_pair().await;
        let (test_exe, test_hub) = test_update_context();
        let key_pair = KeyPair::generate();
        let tmp = ScanTmp::new();
        let script = tmp.write_interactive_script(
            "list-agent",
            &import_script_body(
                r#""result":{"sessions":[{"sessionId":"s-work","cwd":"/work"}]}"#,
                r#""result":{"sessionId":"agent-2"}"#,
            ),
        );
        let mut sessions = session::SessionManager::new();
        let new_frame = protocol::encode(&Command::SessionNew {
            session_id: "s1".to_owned(),
            agent_bin: script,
            cwd: tmp.path(),
        })
        .expect("encode SessionNew");
        handle_inbound_command(
            &mut node,
            Message::Text(new_frame.into()),
            &key_pair,
            &mut sessions,
            &mut task::TaskRunner::new(task::SessionTaskExecutor),
            &test_exe,
            test_hub,
        )
        .await
        .expect("dispatch SessionNew");
        flush_sessions(&mut node, &mut sessions)
            .await
            .expect("drain initial state");
        let _ = collect_session_commands(&mut hub).await;

        let list_frame = protocol::encode(&Command::SessionList {
            agent_id: "agent-9".to_owned(),
        })
        .expect("encode SessionList");
        handle_inbound_command(
            &mut node,
            Message::Text(list_frame.into()),
            &key_pair,
            &mut sessions,
            &mut task::TaskRunner::new(task::SessionTaskExecutor),
            &test_exe,
            test_hub,
        )
        .await
        .expect("dispatch SessionList");
        flush_sessions(&mut node, &mut sessions)
            .await
            .expect("flush list result");
        let commands = collect_session_commands(&mut hub).await;
        assert_eq!(
            commands,
            vec![Command::SessionEvent {
                session_id: "agent-9".to_owned(),
                seq: 0,
                kind: "session_list_result".to_owned(),
                payload_json: r#"[{"sessionId":"s-work","cwd":"/work"}]"#.to_owned(),
                fd_started_at: None,
                fd_finished_at: None,
            }],
            "list result must use the Hub-internal frame contract: {commands:?}"
        );
    }

    #[tokio::test]
    async fn session_list_dispatch_without_capability_reports_readable_error() {
        let (mut node, mut hub) = ack_pair().await;
        let (test_exe, test_hub) = test_update_context();
        let key_pair = KeyPair::generate();
        let tmp = ScanTmp::new();
        let script = tmp.write_interactive_script("no-list-agent", &empty_caps_script_body());
        let mut sessions = session::SessionManager::new();
        for command in [
            Command::SessionNew {
                session_id: "s1".to_owned(),
                agent_bin: script.clone(),
                cwd: tmp.path(),
            },
            Command::SessionList {
                agent_id: "agent-9".to_owned(),
            },
        ] {
            let frame = protocol::encode(&command).expect("encode command");
            handle_inbound_command(
                &mut node,
                Message::Text(frame.into()),
                &key_pair,
                &mut sessions,
                &mut task::TaskRunner::new(task::SessionTaskExecutor),
                &test_exe,
                test_hub,
            )
            .await
            .expect("dispatch command");
        }
        flush_sessions(&mut node, &mut sessions)
            .await
            .expect("flush error");
        let commands = collect_session_commands(&mut hub).await;
        assert!(
            commands.iter().any(|command| matches!(
                command,
                Command::SessionEvent { session_id, kind, payload_json, .. }
                    if session_id == "agent-9"
                        && kind == "session_list_error"
                        && payload_json.contains("does not support session/list")
            )),
            "missing capability must be readable: {commands:?}"
        );
    }

    #[tokio::test]
    async fn session_resume_dispatch_emits_state_without_result_frame() {
        let (mut node, mut hub) = ack_pair().await;
        let (test_exe, test_hub) = test_update_context();
        let key_pair = KeyPair::generate();
        let tmp = ScanTmp::new();
        let script = tmp.write_interactive_script(
            "resume-agent",
            &import_script_body(
                r#""result":{"sessions":[]}"#,
                r#""result":{"sessionId":"agent-2"}"#,
            ),
        );
        let mut sessions = session::SessionManager::new();
        let new_frame = protocol::encode(&Command::SessionNew {
            session_id: "s1".to_owned(),
            agent_bin: script,
            cwd: tmp.path(),
        })
        .expect("encode SessionNew");
        handle_inbound_command(
            &mut node,
            Message::Text(new_frame.into()),
            &key_pair,
            &mut sessions,
            &mut task::TaskRunner::new(task::SessionTaskExecutor),
            &test_exe,
            test_hub,
        )
        .await
        .expect("dispatch SessionNew");
        flush_sessions(&mut node, &mut sessions)
            .await
            .expect("drain initial state");
        let _ = collect_session_commands(&mut hub).await;

        let resume_frame = protocol::encode(&Command::SessionResume {
            session_id: "hub-resume-1".to_owned(),
            agent_id: "agent-9".to_owned(),
            agent_session_id: "agent-external".to_owned(),
            cwd: Some(tmp.path()),
        })
        .expect("encode SessionResume");
        handle_inbound_command(
            &mut node,
            Message::Text(resume_frame.into()),
            &key_pair,
            &mut sessions,
            &mut task::TaskRunner::new(task::SessionTaskExecutor),
            &test_exe,
            test_hub,
        )
        .await
        .expect("dispatch SessionResume");
        flush_sessions(&mut node, &mut sessions)
            .await
            .expect("flush resume state");
        let commands = collect_session_commands(&mut hub).await;
        assert!(
            commands.iter().any(|command| matches!(
                command,
                Command::SessionState { session_id, state }
                    if session_id == "hub-resume-1" && state == "Idle"
            )),
            "resume must converge through SessionState: {commands:?}"
        );
        assert!(
            !commands.iter().any(|command| matches!(
                command,
                Command::SessionEvent { kind, .. }
                    if kind == "session_list_result" || kind == "session_resume_result"
            )),
            "resume must not add a result frame: {commands:?}"
        );
    }

    #[tokio::test]
    async fn session_resume_dispatch_without_capability_reports_readable_error() {
        let (mut node, mut hub) = ack_pair().await;
        let (test_exe, test_hub) = test_update_context();
        let key_pair = KeyPair::generate();
        let tmp = ScanTmp::new();
        let script = tmp.write_interactive_script("no-resume-agent", &empty_caps_script_body());
        let mut sessions = session::SessionManager::new();
        for command in [
            Command::SessionNew {
                session_id: "s1".to_owned(),
                agent_bin: script.clone(),
                cwd: tmp.path(),
            },
            Command::SessionResume {
                session_id: "hub-resume-2".to_owned(),
                agent_id: "agent-9".to_owned(),
                agent_session_id: "agent-external".to_owned(),
                cwd: None,
            },
        ] {
            let frame = protocol::encode(&command).expect("encode command");
            handle_inbound_command(
                &mut node,
                Message::Text(frame.into()),
                &key_pair,
                &mut sessions,
                &mut task::TaskRunner::new(task::SessionTaskExecutor),
                &test_exe,
                test_hub,
            )
            .await
            .expect("dispatch command");
        }
        flush_sessions(&mut node, &mut sessions)
            .await
            .expect("flush error");
        let commands = collect_session_commands(&mut hub).await;
        assert!(
            commands.iter().any(|command| matches!(
                command,
                Command::SessionEvent { session_id, kind, payload_json, .. }
                    if session_id == "hub-resume-2"
                        && kind == "error"
                        && payload_json.contains("does not support session/resume")
            )),
            "missing resume capability must be readable: {commands:?}"
        );
    }

    #[test]
    fn acp_error_converts_to_readable_node_protocol_error() {
        let error: NodeError = acp::AcpError::InvalidResult("import detail".to_owned()).into();
        assert!(
            matches!(&error, NodeError::Protocol(message) if message.contains("import detail")),
            "ACP errors must not collapse into internal: {error:?}"
        );
    }

    // ---- session dispatch arm tests (v0.7.0 subtask2) ----

    #[tokio::test]
    async fn session_dispatch_arms_and_flush_emit_frames() {
        let (mut node, mut hub) = ack_pair().await;
        let (test_exe, test_hub) = test_update_context();
        let key_pair = KeyPair::generate();
        let tmp = ScanTmp::new();
        let script = tmp.write_script("agent", r#"while IFS= read -r line; do
  case "$line" in
    *'"id":1'*) printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":false,"promptCapabilities":{},"sessionCapabilities":{},"mcpCapabilities":{},"auth":{}},"authMethods":[],"agentInfo":null,"_meta":null}}' ;;
    *'"id":2'*) printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"agent-1"}}' ;;
    *'"id":3'*) printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"refusal"}}' ;;
    *'"session/cancel"'*) ;;
  esac
 done"#);
        let mut sessions = session::SessionManager::new();
        // SessionNew success
        let frame = protocol::encode(&Command::SessionNew {
            session_id: "s1".to_owned(),
            agent_bin: script.clone(),
            cwd: tmp.path(),
        })
        .expect("encode SessionNew");
        handle_inbound_command(
            &mut node,
            Message::Text(frame.into()),
            &key_pair,
            &mut sessions,
            &mut task::TaskRunner::new(task::SessionTaskExecutor),
            &test_exe,
            test_hub,
        )
        .await
        .expect("dispatch new");
        // SessionPrompt success
        let frame = protocol::encode(&Command::SessionPrompt {
            session_id: "s1".to_owned(),
            text: "go".to_owned(),
        })
        .expect("encode prompt");
        handle_inbound_command(
            &mut node,
            Message::Text(frame.into()),
            &key_pair,
            &mut sessions,
            &mut task::TaskRunner::new(task::SessionTaskExecutor),
            &test_exe,
            test_hub,
        )
        .await
        .expect("dispatch prompt");
        // SessionCancel success
        let frame = protocol::encode(&Command::SessionCancel {
            session_id: "s1".to_owned(),
        })
        .expect("encode cancel");
        handle_inbound_command(
            &mut node,
            Message::Text(frame.into()),
            &key_pair,
            &mut sessions,
            &mut task::TaskRunner::new(task::SessionTaskExecutor),
            &test_exe,
            test_hub,
        )
        .await
        .expect("dispatch cancel");
        // SessionClose success
        let frame = protocol::encode(&Command::SessionClose {
            session_id: "s1".to_owned(),
        })
        .expect("encode close");
        handle_inbound_command(
            &mut node,
            Message::Text(frame.into()),
            &key_pair,
            &mut sessions,
            &mut task::TaskRunner::new(task::SessionTaskExecutor),
            &test_exe,
            test_hub,
        )
        .await
        .expect("dispatch close");
        // flush pending frames
        flush_sessions(&mut node, &mut sessions)
            .await
            .expect("flush");
        let mut saw_state = false;
        let mut saw_event = false;
        while let Ok(Some(Ok(Message::Text(text)))) =
            tokio::time::timeout(std::time::Duration::from_millis(200), hub.next()).await
        {
            let cmd = protocol::decode::<Command>(text.as_str()).ok();
            if cmd
                .as_ref()
                .is_some_and(|c| matches!(c, Command::SessionState { .. }))
            {
                saw_state = true;
            }
            if cmd
                .as_ref()
                .is_some_and(|c| matches!(c, Command::SessionEvent { .. }))
            {
                saw_event = true;
            }
        }
        assert!(saw_state, "expected SessionState frames");
        assert!(saw_event, "expected SessionEvent frames");
        assert!(sessions.is_empty());
    }

    #[tokio::test]
    async fn session_dispatch_arms_report_errors_on_unknown_ids() {
        let (mut node, mut hub) = ack_pair().await;
        let (test_exe, test_hub) = test_update_context();
        let key_pair = KeyPair::generate();
        let mut sessions = session::SessionManager::new();
        for command in [
            Command::SessionPrompt {
                session_id: "missing".to_owned(),
                text: "x".to_owned(),
            },
            Command::SessionCancel {
                session_id: "missing".to_owned(),
            },
            Command::SessionClose {
                session_id: "missing".to_owned(),
            },
        ] {
            let frame = protocol::encode(&command).expect("encode command");
            handle_inbound_command(
                &mut node,
                Message::Text(frame.into()),
                &key_pair,
                &mut sessions,
                &mut task::TaskRunner::new(task::SessionTaskExecutor),
                &test_exe,
                test_hub,
            )
            .await
            .expect("dispatch");
        }
        flush_sessions(&mut node, &mut sessions)
            .await
            .expect("flush");
        let mut saw_error = false;
        while let Ok(Some(Ok(Message::Text(text)))) =
            tokio::time::timeout(std::time::Duration::from_millis(200), hub.next()).await
        {
            if let Ok(Command::SessionEvent { kind, .. }) =
                protocol::decode::<Command>(text.as_str())
            {
                if kind == "error" {
                    saw_error = true;
                }
            }
        }
        assert!(saw_error, "expected error event from failed dispatch");
    }

    #[tokio::test]
    async fn session_dispatch_new_failure_records_failure() {
        let (mut node, mut hub) = ack_pair().await;
        let (test_exe, test_hub) = test_update_context();
        let key_pair = KeyPair::generate();
        let mut sessions = session::SessionManager::new();
        let frame = protocol::encode(&Command::SessionNew {
            session_id: "bad".to_owned(),
            agent_bin: "definitely-not-a-real-agent-binary".to_owned(),
            cwd: "/tmp".to_owned(),
        })
        .expect("encode SessionNew");
        handle_inbound_command(
            &mut node,
            Message::Text(frame.into()),
            &key_pair,
            &mut sessions,
            &mut task::TaskRunner::new(task::SessionTaskExecutor),
            &test_exe,
            test_hub,
        )
        .await
        .expect("dispatch new bad");
        flush_sessions(&mut node, &mut sessions)
            .await
            .expect("flush");
        let mut saw_failed = false;
        while let Ok(Some(Ok(Message::Text(text)))) =
            tokio::time::timeout(std::time::Duration::from_millis(200), hub.next()).await
        {
            if let Ok(Command::SessionState { state, .. }) =
                protocol::decode::<Command>(text.as_str())
            {
                if state == "Failed" {
                    saw_failed = true;
                }
            }
        }
        assert!(saw_failed, "expected Failed state after SessionNew failure");
    }

    #[tokio::test]
    async fn session_frame_send_error_is_readable() {
        let error = session_frame_send_error("broken pipe");
        assert!(error
            .to_string()
            .contains("session frame send failed: broken pipe"));
    }

    struct FakeTaskExecutor;

    impl task::TaskExecutor for FakeTaskExecutor {
        fn start(
            &mut self,
            _sessions: &mut session::SessionManager,
            _session_id: &str,
            _cwd: &str,
            _agent_bin: &str,
        ) -> Result<(), NodeError> {
            Ok(())
        }

        fn prompt(
            &mut self,
            _sessions: &mut session::SessionManager,
            _session_id: &str,
            _text: &str,
        ) -> Result<String, NodeError> {
            Ok("directed output".to_owned())
        }

        fn finish(
            &mut self,
            _sessions: &mut session::SessionManager,
            _session_id: &str,
        ) -> Result<(), NodeError> {
            Ok(())
        }
    }

    struct FailingTaskExecutor;

    impl task::TaskExecutor for FailingTaskExecutor {
        fn start(
            &mut self,
            _sessions: &mut session::SessionManager,
            _session_id: &str,
            _cwd: &str,
            _agent_bin: &str,
        ) -> Result<(), NodeError> {
            Err(NodeError::Task("fixture start refused".to_owned()))
        }

        fn prompt(
            &mut self,
            _sessions: &mut session::SessionManager,
            _session_id: &str,
            _text: &str,
        ) -> Result<String, NodeError> {
            Ok(String::new())
        }

        fn finish(
            &mut self,
            _sessions: &mut session::SessionManager,
            _session_id: &str,
        ) -> Result<(), NodeError> {
            Ok(())
        }
    }

    fn task_assign_frame(tmp: &ScanTmp, node_id: &str, session_id: &str) -> Message {
        let request = protocol::TaskAssignRequest {
            execution_id: "exec-directed".to_owned(),
            task_id: session_id.to_owned(),
            project_id: "proj-directed".to_owned(),
            node_id: node_id.to_owned(),
            agent_id: "fake-agent".to_owned(),
            cwd: tmp.path(),
            worktree_path: "stale-worktree-ignored".to_owned(),
            prompt: "do the work".to_owned(),
            done_when_criteria: None,
            done_when_description: String::new(),
            needs_human_acceptance: false,
            fd_profile_id: None,
            fd_credentials: Vec::new(),
            fd_skills: Vec::new(),
            fd_mcps: Vec::new(),
            fd_pre_actions_json: None,
            fd_base_sha: None,
            fd_branch_name: None,
        };
        Message::Text(
            protocol::encode(&Command::TaskAssign(request))
                .expect("encode TaskAssign")
                .into(),
        )
    }

    async fn next_task_report(
        hub: &mut WebSocketStream<DuplexStream>,
    ) -> protocol::TaskStateReportPacket {
        loop {
            let frame = hub.next().await.expect("task report frame").expect("frame");
            let text = match frame {
                Message::Text(text) => text,
                _ => continue,
            };
            if let Command::TaskStateReport(report) =
                protocol::decode::<Command>(&text).expect("decode task report")
            {
                return report;
            }
        }
    }

    #[tokio::test]
    async fn task_assign_skips_non_report_frames_before_report() {
        let (mut node, mut hub) = ack_pair().await;
        let (test_exe, test_hub) = test_update_context();
        let key_pair = KeyPair::generate();
        let trusted_node_id = identity::node_id(&key_pair.public_key());
        let tmp = ScanTmp::new();
        let frame = task_assign_frame(&tmp, &trusted_node_id, "task-directed");
        let mut sessions = session::SessionManager::new();
        let mut tasks = task::TaskRunner::new(FakeTaskExecutor);
        handle_inbound_command(
            &mut node,
            frame,
            &key_pair,
            &mut sessions,
            &mut tasks,
            &test_exe,
            test_hub,
        )
        .await
        .expect("dispatch TaskAssign");
        hub.send(Message::Binary(vec![1, 2, 3].into()))
            .await
            .expect("queue non-text frame");
        hub.send(Message::Text(
            protocol::encode(&Command::Shutdown)
                .expect("encode Shutdown")
                .into(),
        ))
        .await
        .expect("queue non-report frame");
        let report = next_task_report(&mut hub).await;
        assert_eq!(report.execution_id, "exec-directed");
        assert_eq!(report.state, protocol::vocabulary::TaskState::Review);
    }

    #[tokio::test]
    async fn task_assign_replies_with_task_state_report_frame() {
        let (mut node, mut hub) = ack_pair().await;
        let (test_exe, test_hub) = test_update_context();
        let key_pair = KeyPair::generate();
        let trusted_node_id = identity::node_id(&key_pair.public_key());
        let tmp = ScanTmp::new();
        let frame = task_assign_frame(&tmp, &trusted_node_id, "task-directed");
        let mut sessions = session::SessionManager::new();
        let mut tasks = task::TaskRunner::new(FakeTaskExecutor);
        handle_inbound_command(
            &mut node,
            frame,
            &key_pair,
            &mut sessions,
            &mut tasks,
            &test_exe,
            test_hub,
        )
        .await
        .expect("dispatch TaskAssign");
        let report = next_task_report(&mut hub).await;
        assert_eq!(report.execution_id, "exec-directed");
        assert_eq!(report.task_id, "task-directed");
        assert_eq!(report.node_id, trusted_node_id);
        assert_eq!(report.state, protocol::vocabulary::TaskState::Review);
        assert!(report
            .output_json
            .as_deref()
            .expect("output_json")
            .contains("directed output"));
    }

    #[tokio::test]
    async fn task_assign_path_escape_replies_failed_without_killing_session() {
        let (mut node, mut hub) = ack_pair().await;
        let (test_exe, test_hub) = test_update_context();
        let key_pair = KeyPair::generate();
        let trusted_node_id = identity::node_id(&key_pair.public_key());
        let tmp = ScanTmp::new();
        let frame = task_assign_frame(&tmp, &trusted_node_id, "../escape");
        let mut sessions = session::SessionManager::new();
        let mut tasks = task::TaskRunner::new(FakeTaskExecutor);
        handle_inbound_command(
            &mut node,
            frame,
            &key_pair,
            &mut sessions,
            &mut tasks,
            &test_exe,
            test_hub,
        )
        .await
        .expect("dispatch rejected TaskAssign");
        let report = next_task_report(&mut hub).await;
        assert_eq!(report.state, protocol::vocabulary::TaskState::Failed);
        assert_eq!(report.output_json, None);
        assert!(report
            .reason
            .as_deref()
            .expect("readable reason")
            .contains("拒绝执行"));
    }

    #[tokio::test]
    async fn task_assign_executor_error_replies_failed_report() {
        let (mut node, mut hub) = ack_pair().await;
        let (test_exe, test_hub) = test_update_context();
        let key_pair = KeyPair::generate();
        let trusted_node_id = identity::node_id(&key_pair.public_key());
        let tmp = ScanTmp::new();
        static DIRECT_FAILURES: std::sync::atomic::AtomicUsize =
            std::sync::atomic::AtomicUsize::new(0);
        DIRECT_FAILURES.store(0, std::sync::atomic::Ordering::SeqCst);
        let frame = task_assign_frame(&tmp, &trusted_node_id, "task-directed");
        let mut sessions = session::SessionManager::new();
        let mut tasks = task::TaskRunner::new(FailingTaskExecutor).with_failure(|| {
            if DIRECT_FAILURES.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                Some(NodeError::Task("runner refused".to_owned()))
            } else {
                None
            }
        });
        handle_inbound_command(
            &mut node,
            frame,
            &key_pair,
            &mut sessions,
            &mut tasks,
            &test_exe,
            test_hub,
        )
        .await
        .expect("dispatch runner-error TaskAssign");
        let report = next_task_report(&mut hub).await;
        assert_eq!(report.state, protocol::vocabulary::TaskState::Failed);
        assert!(report
            .reason
            .as_deref()
            .expect("readable reason")
            .contains("runner refused"));
    }

    #[tokio::test]
    async fn task_assign_report_send_failure_is_readable() {
        let (mut node, hub) = ack_pair().await;
        drop(hub);
        let (test_exe, test_hub) = test_update_context();
        let key_pair = KeyPair::generate();
        let trusted_node_id = identity::node_id(&key_pair.public_key());
        let tmp = ScanTmp::new();
        let frame = task_assign_frame(&tmp, &trusted_node_id, "task-directed");
        let mut sessions = session::SessionManager::new();
        let mut tasks = task::TaskRunner::new(FakeTaskExecutor);
        let error = handle_inbound_command(
            &mut node,
            frame,
            &key_pair,
            &mut sessions,
            &mut tasks,
            &test_exe,
            test_hub,
        )
        .await
        .expect_err("closed socket rejects task report");
        assert!(
            error.to_string().contains("task report send failed"),
            "unexpected error: {error}"
        );
    }
}
