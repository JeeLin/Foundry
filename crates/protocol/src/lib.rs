//! Hub↔node wire protocol shapes and frame codec.
//!
//! Field names mirror `docs/architecture/stage0.md` §7 exactly; no ACP field is
//! renamed. `payload` carries an ACP projection as `serde_json::Value` without
//! wrapping it in a second layer of custom semantics.

pub mod vocabulary;

use std::collections::HashMap;
use std::error::Error;
use std::fmt;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Default Hub bind address, shared by the Hub listener and the fdnode client.
/// One source of truth so the bind side and the connect side cannot drift.
pub const DEFAULT_HUB_BIND: &str = "0.0.0.0:8080";

/// Seconds between node heartbeats. Shared by the node sender and the Hub
/// online-offline detector so the two cannot drift apart.
pub const HEARTBEAT_INTERVAL_SECS: u64 = 15;

/// Baseline capability advertised by every fdnode (ACP session support).
pub const CAPABILITY_ACP: &str = "acp";

/// Capability advertised once a node supports the self-update protocol. Shared
/// by the node's capability list and the Hub's update gate so the wire token
/// cannot drift between the two sides.
pub const CAPABILITY_UPDATE: &str = "update";

/// Capability advertised once a node can execute assigned tasks in an isolated
/// worktree. Shared by the node's capability list and Hub-side capability gate.
pub const CAPABILITY_TASK: &str = "task";

/// Errors from converting the system clock to a Unix-millisecond timestamp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClockError {
    BeforeEpoch,
    OutOfRange,
}

impl fmt::Display for ClockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BeforeEpoch => f.write_str("system clock before Unix epoch"),
            Self::OutOfRange => f.write_str("timestamp out of i64 range"),
        }
    }
}

impl Error for ClockError {}

/// Convert a point in time to Unix milliseconds, with a typed error on clock
/// failure. Taking the time as a parameter keeps both error branches testable.
pub fn millis_since_epoch(time: std::time::SystemTime) -> Result<i64, ClockError> {
    let duration = time
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| ClockError::BeforeEpoch)?;
    i64::try_from(duration.as_millis()).map_err(|_| ClockError::OutOfRange)
}

/// Current Unix time in milliseconds, with a typed error on clock failure.
/// Shared by the Hub (hello timestamps) and fdnode (heartbeat timestamps) so the
/// conversion has one implementation.
pub fn now_millis() -> Result<i64, ClockError> {
    millis_since_epoch(std::time::SystemTime::now())
}

/// Message types carried by a command frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Command {
    Hello(HelloPacket),
    Heartbeat(HeartbeatPacket),
    /// node → Hub: redeem a one-time join token for first-time admission.
    Join(JoinRequest),
    /// Hub → node: answer to a join request. The wire frame carries the same
    /// `command` tag as every other command so peers can dispatch uniformly.
    JoinAck(JoinAckPacket),
    /// Hub → node: ask the node to (re)scan ACP agents, optionally testing a
    /// manually supplied binary path.
    ScanAgents(ScanAgentsRequest),
    /// node → Hub: signed scan results for one agent on one node.
    AgentScanReport(AgentScanReportPacket),
    /// Hub → node: open a new session for an agent in a working directory.
    SessionNew {
        session_id: String,
        agent_bin: String,
        cwd: String,
    },
    /// Hub → node: send a prompt into an existing session.
    SessionPrompt {
        session_id: String,
        text: String,
    },
    /// Hub → node: cancel the in-flight turn of a session.
    SessionCancel {
        session_id: String,
    },
    /// Hub → node: close and tear down a session.
    SessionClose {
        session_id: String,
    },
    /// Hub → node: list an agent's existing ACP sessions (id + cwd only).
    SessionList {
        agent_id: String,
    },
    /// Hub → node: resume an agent session. `agent_session_id` is the agent's
    /// own id; `session_id` is the Hub-created session id that the node must
    /// use as the key for every subsequent frame, so both sides agree.
    SessionResume {
        session_id: String,
        agent_id: String,
        agent_session_id: String,
        cwd: Option<String>,
    },
    /// node → Hub: one append-only session event. `fd_*` timestamps mirror the
    /// `event` table in storage; `None` means the duration is unknown and must
    /// never be fabricated by the receiver.
    SessionEvent {
        session_id: String,
        seq: u64,
        kind: String,
        payload_json: String,
        fd_started_at: Option<i64>,
        fd_finished_at: Option<i64>,
    },
    /// node → Hub: session state transition.
    SessionState {
        session_id: String,
        state: String,
    },
    /// Hub → node: ask a node to download and apply a new fdnode version.
    /// `download_url` is deliberately opaque here — the protocol layer never
    /// validates it; the worker rejects unsafe schemes before fetching (see
    /// the node update task).
    UpdateRequest {
        version: String,
        download_url: String,
        sha256: String,
    },
    /// node → Hub: progress of an in-flight update. `node_id` comes from the
    /// connection's hello, never from the frame's self-report, matching the
    /// same-origin rule used by `SessionEventReport`.
    UpdateStatus {
        node_id: String,
        phase: String,
        error: Option<String>,
    },
    /// Hub → node: dispatch one task execution to a specific node/agent.
    /// `node_id` is a routing target chosen by the Hub, not a trust anchor;
    /// the node still verifies the connection identity during hello.
    TaskAssign(TaskAssignRequest),
    /// node → Hub: state (and optional result) of a dispatched execution.
    /// `node_id` is an identity claim: the Hub compares it with the identity
    /// derived from the connection's signed hello and rejects a mismatch.
    TaskStateReport(TaskStateReportPacket),
    /// node → Hub: read-only bundle of the finished task branch objects
    /// (from this node's local worktree) handed back to the Hub before any
    /// remote sync. The bundle is base64 text so it rides the existing JSON
    /// frame; the Hub verifies `node_id` against the signed hello before
    /// unpacking anything.
    TaskBranchBundle(TaskBranchBundlePacket),
    /// Hub → node: acknowledgement after a project archive request is
    /// processed, so a node can release that project's local worktrees.
    ProjectArchiveAck {
        project_id: String,
        ok: bool,
        error: Option<String>,
    },
    Shutdown,
}

/// Worker → supervisor handoff exit code. A worker that has staged a verified
/// update exits with this code so the supervisor knows to replace the binary.
/// Deliberately distinct from REX's contradictory 10/42: this is Foundry's own
/// contract, referenced by both sides through this single constant so neither
/// can drift. 99 sits in the application-defined range (79–125), clear of
/// sysexits (64–78) and the shell's 126+ reservations.
pub const NODE_UPDATE_EXIT_CODE: i32 = 99;

/// Relative path a worker appends to the Hub base URL to fetch its binary.
/// The worker supplies its own `os`/`arch` query values (the Hub learns no
/// platform info from the heartbeat), matching `scripts/install.sh`'s URL.
pub const NODE_UPDATE_DOWNLOAD_PATH: &str = "/api/node-binary";

/// Sentinel for `UpdateRequest.sha256`: the Hub cannot know a per-platform
/// digest before the worker reports its os/arch, so it tells the worker to
/// verify the download against the endpoint's `X-SHA256` response header —
/// the same single source the install script uses. Any other value is a
/// pinned digest the worker compares directly.
pub const NODE_UPDATE_SHA256_FROM_HEADER: &str = "x-sha256";

/// Update progress phase. Projected from REX's 12-variant enum; variant names
/// and wire form are copied verbatim, so no `fd_` prefix applies (we add no
/// fields beyond the source). `as_str` is the single stable wire spelling
/// shared by Hub, worker and supervisor.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UpdatePhase {
    #[default]
    Idle,
    Downloading,
    Verifying,
    Replacing,
    Restarting,
    Error,
    /// Worker has written update-state and asks the supervisor to replace.
    Requested,
    /// Supervisor is replacing the binary and starting the new worker.
    StartingNew,
    /// New version passed its health check; update complete.
    Committed,
    /// New version failed health check; supervisor is restoring the old one.
    RollingBack,
    /// Rollback complete; old worker is running again.
    RolledBack,
    /// Repeated start failures; update terminated.
    Failed,
}

