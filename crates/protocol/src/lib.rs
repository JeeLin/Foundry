use serde::{Deserialize, Serialize};

pub const INITIALIZE: &str = "initialize";
pub const SESSION_LIST: &str = "session/list";
pub const SESSION_NEW: &str = "session/new";
pub const SESSION_RESUME: &str = "session/resume";
pub const SESSION_PROMPT: &str = "session/prompt";
pub const SESSION_SET_MODEL: &str = "session/set_model";
pub const SESSION_SET_CONFIG_OPTION: &str = "session/set_config_option";
pub const DEFAULT_INITIALIZE_TIMEOUT_MS: u64 = 2000;

/// ACP protocol version implemented by this client.
pub const PROTOCOL_VERSION: u64 = 1;

/// Headers the node uses to prove possession of its ed25519 key.
pub const NODE_KEY_HEADER: &str = "x-foundry-node-key";
pub const NODE_SIGNATURE_HEADER: &str = "x-foundry-node-signature";

/// Node-initiated outbound tunnel used for resource workbench channels.
pub const NODE_TUNNEL_PATH: &str = "/api/nodes/tunnel";

pub const RESOURCE_KIND_SQL: &str = "SQL";
pub const RESOURCE_KIND_SSH: &str = "SSH";
pub const RESOURCE_KIND_SFTP: &str = "SFTP";
pub const RESOURCE_KIND_S3: &str = "S3";
pub const RESOURCE_KIND_REDIS: &str = "REDIS";

/// Messages multiplexed over the node tunnel. Every frame names the channel it
/// belongs to; the Hub routes replies to the matching workbench channel and the
/// node dispatches requests to the connector opened for that channel.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TunnelMessage {
    Open {
        channel: String,
        kind: String,
        host: String,
        config: serde_json::Value,
        username: String,
        credential: String,
    },
    Opened {
        channel: String,
    },
    Query {
        channel: String,
        sql: String,
    },
    List {
        channel: String,
        path: String,
        #[serde(default)]
        token: String,
    },
    Download {
        channel: String,
        path: String,
    },
    Upload {
        channel: String,
        path: String,
        data: String,
    },
    RedisKeys {
        channel: String,
        pattern: String,
    },
    RedisGet {
        channel: String,
        key: String,
    },
    Result {
        channel: String,
        data: serde_json::Value,
    },
    Data {
        channel: String,
        data: String,
    },
    Resize {
        channel: String,
        cols: u16,
        rows: u16,
    },
    Close {
        channel: String,
    },
    Error {
        channel: String,
        message: String,
    },
}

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
pub const COMMAND_START_SESSION: &str = "start_session";
pub const COMMAND_RESUME_SESSION: &str = "resume_session";
pub const COMMAND_PERMISSION_DECISION: &str = "permission_decision";
pub const COMMAND_GIT_SYNC: &str = "git_sync";
pub const COMMAND_GIT_PUSH_BRANCH: &str = "git_push_branch";
pub const COMMAND_GIT_LOCAL_MERGE: &str = "git_local_merge";
pub const COMMAND_WORKTREE_CLEANUP: &str = "worktree_cleanup";
pub const COMMAND_SESSION_CLEANUP: &str = "session_cleanup";
pub const COMMAND_SWITCH_MODEL: &str = "switch_model";
pub const COMMAND_SWITCH_AGENT: &str = "switch_agent";

pub const DECISION_APPROVE_ONCE: &str = "approve_once";
pub const DECISION_ALLOW_SESSION: &str = "allow_session";
pub const DECISION_DENY: &str = "deny";

/// Permission request forwarded by a node to the Hub. Fields mirror ACP
/// `session/request_permission` where they overlap (`request_id` is the RPC
/// id and `title` is the tool title); Foundry-added fields carry `fd_`.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct PermissionRequest {
    pub request_id: String,
    pub title: String,
    #[serde(default)]
    pub options: Vec<String>,
    #[serde(default)]
    pub fd_tool: String,
    pub fd_session_id: String,
}

