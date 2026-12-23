pub const INITIALIZE: &str = "initialize";
pub const SESSION_LIST: &str = "session/list";
pub const SESSION_NEW: &str = "session/new";
pub const SESSION_RESUME: &str = "session/resume";
pub const DEFAULT_INITIALIZE_TIMEOUT_MS: u64 = 2000;

/// ACP protocol version implemented by this client.
pub const PROTOCOL_VERSION: u64 = 1;

/// Headers the node uses to prove possession of its ed25519 key.
pub const NODE_KEY_HEADER: &str = "x-foundry-node-key";
pub const NODE_SIGNATURE_HEADER: &str = "x-foundry-node-signature";

/// Bytes a node signs for a Hub request: method, request target (path and
/// query) and body. Binding method and target keeps a captured request from
/// being replayed against a different route with the same body.
pub fn signing_payload(method: &str, target: &str, body: &[u8]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(method.len() + target.len() + body.len() + 2);
    payload.extend_from_slice(method.as_bytes());
    payload.push(b' ');
    payload.extend_from_slice(target.as_bytes());
    payload.push(b'\n');
    payload.extend_from_slice(body);
    payload
}

/// Kinds of work the Hub queues for a node. The strings are the wire
/// vocabulary, so both sides must read them from here.
pub const COMMAND_CONFIG_SYNC: &str = "配置同步";
pub const COMMAND_START_SESSION: &str = "启动会话";
pub const COMMAND_RESUME_SESSION: &str = "恢复会话";

use serde::{Deserialize, Serialize};

/// Wire requests shared by the Hub and the node. The node only ever reaches
/// the Hub outbound, so these are the exact shapes both sides exchange.

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct JoinRequest {
    pub token: String,
    pub node_name: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct HeartbeatRequest {
    pub node_name: String,
    #[serde(default)]
    pub last_scan_epoch: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct HeartbeatResponse {
    pub ok: bool,
    pub scan_epoch: u64,
    #[serde(default)]
    pub commands: Vec<NodeCommand>,
}

/// One unit of work delivered to a node on its heartbeat. The node executes it
/// and reports the outcome back, so the Hub never needs an inbound port.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct NodeCommand {
    pub id: i64,
    pub kind: String,
    pub payload: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct CommandResult {
    pub id: i64,
    pub ok: bool,
    #[serde(default)]
    pub detail: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct CommandResultRequest {
    pub node_name: String,
    pub results: Vec<CommandResult>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AgentReportRequest {
    pub node_name: String,
    pub agents: Vec<acp::AgentProbe>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SessionReportRequest {
    pub node_name: String,
    pub sessions: Vec<acp::SessionSummary>,
}