impl UpdatePhase {
    /// Stable snake_case wire form; identical to serde's renamed form.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Downloading => "downloading",
            Self::Verifying => "verifying",
            Self::Replacing => "replacing",
            Self::Restarting => "restarting",
            Self::Error => "error",
            Self::Requested => "requested",
            Self::StartingNew => "starting_new",
            Self::Committed => "committed",
            Self::RollingBack => "rolling_back",
            Self::RolledBack => "rolled_back",
            Self::Failed => "failed",
        }
    }

    /// Parse the stable snake_case wire form back into a phase. Unknown strings
    /// yield `None` so callers never have to maintain a second copy of the
    /// spelling table. Inverse of `as_str`.
    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "idle" => Some(Self::Idle),
            "downloading" => Some(Self::Downloading),
            "verifying" => Some(Self::Verifying),
            "replacing" => Some(Self::Replacing),
            "restarting" => Some(Self::Restarting),
            "error" => Some(Self::Error),
            "requested" => Some(Self::Requested),
            "starting_new" => Some(Self::StartingNew),
            "committed" => Some(Self::Committed),
            "rolling_back" => Some(Self::RollingBack),
            "rolled_back" => Some(Self::RolledBack),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }

    /// Whether a worker booted with this phase in its local state file should
    /// write `Committed` (the supervisor's health signal). Exactly the
    /// post-replacement, pre-commit phases qualify; a fresh node (`Idle`) and
    /// terminal phases must not emit a false health signal.
    pub fn is_local_commit_phase(self) -> bool {
        matches!(
            self,
            Self::Requested | Self::StartingNew | Self::Replacing | Self::Restarting
        )
    }
}

/// Worker → Hub progress projection. Mirrors REX's `UpdateProgress`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UpdateProgress {
    pub phase: UpdatePhase,
    #[serde(default)]
    pub progress: f64,
    #[serde(default)]
    pub error: Option<String>,
}

/// `update-state.json` — written by the worker, read by the supervisor.
/// Field-for-field mirror of REX's `UpdateStateFile`; every field except
/// `target_version` defaults so a partial file still deserializes.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct UpdateStateFile {
    #[serde(default)]
    pub phase: UpdatePhase,
    pub target_version: String,
    #[serde(default)]
    pub old_version: String,
    #[serde(default)]
    pub staged_path: String,
    #[serde(default)]
    pub rollback_path: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub attempt: u32,
}

/// Why two dotted version strings could not be compared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionError {
    /// One side was an empty string.
    Empty,
    /// The two versions have different segment counts.
    SegmentCount { current: usize, target: usize },
    /// A segment was empty or not a base-10 integer.
    NonNumeric { version: String, segment: String },
}

impl fmt::Display for VersionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("version is empty"),
            Self::SegmentCount { current, target } => {
                write!(f, "version segment count differs: {current} vs {target}")
            }
            Self::NonNumeric { version, segment } => {
                write!(f, "version {version} has non-numeric segment {segment:?}")
            }
        }
    }
}

impl Error for VersionError {}

fn parse_version_segments(version: &str) -> Result<Vec<u64>, VersionError> {
    if version.is_empty() {
        return Err(VersionError::Empty);
    }
    version
        .split('.')
        .map(|segment| {
            segment
                .parse::<u64>()
                .map_err(|_| VersionError::NonNumeric {
                    version: version.to_owned(),
                    segment: segment.to_owned(),
                })
        })
        .collect()
}

/// Compare dotted numeric versions segment by segment. Returns `true` only
/// when `current` is strictly lower than `target`; malformed or unequal-length
/// versions return a readable error rather than guessing or panicking. No
/// semver dependency — Cargo versions here are plain `major.minor.patch`.
pub fn version_is_lower(current: &str, target: &str) -> Result<bool, VersionError> {
    let current_segments = parse_version_segments(current)?;
    let target_segments = parse_version_segments(target)?;
    if current_segments.len() != target_segments.len() {
        return Err(VersionError::SegmentCount {
            current: current_segments.len(),
            target: target_segments.len(),
        });
    }
    Ok(current_segments < target_segments)
}

/// Join request carrying the raw one-time token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinRequest {
    pub token: String,
}

/// Hub's answer to a join request. Rejections use one common message so an
/// attacker cannot distinguish an unknown token from an already-used one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinAckPacket {
    pub ok: bool,
    pub error: Option<String>,
}

/// Hub → node scan request. `bin` is the手填 bin path; `None` means scan the
/// compiled-in support list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanAgentsRequest {
    pub agent_id: String,
    pub bin: Option<String>,
}

/// node → Hub scan result. Fields mirror the `agent_scan` DDL in storage; the
/// signature and public key reuse the device-identity proof path so a forged
/// node cannot inject statuses for someone else.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentScanReportPacket {
    pub node_id: String,
    pub agent_id: String,
    pub state: AgentState,
    pub capabilities: Vec<String>,
    pub note: Option<String>,
    pub detected_bin: Option<String>,
    pub is_custom: bool,
    pub scanned_at: i64,
    pub signature: Vec<u8>,
    pub public_key: Vec<u8>,
}

/// Three-state result of the 2-second `initialize` probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    Missing,
    Unavailable,
    Ready,
}

impl AgentState {
    /// Stable wire string stored in `agent_scan.state`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Unavailable => "unavailable",
            Self::Ready => "ready",
        }
    }
}

/// Acknowledgement returned by the Hub after a valid hello handshake.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloAck {
    pub ok: bool,
}

/// Hello handshake body (`node_id + fingerprint + capabilities`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub node_id: String,
    pub fingerprint: String,
    pub capabilities: Vec<String>,
}

/// Hello frame plus its device identity proof, packed into one JSON frame.
///
/// The `Hello` wire shape stays unchanged (`node_id + fingerprint +
/// capabilities`); the signature and raw public key live on the packet, not on
/// `Hello` itself. The Hub re-derives `fingerprint`/`node_id` from `public_key`
/// and verifies `signature` over the canonical hello string, so a forged
/// identity cannot be registered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloPacket {
    pub hello: Hello,
    pub signature: Vec<u8>,
    /// Raw Ed25519 public key bytes (32) used to verify `signature`.
    pub public_key: Vec<u8>,
}

/// Wire (de)serialization for the shared task-state vocabulary.
///
/// `TaskState` is defined in `vocabulary` as the single source of truth for the six
/// state strings. Implementing serde here (in the same crate) keeps the wire
/// spelling tied to `as_str`/`from_wire` instead of a second hardcoded table,
/// and makes an unknown state a normal decode error rather than a panic.
impl Serialize for vocabulary::TaskState {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for vocabulary::TaskState {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        match Self::from_wire(&value) {
            Some(state) => Ok(state),
            None => Err(serde::de::Error::custom(vocabulary::UnknownStateError {
                kind: "task state",
                value,
            })),
        }
    }
}

/// Hub → node: dispatch one task execution to a node and agent.
///
/// Every field is carried verbatim from the task/execution rows so the node
/// needs no second lookup. `node_id` is the Hub's routing decision, not a
/// claimed identity; `done_when_*` and `needs_human_acceptance` describe when
/// the execution is complete and whether a human must accept the result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskAssignRequest {
    pub execution_id: String,
    pub task_id: String,
    pub project_id: String,
    pub node_id: String,
    pub agent_id: String,
    pub cwd: String,
    pub worktree_path: String,
    pub prompt: String,
    pub done_when_criteria: Option<String>,
    pub done_when_description: String,
    pub needs_human_acceptance: bool,
    /// Environment-profile expansion dispatched by the Hub (fd_ prefix per
    /// the wire convention). All three default when absent so frames written
    /// before profiles existed keep deserializing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fd_profile_id: Option<String>,
    #[serde(default)]
    pub fd_credentials: Vec<TaskCredential>,
    #[serde(default)]
    pub fd_skills: Vec<TaskSkill>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fd_mcps: Vec<TaskMcp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fd_pre_actions_json: Option<String>,
    /// Code-project branch baseline dispatched by the Hub. Absent for
    /// non-code projects (and on frames written before code areas existed),
    /// in which case the node runs exactly as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fd_base_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fd_branch_name: Option<String>,
}