/// Node -> Hub signed report of an agent permission request.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct PermissionReport {
    pub node_name: String,
    pub request: PermissionRequest,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct PermissionDecision {
    pub request_id: String,
    pub decision: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct PermissionDecisionCommand {
    pub request_id: String,
    pub decision: String,
    #[serde(default)]
    pub fd_session_id: String,
}

/// Agent probe verdicts reported by a node. The Hub compares against
/// [`PROBE_READY`] to decide whether an agent can be offered, so both sides
/// must read the strings from here.
pub const PROBE_READY: &str = "能用";
pub const PROBE_NOT_FOUND: &str = "没找到";
pub const PROBE_FAILED: &str = "起不来";

/// Notification kind of an agent probe verdict. The verdict itself (one of
/// [`PROBE_NOT_FOUND`] / [`PROBE_FAILED`]) goes in the notice title, so a
/// missing binary never shows up in the failure category.
pub const NOTICE_PROBE: &str = "探针";

/// Default port the Hub listens on and the node dials when nothing overrides
/// it, so the two defaults cannot drift apart.
pub const DEFAULT_HUB_PORT: u16 = 8080;

/// Node-facing Hub routes. The node only talks to the Hub, so both sides read
/// the paths from here instead of repeating literals; the Hub's router uses
/// them too, which makes a rename a compile error rather than a 404 at runtime.
pub const NODE_JOIN_PATH: &str = "/api/nodes/join";
pub const NODE_HEARTBEAT_PATH: &str = "/api/nodes/heartbeat";
pub const NODE_AGENTS_PATH: &str = "/api/nodes/agents";
pub const NODE_SESSIONS_PATH: &str = "/api/nodes/sessions";
pub const NODE_COMMANDS_PATH: &str = "/api/nodes/commands";
pub const NODE_EVENTS_PATH: &str = "/api/nodes/events";
pub const NODE_PLAN_PATH: &str = "/api/nodes/plan";
pub const NODE_PERMISSION_PATH: &str = "/api/node/permission-request";
pub const NODE_REGISTRY_PATH: &str = "/api/nodes/registry";
pub const NODE_REGISTRY_BINS_PATH: &str = "/api/nodes/registry/bins";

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
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fd_message: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fd_model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fd_provider: Option<ProviderSettings>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fd_skills: Vec<SkillSettings>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fd_mcp_servers: Vec<McpServerSettings>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fd_agent_session_id: String,
    /// Working directory on the node. Empty means a path derived from the
    /// project and session ids.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fd_work_dir: String,
    #[serde(default)]
    pub fd_bypass: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fd_project_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fd_git_url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fd_base_branch: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fd_git_token: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fd_git_kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fd_project_slug: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fd_work_branch: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fd_attachments: Vec<SessionAttachmentPayload>,
}

/// One conversation attachment staged by the Hub and handed to the node with
/// the session command. The node writes it into a controlled subdirectory of
/// the session workspace and turns it into an ACP prompt content block.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct SessionAttachmentPayload {
    pub id: String,
    pub name: String,
    pub mime: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub data_base64: String,
}

/// Payload for node-side Git operations (sync, push, local merge, cleanup).
/// Every Foundry-added field keeps the `fd_` prefix.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct GitCommandPayload {
    pub session_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub fd_project_id: String,
    #[serde(default)]
    pub fd_work_dir: String,
    #[serde(default)]
    pub fd_base_branch: String,
    #[serde(default)]
    pub fd_work_branch: String,
    #[serde(default)]
    pub fd_base_commit: String,
    #[serde(default)]
    pub fd_git_url: String,
    #[serde(default)]
    pub fd_git_token: String,
    #[serde(default)]
    pub fd_git_kind: String,
    #[serde(default)]
    pub fd_merge_strategy: String,
    #[serde(default)]
    pub fd_force_cleanup: bool,
    #[serde(default)]
    pub fd_repo_key: String,
}

/// One MCP server passed to the ACP agent through `session/new`. The Hub
/// projects environment resources here; credentials never travel in it.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct McpServerSettings {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
}

/// Provider chosen for a session. The credential is handed to the node only
/// inside this command payload and is never persisted on the node.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ProviderSettings {
    pub name: String,
    pub endpoint: String,
    pub default_model: String,
    pub models: Vec<String>,
    pub credential: String,
}

/// Skill body injected into the agent at session start.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SkillSettings {
    pub name: String,
    pub body: String,
}