/// One credential expanded by the Hub for a task dispatch. The plaintext
/// secret travels only in this in-memory frame; it is never persisted by the
/// Hub database, audit log, or event payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskCredential {
    pub credential_id: String,
    pub secret: String,
}

/// One MCP server linked to the environment profile, expanded by the Hub
/// for a task dispatch. `command`/`args` apply to stdio transports and
/// `url` to http transports; `env` is the server environment JSON kept
/// verbatim (the node materializes, never spawns, an MCP process).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskMcp {
    pub mcp_id: String,
    pub name: String,
    pub transport: String,
    pub command: Option<String>,
    pub args_json: Option<String>,
    pub url: Option<String>,
    pub env_json: Option<String>,
}

/// One skill file expanded by the Hub for a task dispatch. `content` is the
/// exact file body the node materializes under `.foundry/skills/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskSkill {
    pub skill_id: String,
    pub path: String,
    pub content: String,
}

/// node → Hub: report the state and optional output of a dispatched execution.
///
/// `state` is the shared `TaskState` vocabulary; an unknown wire value is
/// rejected by deserialization. `node_id` is an unverified identity claim:
/// the Hub must compare it with the node id established at hello and reject a
/// mismatch (integration test in subtask 8). `reason`, `output_json` and
/// `finished_at` are absent until the node actually has a value to report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskStateReportPacket {
    pub execution_id: String,
    pub task_id: String,
    pub node_id: String,
    pub state: vocabulary::TaskState,
    pub reason: Option<String>,
    pub output_json: Option<String>,
    pub finished_at: Option<i64>,
}

impl TaskStateReportPacket {
    /// Compare the frame's identity claim with the trusted node id derived
    /// from the connection's signed hello. `true` means the claim is
    /// consistent; it never establishes identity on its own.
    pub fn node_id_matches(&self, trusted_node_id: &str) -> bool {
        self.node_id == trusted_node_id
    }
}

/// One task branch bundle handed back by the node after a code-project
/// execution. The bundle carries only the branch objects (read-only local
/// packaging); it never carries a credential or any remote-sync write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskBranchBundlePacket {
    pub execution_id: String,
    pub task_id: String,
    pub node_id: String,
    pub branch_name: String,
    pub head_sha: String,
    pub base_sha: String,
    /// Base64-encoded git bundle (`git bundle create --branches`) bytes.
    /// Optional on the wire so a non-code execution (no branch to return)
    /// can be told apart from a malformed one by the Hub.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fd_bundle_b64: Option<String>,
}

impl TaskBranchBundlePacket {
    /// Compare the frame's identity claim with the trusted node id derived
    /// from the connection's signed hello.
    pub fn node_id_matches(&self, trusted_node_id: &str) -> bool {
        self.node_id == trusted_node_id
    }
}

/// Heartbeat body: capabilities are reported here, not inferred from a version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Heartbeat {
    pub node_id: String,
    pub timestamp: i64,
    pub node_version: String,
    pub capabilities: Vec<String>,
    pub load: serde_json::Value,
    pub sessions: Vec<String>,
}

/// Signed heartbeat proof. The Hub re-derives the node identity from the raw
/// public key and verifies the signature before accepting any status update,
/// so an unregistered peer cannot spoof another `node_id`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeartbeatPacket {
    pub heartbeat: Heartbeat,
    pub signature: Vec<u8>,
    pub public_key: Vec<u8>,
}

/// Keys for the optional, comparable load signals inside `Heartbeat.load`.
///
/// They live in the existing `load` object rather than as extra struct fields
/// so every pre-v0.10.0 `Heartbeat` literal and frame keeps working unchanged:
/// a frame without them decodes to `None` for all three signals.
pub const HEARTBEAT_LOAD_AVG: &str = "load_avg";
/// Key for the fraction of memory still free, in `[0, 1]`.
pub const HEARTBEAT_MEMORY_FREE_RATIO: &str = "memory_free_ratio";
/// Key for the CPU usage ratio, in `[0, 1]`.
pub const HEARTBEAT_CPU_USAGE: &str = "cpu_usage";

/// Validated, comparable load signals read from a heartbeat.
///
/// Each value is a ratio in `[0, 1]` (`load_avg` is the load average
/// normalised per core). `None` means "not reported, or invalid" and is the
/// most conservative value when a scheduler ranks nodes: the receiver never
/// fabricates a number the node did not report.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LoadMetrics {
    pub load_avg: Option<f64>,
    pub memory_free_ratio: Option<f64>,
    pub cpu_usage: Option<f64>,
}

/// Keep only finite ratios in `[0, 1]`; everything else is treated as absent.
fn valid_load_ratio(value: Option<f64>) -> Option<f64> {
    value.filter(|ratio| ratio.is_finite() && *ratio >= 0.0 && *ratio <= 1.0)
}

impl Heartbeat {
    /// Read the optional load signals from this heartbeat's `load` object.
    ///
    /// A missing key, a non-numeric value, a negative value, a value above
    /// `1.0`, or a non-finite number yields `None` for that signal. This never
    /// panics on a malformed frame, so a buggy or hostile node cannot crash the
    /// Hub or inject a nonsense ranking value.
    pub fn load_metrics(&self) -> LoadMetrics {
        let load = self.load.as_object();
        LoadMetrics {
            load_avg: valid_load_ratio(
                load.and_then(|map| map.get(HEARTBEAT_LOAD_AVG))
                    .and_then(serde_json::Value::as_f64),
            ),
            memory_free_ratio: valid_load_ratio(
                load.and_then(|map| map.get(HEARTBEAT_MEMORY_FREE_RATIO))
                    .and_then(serde_json::Value::as_f64),
            ),
            cpu_usage: valid_load_ratio(
                load.and_then(|map| map.get(HEARTBEAT_CPU_USAGE))
                    .and_then(serde_json::Value::as_f64),
            ),
        }
    }
}

/// Errors returned by the frame codec.
#[derive(Debug)]
pub enum ProtocolError {
    /// A frame declared a message type the protocol does not know.
    UnknownType,
    /// Serialization to JSON failed.
    Encode(serde_json::Error),
    /// Input was not valid JSON or did not match the requested shape.
    Decode(serde_json::Error),
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownType => f.write_str("unknown protocol message type"),
            Self::Encode(err) => write!(f, "protocol encode failed: {err}"),
            Self::Decode(err) => write!(f, "protocol decode failed: {err}"),
        }
    }
}

impl Error for ProtocolError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Encode(err) | Self::Decode(err) => Some(err),
            Self::UnknownType => None,
        }
    }
}

/// Encode a serializable value as a JSON frame string.
pub fn encode<T: Serialize>(value: &T) -> Result<String, ProtocolError> {
    serde_json::to_string(value).map_err(ProtocolError::Encode)
}

/// Decode a JSON frame string into the requested type.
///
/// Invalid JSON produces `Decode`. An unknown `command` tag produces
/// `UnknownType` so the caller can ignore the frame without panicking. The set
/// of known tags comes from serde's own enum derive (no second hardcoded list):
/// serde reports an unknown variant with a message beginning `unknown variant`.
pub fn decode<T: DeserializeOwned>(input: &str) -> Result<T, ProtocolError> {
    let json: serde_json::Value = serde_json::from_str(input).map_err(ProtocolError::Decode)?;
    serde_json::from_value(json).map_err(|error| {
        if error.to_string().starts_with("unknown variant") {
            ProtocolError::UnknownType
        } else {
            ProtocolError::Decode(error)
        }
    })
}

/// The one scrubbed environment every Hub- and node-spawned `git` runs
/// with. Both sides clear the inherited environment first, so this map is
/// the complete environment the child sees: a minimal `PATH`/`HOME`/`LANG`
/// inherited from the parent (when present) plus the two switches that
/// keep user git config and terminal prompts out of unattended runs.
/// Credential variables (`GIT_SSH_COMMAND`, `GIT_ASKPASS`,
/// `GIT_HTTP_EXTRA_HEADER`) are layered on top by the hub git engine when
/// a remote needs them; nothing here inherits `GIT_*`/`SSH_*` from the
/// parent process.
pub fn scrubbed_git_env() -> HashMap<String, String> {
    let mut env = HashMap::new();
    for key in ["PATH", "HOME", "LANG"] {
        if let Ok(value) = std::env::var(key) {
            if !value.is_empty() {
                env.insert(key.to_owned(), value);
            }
        }
    }
    env.insert("GIT_CONFIG_NOSYSTEM".to_owned(), "1".to_owned());
    env.insert("GIT_TERMINAL_PROMPT".to_owned(), "0".to_owned());
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_hello() -> Hello {
        Hello {
            node_id: "node-a".to_owned(),
            fingerprint: "a1b2c3d4".to_owned(),
            capabilities: vec!["acp".to_owned()],
        }
    }

    fn sample_heartbeat() -> Heartbeat {
        Heartbeat {
            node_id: "node-a".to_owned(),
            timestamp: 1_700_000_000,
            node_version: "0.2.0".to_owned(),
            capabilities: vec!["acp".to_owned(), "session/list".to_owned()],
            load: serde_json::json!({ "cpu": 0.25 }),
            sessions: vec!["s1".to_owned()],
        }
    }

    #[test]
    fn hello_round_trip() {
        let hello = sample_hello();
        let frame = encode(&hello).expect("encode hello");
        let decoded: Hello = decode(&frame).expect("decode hello");
        assert_eq!(decoded, hello);
    }

    #[test]
    fn heartbeat_round_trip() {
        let heartbeat = sample_heartbeat();
        let frame = encode(&heartbeat).expect("encode heartbeat");
        let decoded: Heartbeat = decode(&frame).expect("decode heartbeat");
        assert_eq!(decoded, heartbeat);
    }

    fn sample_hello_packet() -> HelloPacket {
        HelloPacket {
            hello: sample_hello(),
            signature: vec![0xde, 0xad, 0xbe, 0xef, 0x00, 0x7f],
            public_key: vec![0x01; 32],
        }
    }

    fn sample_heartbeat_packet() -> HeartbeatPacket {
        HeartbeatPacket {
            heartbeat: sample_heartbeat(),
            signature: vec![0xca, 0xfe, 0xba, 0xbe, 0x00, 0x7f],
            public_key: vec![0x01; 32],
        }
    }

    fn sample_scan_request() -> ScanAgentsRequest {
        ScanAgentsRequest {
            agent_id: "dsh".to_owned(),
            bin: Some("/usr/local/bin/dsh".to_owned()),
        }
    }

    fn sample_task_assign() -> TaskAssignRequest {
        TaskAssignRequest {
            execution_id: "exec-1".to_owned(),
            task_id: "task-1".to_owned(),
            project_id: "proj-1".to_owned(),
            node_id: "node-a".to_owned(),
            agent_id: "dsh".to_owned(),
            cwd: "/work/proj".to_owned(),
            worktree_path: "/work/proj/.worktrees/task-1".to_owned(),
            prompt: "implement feature".to_owned(),
            done_when_criteria: Some("tests pass".to_owned()),
            done_when_description: "all checks green".to_owned(),
            needs_human_acceptance: true,
            fd_profile_id: None,
            fd_credentials: Vec::new(),
            fd_skills: Vec::new(),
            fd_mcps: Vec::new(),
            fd_pre_actions_json: None,
            fd_base_sha: None,
            fd_branch_name: None,
        }
    }

    fn sample_task_branch_bundle() -> TaskBranchBundlePacket {
        TaskBranchBundlePacket {
            execution_id: "exec-1".to_owned(),
            task_id: "task-1".to_owned(),
            node_id: "node-a".to_owned(),
            branch_name: "fd/proj-1/task-1".to_owned(),
            head_sha: "aaa111".to_owned(),
            base_sha: "bbb222".to_owned(),
            fd_bundle_b64: Some("QUJD".to_owned()),
        }
    }

    fn sample_task_state_report() -> TaskStateReportPacket {
        TaskStateReportPacket {
            execution_id: "exec-1".to_owned(),
            task_id: "task-1".to_owned(),
            node_id: "node-a".to_owned(),
            state: vocabulary::TaskState::Running,
            reason: None,
            output_json: None,
            finished_at: None,
        }
    }

    fn sample_scan_report() -> AgentScanReportPacket {
        AgentScanReportPacket {
            node_id: "node-a".to_owned(),
            agent_id: "dsh".to_owned(),
            state: AgentState::Ready,
            capabilities: vec!["session/list".to_owned(), "session/resume".to_owned()],
            note: None,
            detected_bin: Some("/usr/local/bin/dsh".to_owned()),
            is_custom: true,
            scanned_at: 1_700_000_000,
            signature: vec![0x11; 16],
            public_key: vec![0x01; 32],
        }
    }

    #[test]
    fn scan_request_round_trip() {
        let request = sample_scan_request();
        let frame = encode(&request).expect("encode scan request");
        let decoded: ScanAgentsRequest = decode(&frame).expect("decode scan request");
        assert_eq!(decoded, request);
    }

    #[test]
    fn scan_report_round_trip_and_state_strings() {
        let report = sample_scan_report();
        let frame = encode(&report).expect("encode scan report");
        let decoded: AgentScanReportPacket = decode(&frame).expect("decode scan report");
        assert_eq!(decoded, report);
        assert_eq!(AgentState::Missing.as_str(), "missing");
        assert_eq!(AgentState::Unavailable.as_str(), "unavailable");
        assert_eq!(AgentState::Ready.as_str(), "ready");
        let state_frame = encode(&AgentState::Ready).expect("encode state");
        assert_eq!(state_frame, r#""ready""#);
    }

    #[test]
    fn heartbeat_packet_round_trip() {
        let packet = sample_heartbeat_packet();
        let frame = encode(&packet).expect("encode heartbeat packet");
        let decoded: HeartbeatPacket = decode(&frame).expect("decode heartbeat packet");
        assert_eq!(decoded, packet);
    }

    #[test]
    fn hello_packet_round_trip() {
        let packet = sample_hello_packet();
        let frame = encode(&packet).expect("encode hello packet");
        let decoded: HelloPacket = decode(&frame).expect("decode hello packet");
        assert_eq!(decoded, packet);
        assert_eq!(decoded.signature, packet.signature);
    }

    #[test]
    fn command_round_trip() {
        for command in [
            Command::Hello(sample_hello_packet()),
            Command::Heartbeat(sample_heartbeat_packet()),
            Command::Join(JoinRequest {
                token: "join-token".to_owned(),
            }),
            Command::JoinAck(JoinAckPacket {
                ok: true,
                error: None,
            }),
            Command::ScanAgents(sample_scan_request()),
            Command::AgentScanReport(sample_scan_report()),
            Command::UpdateRequest {
                version: "0.9.0".to_owned(),
                download_url: "https://example.test/fdnode-0.9.0".to_owned(),
                sha256: "deadbeef".to_owned(),
            },
            Command::UpdateStatus {
                node_id: "node-a".to_owned(),
                phase: "downloading".to_owned(),
                error: None,
            },
            Command::TaskAssign(sample_task_assign()),
            Command::TaskStateReport(sample_task_state_report()),
            Command::TaskBranchBundle(sample_task_branch_bundle()),
            Command::ProjectArchiveAck {
                project_id: "proj-1".to_owned(),
                ok: true,
                error: None,
            },
            Command::Shutdown,
        ] {
            let frame = encode(&command).expect("encode command");
            let decoded: Command = decode(&frame).expect("decode command");
            assert_eq!(decoded, command);
        }
    }

    #[test]
    fn join_command_wire_shape_and_ack_round_trip() {
        let frame = encode(&Command::Join(JoinRequest {
            token: "raw-token".to_owned(),
        }))
        .expect("encode join command");
        assert_eq!(
            frame, r#"{"command":"join","token":"raw-token"}"#,
            "Join must use snake_case tag and keep the existing wire shape"
        );
        let decoded: Command = decode(&frame).expect("decode join command");
        assert_eq!(
            decoded,
            Command::Join(JoinRequest {
                token: "raw-token".to_owned()
            })
        );

        for ack in [
            JoinAckPacket {
                ok: true,
                error: None,
            },
            JoinAckPacket {
                ok: false,
                error: Some("invalid or used join token".to_owned()),
            },
        ] {
            let expected = ack.clone();
            let frame = encode(&Command::JoinAck(ack)).expect("encode join ack");
            assert!(
                frame.contains(r#""command":"join_ack""#),
                "join_ack frame must carry the command tag: {frame}"
            );
            let decoded: Command = decode(&frame).expect("decode join ack");
            assert_eq!(decoded, Command::JoinAck(expected));
        }
    }

    #[test]
    fn session_command_wire_tags_and_round_trip() {
        // (command, command tag, exact wire frame). Exact frames pin both the
        // snake_case tag and every field name, so a missing tag or a renamed
        // field turns this test red (same regression class as JoinAck).
        let cases: Vec<(Command, &str, &str)> = vec![
            (
                Command::SessionNew {
                    session_id: "s1".to_owned(),
                    agent_bin: "dsh".to_owned(),
                    cwd: "/work".to_owned(),
                },
                "session_new",
                r#"{"command":"session_new","session_id":"s1","agent_bin":"dsh","cwd":"/work"}"#,
            ),
            (
                Command::SessionPrompt {
                    session_id: "s1".to_owned(),
                    text: "hello".to_owned(),
                },
                "session_prompt",
                r#"{"command":"session_prompt","session_id":"s1","text":"hello"}"#,
            ),
            (
                Command::SessionCancel {
                    session_id: "s1".to_owned(),
                },
                "session_cancel",
                r#"{"command":"session_cancel","session_id":"s1"}"#,
            ),
            (
                Command::SessionClose {
                    session_id: "s1".to_owned(),
                },
                "session_close",
                r#"{"command":"session_close","session_id":"s1"}"#,
            ),
            (
                Command::SessionList {
                    agent_id: "dsh".to_owned(),
                },
                "session_list",
                r#"{"command":"session_list","agent_id":"dsh"}"#,
            ),
            (
                Command::SessionResume {
                    session_id: "hub-s-42".to_owned(),
                    agent_id: "dsh".to_owned(),
                    agent_session_id: "agent-s-42".to_owned(),
                    cwd: Some("/work/project".to_owned()),
                },
                "session_resume",
                r#"{"command":"session_resume","session_id":"hub-s-42","agent_id":"dsh","agent_session_id":"agent-s-42","cwd":"/work/project"}"#,
            ),
            (
                Command::SessionResume {
                    session_id: "hub-s-43".to_owned(),
                    agent_id: "dsh".to_owned(),
                    agent_session_id: "agent-s-43".to_owned(),
                    cwd: None,
                },
                "session_resume",
                r#"{"command":"session_resume","session_id":"hub-s-43","agent_id":"dsh","agent_session_id":"agent-s-43","cwd":null}"#,
            ),
            (
                Command::SessionEvent {
                    session_id: "s1".to_owned(),
                    seq: 7,
                    kind: "agent_message".to_owned(),
                    payload_json: "{}".to_owned(),
                    fd_started_at: Some(1_700_000_000),
                    fd_finished_at: Some(1_700_000_001),
                },
                "session_event",
                r#"{"command":"session_event","session_id":"s1","seq":7,"kind":"agent_message","payload_json":"{}","fd_started_at":1700000000,"fd_finished_at":1700000001}"#,
            ),
            (
                Command::SessionState {
                    session_id: "s1".to_owned(),
                    state: "working".to_owned(),
                },
                "session_state",
                r#"{"command":"session_state","session_id":"s1","state":"working"}"#,
            ),
        ];

        for (command, tag, expected_frame) in cases {
            let frame = encode(&command).expect("encode session command");
            assert!(
                frame.contains(&format!(r#""command":"{tag}""#)),
                "{tag} frame must carry the command tag: {frame}"
            );
            assert_eq!(frame, expected_frame, "{tag} wire shape must stay exact");
            let decoded: Command = decode(&frame).expect("decode session command");
            assert_eq!(decoded, command);
        }

        // Missing fd_ timestamps stay null and round-trip as None: the receiver
        // must never fabricate a duration the node did not report.
        let without_timestamps = Command::SessionEvent {
            session_id: "s1".to_owned(),
            seq: 8,
            kind: "agent_message".to_owned(),
            payload_json: "{}".to_owned(),
            fd_started_at: None,
            fd_finished_at: None,
        };
        let frame = encode(&without_timestamps).expect("encode session event without timestamps");
        assert!(
            frame.contains(r#""fd_started_at":null"#) && frame.contains(r#""fd_finished_at":null"#),
            "missing fd_ timestamps must stay null: {frame}"
        );
        let decoded: Command = decode(&frame).expect("decode session event without timestamps");
        assert_eq!(decoded, without_timestamps);
    }

    #[test]
    fn update_command_wire_tags_and_round_trip() {
        // Exact frames pin the snake_case tags and every field name/value. The
        // protocol layer never inspects `download_url` — an unsafe scheme must
        // survive the round trip byte-for-byte so the worker (not serde) is the
        // single place that rejects it.
        let cases: Vec<(Command, &str, &str)> = vec![
            (
                Command::UpdateRequest {
                    version: "0.9.0".to_owned(),
                    download_url: "https://example.test/fdnode-0.9.0".to_owned(),
                    sha256: "deadbeef".to_owned(),
                },
                "update_request",
                r#"{"command":"update_request","version":"0.9.0","download_url":"https://example.test/fdnode-0.9.0","sha256":"deadbeef"}"#,
            ),
            (
                Command::UpdateRequest {
                    version: "0.9.0".to_owned(),
                    download_url: "file:///etc/passwd".to_owned(),
                    sha256: "deadbeef".to_owned(),
                },
                "update_request",
                r#"{"command":"update_request","version":"0.9.0","download_url":"file:///etc/passwd","sha256":"deadbeef"}"#,
            ),
            (
                Command::UpdateStatus {
                    node_id: "node-a".to_owned(),
                    phase: "downloading".to_owned(),
                    error: None,
                },
                "update_status",
                r#"{"command":"update_status","node_id":"node-a","phase":"downloading","error":null}"#,
            ),
            (
                Command::UpdateStatus {
                    node_id: "node-b".to_owned(),
                    phase: "error".to_owned(),
                    error: Some("sha256 mismatch".to_owned()),
                },
                "update_status",
                r#"{"command":"update_status","node_id":"node-b","phase":"error","error":"sha256 mismatch"}"#,
            ),
        ];

        for (command, tag, expected_frame) in cases {
            let frame = encode(&command).expect("encode update command");
            assert!(
                frame.contains(&format!(r#""command":"{tag}""#)),
                "{tag} frame must carry the command tag: {frame}"
            );
            assert_eq!(frame, expected_frame, "{tag} wire shape must stay exact");
            let decoded: Command = decode(&frame).expect("decode update command");
            assert_eq!(decoded, command);
        }
    }

    #[test]
    fn unknown_type_is_error_not_panic() {
        let result: Result<Command, ProtocolError> = decode(r#"{"command":"__unknown__"}"#);
        let error = result.expect_err("unknown command must fail");
        assert_eq!(error.to_string(), "unknown protocol message type");
        assert!(Error::source(&error).is_none());

        // A session-shaped but unknown tag is ignored the same way, never a panic.
        let unknown_session: Result<Command, ProtocolError> =
            decode(r#"{"command":"session_unknown"}"#);
        assert!(matches!(unknown_session, Err(ProtocolError::UnknownType)));

        // A future-looking unknown tag carrying session fields is ignored too:
        // serde rejects the tag before any field is interpreted, so the frame
        // cannot crash the decoder or leak into a known command.
        let unknown_with_fields: Result<Command, ProtocolError> =
            decode(r#"{"command":"session_list_next","agent_id":"dsh","cwd":"/work"}"#);
        assert!(matches!(
            unknown_with_fields,
            Err(ProtocolError::UnknownType)
        ));

        // An unknown update-shaped tag is ignored the same way — adding the two
        // update variants must not make a future/unknown update command decode
        // into a known one or crash the decoder.
        let unknown_update: Result<Command, ProtocolError> =
            decode(r#"{"command":"update_rollback","version":"1.0.0"}"#);
        assert!(matches!(unknown_update, Err(ProtocolError::UnknownType)));
    }

    #[test]
    fn non_string_command_is_decode_error() {
        let result: Result<Command, ProtocolError> = decode(r#"{"command":42}"#);
        let error = result.expect_err("non-string command must fail");
        assert!(matches!(error, ProtocolError::Decode(_)));
    }

    #[test]
    fn invalid_json_is_decode_error() {
        let result: Result<Hello, ProtocolError> = decode("not json");
        let error = result.expect_err("invalid JSON must fail");
        assert!(error.to_string().contains("protocol decode failed"));
        assert!(Error::source(&error).is_some());
    }

    #[test]
    fn shape_mismatch_is_decode_error() {
        let result: Result<Hello, ProtocolError> = decode(r#"{"node_id":42}"#);
        let error = result.expect_err("shape mismatch must fail");
        assert!(error.to_string().contains("protocol decode failed"));
        assert!(Error::source(&error).is_some());
    }

    struct AlwaysFails;

    impl Serialize for AlwaysFails {
        fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom("cannot serialize"))
        }
    }

    #[test]
    fn display_and_source_cover_all_error_variants() {
        let unknown = ProtocolError::UnknownType;
        assert_eq!(unknown.to_string(), "unknown protocol message type");
        assert!(Error::source(&unknown).is_none());

        let encode_err = encode(&AlwaysFails).expect_err("serialize must fail");
        assert!(encode_err.to_string().contains("protocol encode failed"));
        assert!(Error::source(&encode_err).is_some());

        let decode_err = decode::<Hello>("bad").expect_err("deserialize must fail");
        assert!(decode_err.to_string().contains("protocol decode failed"));
        assert!(Error::source(&decode_err).is_some());
    }

    #[test]
    fn millis_since_epoch_covers_success_and_clock_errors() {
        let epoch = std::time::UNIX_EPOCH;
        assert_eq!(super::millis_since_epoch(epoch).expect("epoch"), 0);
        let later = epoch + std::time::Duration::from_millis(1500);
        assert_eq!(super::millis_since_epoch(later).expect("later"), 1500);

        let before = epoch - std::time::Duration::from_secs(1);
        assert_eq!(
            super::millis_since_epoch(before).expect_err("before epoch"),
            ClockError::BeforeEpoch
        );
        let too_large = epoch + std::time::Duration::from_millis(u64::MAX);
        assert_eq!(
            super::millis_since_epoch(too_large).expect_err("out of range"),
            ClockError::OutOfRange
        );
        assert_eq!(
            ClockError::BeforeEpoch.to_string(),
            "system clock before Unix epoch"
        );
        assert_eq!(
            ClockError::OutOfRange.to_string(),
            "timestamp out of i64 range"
        );
    }

    #[test]
    fn now_millis_returns_a_monotonic_timestamp() {
        let before = millis_since_epoch(std::time::SystemTime::now()).expect("before");
        let now = super::now_millis().expect("now");
        let after = millis_since_epoch(std::time::SystemTime::now()).expect("after");
        assert!(
            before <= now && now <= after,
            "now_millis must land around the current time: {before} <= {now} <= {after}"
        );
    }

    #[test]
    fn update_phase_as_str_and_serde_round_trip_preserve_all_twelve_variants() {
        use super::UpdatePhase;

        let cases: [(UpdatePhase, &str, &str); 12] = [
            (UpdatePhase::Idle, "idle", r#""idle""#),
            (UpdatePhase::Downloading, "downloading", r#""downloading""#),
            (UpdatePhase::Verifying, "verifying", r#""verifying""#),
            (UpdatePhase::Replacing, "replacing", r#""replacing""#),
            (UpdatePhase::Restarting, "restarting", r#""restarting""#),
            (UpdatePhase::Error, "error", r#""error""#),
            (UpdatePhase::Requested, "requested", r#""requested""#),
            (
                UpdatePhase::StartingNew,
                "starting_new",
                r#""starting_new""#,
            ),
            (UpdatePhase::Committed, "committed", r#""committed""#),
            (
                UpdatePhase::RollingBack,
                "rolling_back",
                r#""rolling_back""#,
            ),
            (UpdatePhase::RolledBack, "rolled_back", r#""rolled_back""#),
            (UpdatePhase::Failed, "failed", r#""failed""#),
        ];

        let mut seen = std::collections::BTreeSet::new();
        for (phase, expected_str, expected_json) in cases {
            assert_eq!(phase.as_str(), expected_str);
            assert_eq!(
                UpdatePhase::from_wire(expected_str),
                Some(phase),
                "from_wire must invert as_str"
            );
            let frame = serde_json::to_string(&phase).expect("encode phase");
            assert_eq!(frame, expected_json, "wire form must stay snake_case");
            let decoded: UpdatePhase = serde_json::from_str(&frame).expect("decode phase");
            assert_eq!(decoded, phase);
            assert!(
                seen.insert(expected_str),
                "duplicate wire spelling {expected_str}"
            );
        }
        assert_eq!(seen.len(), 12, "all twelve distinct phases must round-trip");
        assert_eq!(
            UpdatePhase::from_wire("unknown_phase"),
            None,
            "unknown wire form must be rejected"
        );
    }

    #[test]
    fn update_phase_local_commit_signal_covers_exact_phases() {
        use super::UpdatePhase;
        for phase in [
            UpdatePhase::Requested,
            UpdatePhase::StartingNew,
            UpdatePhase::Replacing,
            UpdatePhase::Restarting,
        ] {
            assert!(
                phase.is_local_commit_phase(),
                "{phase:?} must write the local commit signal"
            );
        }
        for phase in [
            UpdatePhase::Idle,
            UpdatePhase::Downloading,
            UpdatePhase::Verifying,
            UpdatePhase::Error,
            UpdatePhase::Committed,
            UpdatePhase::RollingBack,
            UpdatePhase::RolledBack,
            UpdatePhase::Failed,
        ] {
            assert!(
                !phase.is_local_commit_phase(),
                "{phase:?} must not write the local commit signal"
            );
        }
    }

    #[test]
    fn capability_constants_are_stable_wire_tokens() {
        assert_eq!(super::CAPABILITY_ACP, "acp");
        assert_eq!(super::CAPABILITY_UPDATE, "update");
        assert_eq!(super::CAPABILITY_TASK, "task");
    }

    #[test]
    fn task_assign_wire_tag_and_fields_round_trip() {
        let cases: Vec<(TaskAssignRequest, &str)> = vec![
            (
                sample_task_assign(),
                r#"{"command":"task_assign","execution_id":"exec-1","task_id":"task-1","project_id":"proj-1","node_id":"node-a","agent_id":"dsh","cwd":"/work/proj","worktree_path":"/work/proj/.worktrees/task-1","prompt":"implement feature","done_when_criteria":"tests pass","done_when_description":"all checks green","needs_human_acceptance":true,"fd_credentials":[],"fd_skills":[]}"#,
            ),
            (
                TaskAssignRequest {
                    done_when_criteria: None,
                    needs_human_acceptance: false,
                    ..sample_task_assign()
                },
                r#"{"command":"task_assign","execution_id":"exec-1","task_id":"task-1","project_id":"proj-1","node_id":"node-a","agent_id":"dsh","cwd":"/work/proj","worktree_path":"/work/proj/.worktrees/task-1","prompt":"implement feature","done_when_criteria":null,"done_when_description":"all checks green","needs_human_acceptance":false,"fd_credentials":[],"fd_skills":[]}"#,
            ),
        ];

        for (request, expected_frame) in cases {
            let frame = encode(&Command::TaskAssign(request.clone())).expect("encode task assign");
            assert!(
                frame.contains(r#""command":"task_assign""#),
                "task_assign must use snake_case tag: {frame}"
            );
            assert!(
                !frame.contains("fd_profile_id"),
                "absent profile fields stay off the legacy wire shape: {frame}"
            );
            assert_eq!(
                frame, expected_frame,
                "task_assign wire shape must stay exact"
            );
            let legacy: TaskAssignRequest =
                serde_json::from_str(&expected_frame[expected_frame.find('{').expect("object")..])
                    .expect("legacy frame without profile fields decodes");
            assert_eq!(legacy, request, "serde defaults keep old frames readable");
            let decoded: Command = decode(&frame).expect("decode task assign");
            assert_eq!(decoded, Command::TaskAssign(request));
        }
    }

    #[test]
    fn task_assign_profile_fields_round_trip() {
        let request = TaskAssignRequest {
            fd_profile_id: Some("profile-1".to_owned()),
            fd_credentials: vec![TaskCredential {
                credential_id: "cred-1".to_owned(),
                secret: "s3cret".to_owned(),
            }],
            fd_skills: vec![TaskSkill {
                skill_id: "skill-1".to_owned(),
                path: "SKILL.md".to_owned(),
                content: "# skill".to_owned(),
            }],
            fd_mcps: vec![TaskMcp {
                mcp_id: "mcp-1".to_owned(),
                name: "filesystem".to_owned(),
                transport: "stdio".to_owned(),
                command: Some("npx".to_owned()),
                args_json: Some("[\"-y\",\"server\"]".to_owned()),
                url: None,
                env_json: None,
            }],
            fd_pre_actions_json: Some(r#"["npm ci"]"#.to_owned()),
            ..sample_task_assign()
        };
        let frame = encode(&Command::TaskAssign(request.clone())).expect("encode profile frame");
        assert!(frame.contains(r#""fd_profile_id":"profile-1""#), "{frame}");
        assert!(frame.contains(r#""credential_id":"cred-1""#), "{frame}");
        assert!(frame.contains(r#""skill_id":"skill-1""#), "{frame}");
        assert!(frame.contains(r#""mcp_id":"mcp-1""#), "{frame}");
        assert!(frame.contains(r#""command":"npx""#), "{frame}");
        match decode(&frame).expect("decode profile frame") {
            Command::TaskAssign(decoded) => assert_eq!(decoded, request),
            other => panic!("expected TaskAssign, got {other:?}"),
        }
    }

    #[test]
    fn task_state_report_wire_tag_and_fields_round_trip() {
        use vocabulary::{TaskState, TASK_STATE_FAILED, TASK_STATE_REVIEW};

        let finished = TaskStateReportPacket {
            state: TaskState::from_wire(TASK_STATE_REVIEW).expect("review state"),
            reason: None,
            output_json: Some(r#"{"summary":"ok"}"#.to_owned()),
            finished_at: Some(1_700_000_999),
            ..sample_task_state_report()
        };
        let failed = TaskStateReportPacket {
            state: TaskState::from_wire(TASK_STATE_FAILED).expect("failed state"),
            reason: Some("build failed".to_owned()),
            ..sample_task_state_report()
        };
        let cases: Vec<(TaskStateReportPacket, &str)> = vec![
            (
                sample_task_state_report(),
                r#"{"command":"task_state_report","execution_id":"exec-1","task_id":"task-1","node_id":"node-a","state":"running","reason":null,"output_json":null,"finished_at":null}"#,
            ),
            (
                finished,
                r#"{"command":"task_state_report","execution_id":"exec-1","task_id":"task-1","node_id":"node-a","state":"review","reason":null,"output_json":"{\"summary\":\"ok\"}","finished_at":1700000999}"#,
            ),
            (
                failed,
                r#"{"command":"task_state_report","execution_id":"exec-1","task_id":"task-1","node_id":"node-a","state":"failed","reason":"build failed","output_json":null,"finished_at":null}"#,
            ),
        ];

        for (report, expected_frame) in cases {
            let frame = encode(&Command::TaskStateReport(report.clone())).expect("encode report");
            assert!(
                frame.contains(r#""command":"task_state_report""#),
                "task_state_report must use snake_case tag: {frame}"
            );
            assert_eq!(
                frame, expected_frame,
                "task_state_report wire shape must stay exact"
            );
            let decoded: Command = decode(&frame).expect("decode report");
            assert_eq!(decoded, Command::TaskStateReport(report));
        }
    }

    #[test]
    fn unknown_task_state_is_a_decode_error_not_a_panic() {
        let frame = r#"{"command":"task_state_report","execution_id":"exec-1","task_id":"task-1","node_id":"node-a","state":"cancelled","reason":null,"output_json":null,"finished_at":null}"#;
        let result: Result<Command, ProtocolError> = decode(frame);
        let error = result.expect_err("unknown task state must fail");
        assert!(
            matches!(error, ProtocolError::Decode(_)),
            "unknown state must be a decode error, not UnknownType: {error}"
        );
        assert!(
            error.to_string().contains("cancelled"),
            "error must name the rejected state: {error}"
        );

        let non_string = r#"{"command":"task_state_report","execution_id":"e","task_id":"t","node_id":"n","state":42,"reason":null,"output_json":null,"finished_at":null}"#;
        let result: Result<Command, ProtocolError> = decode(non_string);
        assert!(matches!(result, Err(ProtocolError::Decode(_))));
    }

    #[test]
    fn task_state_report_node_id_is_only_an_identity_claim() {
        let report = sample_task_state_report();
        assert!(report.node_id_matches("node-a"));
        assert!(
            !report.node_id_matches("node-b"),
            "a claim never establishes identity"
        );
    }

    #[test]
    fn project_archive_ack_wire_tag_and_round_trip() {
        for ack in [
            Command::ProjectArchiveAck {
                project_id: "proj-1".to_owned(),
                ok: true,
                error: None,
            },
            Command::ProjectArchiveAck {
                project_id: "proj-1".to_owned(),
                ok: false,
                error: Some("project is busy".to_owned()),
            },
        ] {
            let frame = encode(&ack).expect("encode archive ack");
            assert!(
                frame.contains(r#""command":"project_archive_ack""#),
                "project_archive_ack must use snake_case tag: {frame}"
            );
            let decoded: Command = decode(&frame).expect("decode archive ack");
            assert_eq!(decoded, ack);
        }
    }

    #[test]
    fn heartbeat_load_defaults_when_missing() {
        for load in [
            serde_json::Value::Null,
            serde_json::json!({}),
            serde_json::json!({ "cpu": 0.25 }),
        ] {
            let heartbeat = Heartbeat {
                load,
                ..sample_heartbeat()
            };
            assert_eq!(heartbeat.load_metrics(), LoadMetrics::default());
        }
    }

    #[test]
    fn heartbeat_load_reads_present_values() {
        let heartbeat = Heartbeat {
            load: serde_json::json!({
                HEARTBEAT_LOAD_AVG: 0.5,
                HEARTBEAT_MEMORY_FREE_RATIO: 0.75,
                HEARTBEAT_CPU_USAGE: 0.25,
            }),
            ..sample_heartbeat()
        };
        assert_eq!(
            heartbeat.load_metrics(),
            LoadMetrics {
                load_avg: Some(0.5),
                memory_free_ratio: Some(0.75),
                cpu_usage: Some(0.25),
            }
        );
        let frame = encode(&heartbeat).expect("encode heartbeat with load");
        let decoded: Heartbeat = decode(&frame).expect("decode heartbeat with load");
        assert_eq!(decoded.load_metrics(), heartbeat.load_metrics());
    }

    #[test]
    fn heartbeat_load_rejects_abnormal_values_without_panicking() {
        let heartbeat = Heartbeat {
            load: serde_json::json!({
                HEARTBEAT_LOAD_AVG: -0.1,
                HEARTBEAT_MEMORY_FREE_RATIO: 1.5,
                HEARTBEAT_CPU_USAGE: "hot",
            }),
            ..sample_heartbeat()
        };
        assert_eq!(heartbeat.load_metrics(), LoadMetrics::default());
        assert_eq!(super::valid_load_ratio(Some(f64::NAN)), None);
        assert_eq!(super::valid_load_ratio(Some(f64::INFINITY)), None);
        assert_eq!(super::valid_load_ratio(Some(-0.01)), None);
        assert_eq!(super::valid_load_ratio(Some(1.01)), None);
        assert_eq!(super::valid_load_ratio(Some(0.0)), Some(0.0));
        assert_eq!(super::valid_load_ratio(Some(1.0)), Some(1.0));
        assert_eq!(super::valid_load_ratio(None), None);
    }

    #[test]
    fn stage1_wire_constants_and_task_state_mapping_are_shared() {
        use vocabulary::{
            TaskState, EXECUTION_STATE_DONE, EXECUTION_STATE_FAILED, EXECUTION_STATE_PENDING,
            EXECUTION_STATE_QUEUED, EXECUTION_STATE_REVIEW, EXECUTION_STATE_RUNNING,
            TASK_STATE_DONE, TASK_STATE_FAILED, TASK_STATE_PENDING, TASK_STATE_QUEUED,
            TASK_STATE_REVIEW, TASK_STATE_RUNNING,
        };

        let states = [
            TASK_STATE_PENDING,
            TASK_STATE_QUEUED,
            TASK_STATE_RUNNING,
            TASK_STATE_REVIEW,
            TASK_STATE_DONE,
            TASK_STATE_FAILED,
        ];
        assert_eq!(
            states,
            ["pending", "queued", "running", "review", "done", "failed"]
        );
        assert_eq!(
            [
                EXECUTION_STATE_PENDING,
                EXECUTION_STATE_QUEUED,
                EXECUTION_STATE_RUNNING,
                EXECUTION_STATE_REVIEW,
                EXECUTION_STATE_DONE,
                EXECUTION_STATE_FAILED,
            ],
            states,
            "execution wire values mirror task states"
        );

        let expected: [(TaskState, &str); 6] = [
            (TaskState::Pending, TASK_STATE_PENDING),
            (TaskState::Queued, TASK_STATE_QUEUED),
            (TaskState::Running, TASK_STATE_RUNNING),
            (TaskState::Review, TASK_STATE_REVIEW),
            (TaskState::Done, TASK_STATE_DONE),
            (TaskState::Failed, TASK_STATE_FAILED),
        ];
        for (state, wire) in expected {
            assert_eq!(state.as_str(), wire);
            assert_eq!(TaskState::from_wire(wire), Some(state));
            assert_eq!(
                serde_json::to_string(&state).expect("encode state"),
                format!(r#""{wire}""#)
            );
        }
        assert_eq!(TaskState::from_wire("cancelled"), None);
        assert_eq!(TASK_STATE_FAILED, "failed");
    }

    #[test]
    fn update_state_file_defaults_missing_fields_but_requires_target_version() {
        use super::UpdateStateFile;

        let minimal = r#"{"target_version":"0.9.0"}"#;
        let parsed: UpdateStateFile = serde_json::from_str(minimal).expect("minimal state file");
        assert_eq!(parsed.phase, super::UpdatePhase::Idle);
        assert_eq!(parsed.target_version, "0.9.0");
        assert_eq!(parsed.old_version, "");
        assert_eq!(parsed.staged_path, "");
        assert_eq!(parsed.rollback_path, "");
        assert_eq!(parsed.sha256, "");
        assert_eq!(parsed.attempt, 0);

        let full = r#"{"phase":"requested","target_version":"0.9.0","old_version":"0.8.0","staged_path":"/tmp/fdnode.next.tmp","rollback_path":"/tmp/fdnode.bak","sha256":"deadbeef","attempt":2}"#;
        let parsed: UpdateStateFile = serde_json::from_str(full).expect("full state file");
        assert_eq!(parsed.phase, super::UpdatePhase::Requested);
        assert_eq!(parsed.target_version, "0.9.0");
        assert_eq!(parsed.old_version, "0.8.0");
        assert_eq!(parsed.staged_path, "/tmp/fdnode.next.tmp");
        assert_eq!(parsed.rollback_path, "/tmp/fdnode.bak");
        assert_eq!(parsed.sha256, "deadbeef");
        assert_eq!(parsed.attempt, 2);

        let no_target = r#"{"phase":"idle"}"#;
        assert!(
            serde_json::from_str::<UpdateStateFile>(no_target).is_err(),
            "target_version is the one required field"
        );
    }

    #[test]
    fn update_progress_round_trip_and_defaults() {
        use super::{UpdatePhase, UpdateProgress};

        let full = UpdateProgress {
            phase: UpdatePhase::Error,
            progress: 0.5,
            error: Some("sha256 mismatch".to_owned()),
        };
        let frame = serde_json::to_string(&full).expect("encode progress");
        assert_eq!(
            frame,
            r#"{"phase":"error","progress":0.5,"error":"sha256 mismatch"}"#
        );
        let decoded: UpdateProgress = serde_json::from_str(&frame).expect("decode progress");
        assert_eq!(decoded, full);

        let minimal: UpdateProgress =
            serde_json::from_str(r#"{"phase":"downloading"}"#).expect("minimal progress");
        assert_eq!(minimal.phase, UpdatePhase::Downloading);
        assert_eq!(minimal.progress, 0.0);
        assert_eq!(minimal.error, None);
    }

    #[test]
    fn version_is_lower_compares_numeric_segments_and_rejects_malformed() {
        use super::{version_is_lower, VersionError};

        assert_eq!(version_is_lower("0.8.0", "0.9.0"), Ok(true));
        assert_eq!(version_is_lower("0.9.0", "0.8.0"), Ok(false));
        assert_eq!(version_is_lower("0.9.0", "0.9.0"), Ok(false));
        assert_eq!(version_is_lower("1.0.0", "0.9.9"), Ok(false));
        assert_eq!(version_is_lower("0.9.9", "1.0.0"), Ok(true));

        assert_eq!(version_is_lower("", "0.9.0"), Err(VersionError::Empty));
        assert_eq!(version_is_lower("0.8.0", ""), Err(VersionError::Empty));
        assert_eq!(
            version_is_lower("0.9", "0.9.0"),
            Err(VersionError::SegmentCount {
                current: 2,
                target: 3
            })
        );
        assert_eq!(
            version_is_lower("0.9.0", "0.9"),
            Err(VersionError::SegmentCount {
                current: 3,
                target: 2
            })
        );
        assert_eq!(
            version_is_lower("0.9.x", "0.9.0"),
            Err(VersionError::NonNumeric {
                version: "0.9.x".to_owned(),
                segment: "x".to_owned()
            })
        );
        assert_eq!(
            version_is_lower("0.9.", "0.9.0"),
            Err(VersionError::NonNumeric {
                version: "0.9.".to_owned(),
                segment: "".to_owned()
            })
        );

        // Display must be readable for every error variant (dimension 18).
        assert!(VersionError::Empty.to_string().contains("empty"));
        assert!(VersionError::SegmentCount {
            current: 1,
            target: 2
        }
        .to_string()
        .contains("1 vs 2"));
        assert!(VersionError::NonNumeric {
            version: "0.9.x".to_owned(),
            segment: "x".to_owned()
        }
        .to_string()
        .contains("x"));
    }

    #[test]
    fn node_update_exit_code_is_distinct_from_rex_doc_values() {
        use super::NODE_UPDATE_EXIT_CODE;

        assert_eq!(NODE_UPDATE_EXIT_CODE, 99);
        assert_ne!(
            NODE_UPDATE_EXIT_CODE, 10,
            "must not copy REX update.rs comment"
        );
        assert_ne!(
            NODE_UPDATE_EXIT_CODE, 42,
            "must not copy REX updater.rs comment"
        );
    }
}