/// Wire requests shared by the Hub and the node. The node only ever reaches
/// the Hub outbound, so these are the exact shapes both sides exchange.

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct JoinRequest {
    pub token: String,
    pub node_name: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct HeartbeatRequest {
    pub node_name: String,
    #[serde(default)]
    pub last_scan_epoch: u64,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub arch: String,
    #[serde(default)]
    pub hostname: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub log_tail: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct HeartbeatResponse {
    pub ok: bool,
    pub scan_epoch: u64,
    #[serde(default)]
    pub commands: Vec<NodeCommand>,
    /// Version of the Hub serving this heartbeat. The node compares it with
    /// its own version and updates itself from the Hub when they differ.
    #[serde(default)]
    pub hub_version: String,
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
    /// The agent's own session id for `start_session` / `resume_session`, so the Hub can
    /// link streamed events before receiving any event report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fd_agent_session_id: Option<String>,
    /// Resolved working directory on the node, reported back to the Hub.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fd_work_dir: Option<String>,
    /// Commit the session worktree was branched from, reported on first start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fd_base_commit: Option<String>,
    /// Branch created for the session worktree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fd_work_branch: Option<String>,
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

/// One projected conversation event streamed back to the Hub while an agent
/// answers a prompt. `kind` is one of the Hub's event stream kinds.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SessionEventInput {
    pub kind: String,
    pub body: String,
    #[serde(default)]
    pub tool_name: String,
    #[serde(default)]
    pub tool_detail: String,
    /// Hub chat session id for the turn that produced this event, used when
    /// a session has been re-linked to a newer ACP session id after resume.
    #[serde(default)]
    pub fd_chat_session_id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SessionEventReport {
    pub node_name: String,
    pub session_id: String,
    #[serde(default)]
    pub events: Vec<SessionEventInput>,
}

/// One plan entry reported by a node. Field names stay identical to ACP.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct PlanReportEntry {
    pub content: String,
    pub status: String,
    #[serde(default)]
    pub priority: String,
}

/// Node -> Hub signed report of the agent's current plan for one session.
/// The entries list is a full snapshot, not a delta.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct PlanReportRequest {
    pub node_name: String,
    pub session_id: String,
    #[serde(default)]
    pub fd_chat_session_id: String,
    #[serde(default)]
    pub entries: Vec<PlanReportEntry>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_verdicts_are_the_wire_vocabulary() {
        assert_eq!(PROBE_READY, "能用");
        assert_eq!(PROBE_NOT_FOUND, "没找到");
        assert_eq!(PROBE_FAILED, "起不来");
    }

    #[test]
    fn heartbeat_round_trips_host_info_and_accepts_legacy_payloads() {
        let request = HeartbeatRequest {
            node_name: "devbox".into(),
            last_scan_epoch: 7,
            tags: vec!["linux".into()],
            os: "linux".into(),
            arch: "x86_64".into(),
            hostname: "devbox".into(),
            version: "0.1.15".into(),
            log_tail: "node log tail".into(),
        };
        let text = serde_json::to_string(&request).unwrap();
        let decoded: HeartbeatRequest = serde_json::from_str(&text).unwrap();
        assert_eq!(decoded, request);

        let legacy: HeartbeatRequest =
            serde_json::from_str(r#"{"node_name":"devbox","last_scan_epoch":1}"#).unwrap();
        assert!(legacy.tags.is_empty());
        assert!(legacy.os.is_empty());
        assert!(legacy.arch.is_empty());
        assert!(legacy.hostname.is_empty());
        assert!(legacy.version.is_empty());
        assert!(legacy.log_tail.is_empty());
    }

    #[test]
    fn tunnel_messages_round_trip_through_json() {
        let config = serde_json::json!({"dialect": "sqlite"});
        let messages = vec![
            TunnelMessage::Open {
                channel: "c1".into(),
                kind: "SQL".into(),
                host: "db".into(),
                config,
                username: "u".into(),
                credential: "secret".into(),
            },
            TunnelMessage::Opened {
                channel: "c1".into(),
            },
            TunnelMessage::Query {
                channel: "c1".into(),
                sql: "SELECT 1".into(),
            },
            TunnelMessage::List {
                channel: "c1".into(),
                path: "/".into(),
                token: String::new(),
            },
            TunnelMessage::Download {
                channel: "c1".into(),
                path: "a.txt".into(),
            },
            TunnelMessage::Upload {
                channel: "c1".into(),
                path: "a.txt".into(),
                data: "aGk=".into(),
            },
            TunnelMessage::RedisKeys {
                channel: "c1".into(),
                pattern: "*".into(),
            },
            TunnelMessage::RedisGet {
                channel: "c1".into(),
                key: "k".into(),
            },
            TunnelMessage::Result {
                channel: "c1".into(),
                data: serde_json::json!({"ok": true}),
            },
            TunnelMessage::Data {
                channel: "c1".into(),
                data: "aGk=".into(),
            },
            TunnelMessage::Resize {
                channel: "c1".into(),
                cols: 80,
                rows: 24,
            },
            TunnelMessage::Close {
                channel: "c1".into(),
            },
            TunnelMessage::Error {
                channel: "c1".into(),
                message: "boom".into(),
            },
        ];
        for message in messages {
            let text = serde_json::to_string(&message).unwrap();
            let decoded: TunnelMessage = serde_json::from_str(&text).unwrap();
            assert_eq!(decoded, message);
        }
    }

    #[test]
    fn resource_kinds_are_the_wire_vocabulary() {
        assert_eq!(RESOURCE_KIND_SQL, "SQL");
        assert_eq!(RESOURCE_KIND_SSH, "SSH");
        assert_eq!(RESOURCE_KIND_SFTP, "SFTP");
        assert_eq!(RESOURCE_KIND_S3, "S3");
        assert_eq!(RESOURCE_KIND_REDIS, "REDIS");
    }
}
