//! Device ingress WebSocket endpoint.
//!
//! Handles the signed hello handshake, heartbeat updates and disconnect
//! bookkeeping. The wire decision logic lives in pure helpers so it can be
//! tested independently of the network transport.

use std::error::Error;
use std::fmt;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::auth;
use futures_util::{SinkExt, StreamExt};
use protocol::{
    AgentScanReportPacket, Command, HeartbeatPacket, HelloAck, HelloPacket, JoinAckPacket,
    JoinRequest, UpdatePhase,
};
use storage::{AgentScan, ConsumeOutcome, Device, Storage, DEVICE_STATUS_ONLINE};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

/// Shared detail for rejected agent-scan reports.
const AGENT_SCAN_REJECTED: &str = "agent scan identity or signature rejected";

/// Shared detail for session reports that fail ownership or session checks.
/// The same message is used for every failure so a node cannot enumerate
/// sessions belonging to other devices.
const SESSION_REJECTED: &str = "session report rejected";

/// Event kind recorded for each applied task-state report.
const TASK_STATE_REPORT_KIND: &str = "task_state_report";

/// Version the Hub will update nodes to. The Hub and fdnode ship from the same
/// workspace, so its own crate version is the target version.
const HUB_VERSION: &str = env!("CARGO_PKG_VERSION");

/// How long a `requested` phase is trusted before the Hub may offer the same
/// update again. A command written to storage can still fail to reach the
/// node; without this expiry such a node would sit in `requested` forever.
const UPDATE_REQUEST_TTL_MS: i64 = 120_000;

/// Merge the protocol's validated load signals into the heartbeat's `load`
/// object. Invalid values are left untouched so the read path can still see
/// what the node sent, while valid ratios are normalised under their stable
/// protocol keys.
fn heartbeat_load_meta(hb: &protocol::Heartbeat) -> serde_json::Value {
    let metrics = hb.load_metrics();
    match hb.load.clone() {
        serde_json::Value::Object(mut load) => {
            if let Some(value) = metrics.load_avg {
                load.insert(
                    protocol::HEARTBEAT_LOAD_AVG.to_owned(),
                    serde_json::json!(value),
                );
            }
            if let Some(value) = metrics.memory_free_ratio {
                load.insert(
                    protocol::HEARTBEAT_MEMORY_FREE_RATIO.to_owned(),
                    serde_json::json!(value),
                );
            }
            if let Some(value) = metrics.cpu_usage {
                load.insert(
                    protocol::HEARTBEAT_CPU_USAGE.to_owned(),
                    serde_json::json!(value),
                );
            }
            serde_json::Value::Object(load)
        }
        other => other,
    }
}

fn heartbeat_owned_meta(hb: &protocol::Heartbeat) -> [(&'static str, serde_json::Value); 4] {
    [
        ("node_version", serde_json::json!(hb.node_version)),
        ("capabilities", serde_json::json!(hb.capabilities)),
        ("load", heartbeat_load_meta(hb)),
        ("sessions", serde_json::json!(hb.sessions)),
    ]
}

/// Whether a stored `requested` phase has outlived its request. A missing
/// timestamp is deliberately *not* stale: we cannot prove the node abandoned
/// the update, so fail safe and never emit a speculative duplicate.
fn requested_is_stale(requested_at: Option<i64>, now: i64, ttl_ms: i64) -> bool {
    requested_at.is_some_and(|at| now.saturating_sub(at) >= ttl_ms)
}

/// Whether a phase permits a fresh `UpdateRequest`. Terminal/idle phases do;
/// `committed` only when it targeted a different Hub version (a Hub upgrade
/// must re-push), and every in-flight phase is left alone. Unknown phase
/// strings stay blocked rather than being guessed as idle.
fn update_phase_allows_request(
    phase: &str,
    stored_target: Option<&str>,
    hub_version: &str,
) -> bool {
    if phase.is_empty() {
        return true;
    }
    match UpdatePhase::from_wire(phase) {
        Some(UpdatePhase::Idle | UpdatePhase::RolledBack | UpdatePhase::Failed) => true,
        Some(UpdatePhase::Committed) => stored_target != Some(hub_version),
        Some(_) | None => false,
    }
}

/// The single best-effort reader for device `meta_json`. Malformed JSON and
/// non-object JSON degrade to an empty map and are reported instead of being
/// silently swallowed at every call site.
pub(crate) fn parse_meta_object(meta_json: &str) -> serde_json::Map<String, serde_json::Value> {
    match serde_json::from_str::<serde_json::Value>(meta_json) {
        Ok(serde_json::Value::Object(map)) => map,
        Ok(_) => {
            eprintln!("hub: device meta_json is not a JSON object; using empty metadata");
            serde_json::Map::new()
        }
        Err(error) => {
            eprintln!("hub: cannot parse device meta_json: {error}; using empty metadata");
            serde_json::Map::new()
        }
    }
}

/// Read `update_phase` from a parsed device meta object. A missing or
/// non-string key is treated as `idle` so a bad stored value can never wedge
/// updates permanently; the caller never panics on malformed data.
fn meta_update_phase(meta: &serde_json::Map<String, serde_json::Value>) -> String {
    meta.get("update_phase")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// Compare a node version with the Hub version without discarding the reason
/// a comparison failed. The returned message is emitted by the caller; tests
/// can assert it directly without capturing stderr.
fn version_behind_with_error(node_version: &str) -> (bool, Option<String>) {
    match protocol::version_is_lower(node_version, HUB_VERSION) {
        Ok(lower) => (lower, None),
        Err(error) => (
            false,
            Some(format!(
                "fdnode: cannot compare node version {node_version}: {error}"
            )),
        ),
    }
}

/// One shared rejection message for every failed join attempt, so an attacker
/// cannot distinguish an unknown token from one that was already redeemed.
const JOIN_REJECTED: &str = "invalid or used join token";

/// Errors reported by the device ingress subsystem.
#[derive(Debug)]
pub enum IngressError {
    /// Local socket could not be parsed or bound.
    Bind(String),
    /// Accepting a TCP connection failed.
    Accept(String),
    /// Hello identity fields could not be verified.
    InvalidHello(String),
    /// Device identity or signature was rejected.
    Unauthorized(String),
    /// Persistent store rejected an operation.
    Storage(String),
    /// Frame encoding or decoding failed.
    Protocol(String),
    /// System clock is unusable for recording receive time.
    Clock(String),
}

impl fmt::Display for IngressError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bind(msg)
            | Self::Accept(msg)
            | Self::InvalidHello(msg)
            | Self::Unauthorized(msg)
            | Self::Storage(msg)
            | Self::Protocol(msg)
            | Self::Clock(msg) => write!(f, "{msg}"),
        }
    }
}

impl Error for IngressError {}

impl From<protocol::ProtocolError> for IngressError {
    fn from(error: protocol::ProtocolError) -> Self {
        Self::Protocol(error.to_string())
    }
}

impl From<storage::StorageError> for IngressError {
    fn from(error: storage::StorageError) -> Self {
        let detail = match &error {
            storage::StorageError::Open(source) | storage::StorageError::Query(source) => source,
        };
        Self::Storage(detail.to_string())
    }
}

impl From<identity::IdentityError> for IngressError {
    fn from(error: identity::IdentityError) -> Self {
        Self::InvalidHello(error.to_string())
    }
}

/// Verify a hello packet and register the device as online.
pub fn handle_hello(
    packet: &HelloPacket,
    storage: &Storage,
    now: i64,
) -> Result<HelloAck, IngressError> {
    let vk = identity::verifying_key_from_bytes(&packet.public_key)?;
    let expected_id = identity::node_id(&vk);
    let expected_fp = identity::fingerprint(&vk);
    if expected_id != packet.hello.node_id || expected_fp != packet.hello.fingerprint {
        return Err(IngressError::Unauthorized(
            "fingerprint does not match public key".into(),
        ));
    }
    let ok = identity::verify_hello(
        &packet.public_key,
        &packet.signature,
        &packet.hello.node_id,
        &packet.hello.fingerprint,
        &packet.hello.capabilities,
    )?;
    if !ok {
        return Err(IngressError::Unauthorized("bad hello signature".into()));
    }
    // A reconnecting device must keep its user-assigned display name: hello
    // carries only identity, never a client-supplied name.
    let display_name = storage
        .get_device(&packet.hello.node_id)?
        .map(|device| device.display_name)
        .unwrap_or_default();
    storage.upsert_device(&Device {
        node_id: packet.hello.node_id.clone(),
        fingerprint: packet.hello.fingerprint.clone(),
        display_name,
        status: DEVICE_STATUS_ONLINE.into(),
        last_heartbeat: Some(now),
        meta_json: serde_json::json!({ "capabilities": packet.hello.capabilities }).to_string(),
        created_at: now,
    })?;
    Ok(ACCEPTED_HELLO_ACK)
}

/// The single accepted-hello response. `handle_hello` returns an `Err` for
/// every rejection, so a successful hello always answers `ok: true`; keeping
/// the value here prevents the sync and actor paths from drifting apart.
const ACCEPTED_HELLO_ACK: HelloAck = HelloAck { ok: true };

/// Redeem a one-time join token. The raw token is hashed with the same
/// SHA-256 helper the web auth path uses; only the hash ever reaches storage.
/// Every rejection returns the same public message regardless of whether the
/// token was unknown or already consumed.
/// Revoking a token never disconnects an admitted device; it only affects
/// future `Join` attempts.
pub fn handle_join(
    request: &JoinRequest,
    storage: &Storage,
    now: i64,
) -> Result<JoinAckPacket, IngressError> {
    let hash = auth::token_hash(&request.token);
    match storage.consume_join_token(&hash, now)? {
        ConsumeOutcome::Consumed => Ok(JoinAckPacket {
            ok: true,
            error: None,
        }),
        ConsumeOutcome::AlreadyUsed | ConsumeOutcome::NotFound => Ok(JoinAckPacket {
            ok: false,
            error: Some(JOIN_REJECTED.to_owned()),
        }),
    }
}

/// Record a signed heartbeat, refreshing the device's online status and
/// metadata. The claimed node_id/fingerprint are re-derived from the packet's
/// public key; an unregistered or spoofed device is rejected.
///
/// Returns an `UpdateRequest` when this heartbeat makes the node eligible for
/// a Node update: its version is behind the Hub's, it declared the `update`
/// capability, and its stored `update_phase` allows a fresh request. Every
/// other case returns `None`; the decision is idempotent because offering an
/// update writes `update_phase = requested`, which suppresses further offers.
pub fn handle_heartbeat(
    packet: &HeartbeatPacket,
    storage: &Storage,
) -> Result<Option<Command>, IngressError> {
    let hb = &packet.heartbeat;
    let valid = identity::verify_heartbeat_claim(&identity::HeartbeatClaim {
        public_key_bytes: &packet.public_key,
        signature_bytes: &packet.signature,
        claimed_node_id: &hb.node_id,
        timestamp: hb.timestamp,
        node_version: &hb.node_version,
        capabilities: &hb.capabilities,
        load: &hb.load,
        sessions: &hb.sessions,
    })?;
    if !valid {
        return Err(IngressError::Unauthorized(
            "heartbeat identity or signature rejected".into(),
        ));
    }
    let Some(existing) = storage.get_device(&hb.node_id)? else {
        return Err(IngressError::Unauthorized(
            "heartbeat from unregistered device".into(),
        ));
    };
    if existing.fingerprint.is_empty() {
        return Err(IngressError::Unauthorized(
            "registered device has no fingerprint".into(),
        ));
    }
    // `last_heartbeat` is the Hub receive time, not the client-signed timestamp.
    // A signed timestamp can be replayed; the receive time cannot be forged by
    // the node and is what "is this device still alive?" must be based on.
    let received_at = now_millis()?;
    let prior_meta = parse_meta_object(&existing.meta_json);
    let prior_phase = meta_update_phase(&prior_meta);
    let prior_target = prior_meta
        .get("update_target_version")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let prior_requested_at = prior_meta
        .get("update_requested_at")
        .and_then(serde_json::Value::as_i64);
    // An unparseable node version is not worth tearing down the connection
    // for; it simply means we cannot prove the node is behind, so no update
    // is offered. The failure is reported so operators can spot bad nodes.
    let (version_behind, compare_error) = version_behind_with_error(&hb.node_version);
    if let Some(message) = compare_error {
        eprintln!("{message}");
    }
    let phase_allows =
        update_phase_allows_request(&prior_phase, prior_target.as_deref(), HUB_VERSION);
    let stale_request = prior_phase == UpdatePhase::Requested.as_str()
        && requested_is_stale(prior_requested_at, received_at, UPDATE_REQUEST_TTL_MS);
    let should_update = version_behind
        && hb
            .capabilities
            .iter()
            .any(|cap| cap == protocol::CAPABILITY_UPDATE)
        && (phase_allows || stale_request);
    // Preserve keys written by UpdateStatus frames (update_phase/update_error)
    // and any future metadata; a heartbeat refreshes only the fields it owns.
    // Owned keys are removed and re-inserted in a fixed order so the stored
    // JSON is stable regardless of the order they appeared in the old value.
    let mut meta = prior_meta;
    let owned_meta = heartbeat_owned_meta(hb);
    for (key, _) in &owned_meta {
        meta.remove(*key);
    }
    if should_update {
        meta.insert(
            "update_phase".to_owned(),
            serde_json::json!(UpdatePhase::Requested.as_str()),
        );
        meta.insert(
            "update_requested_at".to_owned(),
            serde_json::json!(received_at),
        );
        meta.insert(
            "update_target_version".to_owned(),
            serde_json::json!(HUB_VERSION),
        );
        meta.remove("update_error");
    }
    for (key, value) in owned_meta {
        meta.insert(key.to_owned(), value);
    }
    storage.upsert_device(&Device {
        node_id: hb.node_id.clone(),
        fingerprint: existing.fingerprint,
        display_name: existing.display_name,
        status: DEVICE_STATUS_ONLINE.into(),
        last_heartbeat: Some(received_at),
        meta_json: serde_json::Value::Object(meta).to_string(),
        created_at: existing.created_at,
    })?;
    Ok(if should_update {
        Some(Command::UpdateRequest {
            version: HUB_VERSION.to_owned(),
            download_url: protocol::NODE_UPDATE_DOWNLOAD_PATH.to_owned(),
            sha256: protocol::NODE_UPDATE_SHA256_FROM_HEADER.to_owned(),
        })
    } else {
        None
    })
}

/// Verify a signed agent-scan report and persist it. The node must already
/// have completed a hello on the same connection, so a report cannot be
/// injected by a different device or before device identity is established.
pub fn handle_agent_scan(
    packet: &AgentScanReportPacket,
    storage: &Storage,
) -> Result<(), IngressError> {
    let valid = identity::verify_agent_scan(&identity::AgentScanClaim {
        public_key: &packet.public_key,
        signature: &packet.signature,
        claimed_node_id: &packet.node_id,
        agent_id: &packet.agent_id,
        state: packet.state.as_str(),
        capabilities: &packet.capabilities,
        note: packet.note.as_deref(),
        detected_bin: packet.detected_bin.as_deref(),
        is_custom: packet.is_custom,
        scanned_at: packet.scanned_at,
    })
    .map_err(|_| IngressError::Unauthorized(AGENT_SCAN_REJECTED.into()))?;
    if !valid {
        return Err(IngressError::Unauthorized(AGENT_SCAN_REJECTED.into()));
    }
    // A Vec<String> serializes infallibly; build the JSON value directly so
    // there is no unreachable error branch to fake coverage for.
    let capabilities_json = serde_json::Value::Array(
        packet
            .capabilities
            .iter()
            .cloned()
            .map(serde_json::Value::String)
            .collect(),
    )
    .to_string();
    storage.upsert_agent_scan(&AgentScan {
        scan_id: format!("{}:{}", packet.node_id, packet.agent_id),
        node_id: packet.node_id.clone(),
        agent_id: packet.agent_id.clone(),
        state: packet.state.as_str().to_owned(),
        capabilities_json,
        note: packet.note.clone(),
        detected_bin: packet.detected_bin.clone(),
        is_custom: packet.is_custom,
        scanned_at: packet.scanned_at,
    })?;
    Ok(())
}

/// Mark a device offline after its connection ends.
pub fn mark_disconnected(node_id: &str, storage: &Storage) -> Result<(), IngressError> {
    storage.mark_offline(node_id)?;
    Ok(())
}

/// Parse a configured bind address, with a readable error on failure.
pub fn bind_addr(raw: &str) -> Result<SocketAddr, IngressError> {
    let addr: SocketAddr = raw
        .parse()
        .map_err(|e| IngressError::Bind(format!("invalid bind address {raw}: {e}")))?;
    if !(addr.ip().is_loopback() || addr.ip().is_unspecified()) {
        return Err(IngressError::Bind(format!(
            "invalid bind address {raw}: only loopback or wildcard binding is allowed; \
             choose 127.0.0.1/[::1] for local access or 0.0.0.0/[::] to accept external connections"
        )));
    }
    Ok(addr)
}

/// Whether a validated bind address exposes the Hub beyond loopback.
/// Wildcard addresses listen on every interface, so they are externally bound.
pub fn is_externally_bound(addr: SocketAddr) -> bool {
    !addr.ip().is_loopback()
}

/// Current Unix time in milliseconds, with a readable error on clock failure.
fn now_millis() -> Result<i64, IngressError> {
    protocol::now_millis().map_err(|error| IngressError::Clock(error.to_string()))
}

/// The single source of command semantics: both the synchronous test entry
/// point and the async storage actor reduce a frame to one of these actions.
enum CommandDecision {
    Hello {
        packet: protocol::HelloPacket,
        timestamp: i64,
    },
    Join(JoinRequest),
    Heartbeat(protocol::HeartbeatPacket),
    AgentScan(AgentScanReportPacket),
    SessionEvent(SessionEventReport),
    SessionState(SessionStateReport),
    TaskState(TaskStateReport),
    TaskBranchBundle(protocol::TaskBranchBundlePacket),
    UpdateStatus(UpdateStatusReport),
    Shutdown,
    Ignore,
}

/// A session event accepted from the registered node. The `node_id` comes
/// from the connection's hello, never from the frame, so a node cannot claim
/// another device's events by rewriting its own report.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SessionEventReport {
    node_id: String,
    session_id: String,
    kind: String,
    payload_json: String,
    fd_started_at: Option<i64>,
    fd_finished_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SessionStateReport {
    node_id: String,
    session_id: String,
    state: String,
}

/// An execution report accepted from the registered node. `task_id` is the
/// session id in the stage-1 model, so the write target is always the session
/// the execution belonged to; the frame's `node_id` is only an unverified
/// claim checked against the connection identity before any write.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TaskStateReport {
    node_id: String,
    execution_id: String,
    session_id: String,
    state: protocol::vocabulary::TaskState,
    reason: Option<String>,
    output_json: Option<String>,
    finished_at: Option<i64>,
}

/// An update-progress report accepted from the registered node. `node_id`
/// comes from the connection's hello — the frame's self-reported `node_id`
/// is checked against it in `decide_command` and never trusted on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
struct UpdateStatusReport {
    node_id: String,
    phase: String,
    error: Option<String>,
}

/// Verify that a session belongs to the reporting node before any write.
fn session_owner_matches(storage: &Storage, session_id: &str, node_id: &str) -> bool {
    matches!(
        storage.get_session(session_id),
        Ok(Some(session)) if session.node_id == node_id
    )
}

fn handle_session_event(
    report: &SessionEventReport,
    storage: &Storage,
) -> Result<(), IngressError> {
    if !session_owner_matches(storage, &report.session_id, &report.node_id) {
        return Err(IngressError::Unauthorized(SESSION_REJECTED.into()));
    }
    storage.append_event(&storage::NewEvent {
        session_id: report.session_id.clone(),
        node_id: report.node_id.clone(),
        kind: report.kind.clone(),
        payload_json: report.payload_json.clone(),
        fd_started_at: report.fd_started_at,
        fd_finished_at: report.fd_finished_at,
    })?;
    Ok(())
}

fn handle_session_state(
    report: &SessionStateReport,
    storage: &Storage,
) -> Result<(), IngressError> {
    if !session_owner_matches(storage, &report.session_id, &report.node_id) {
        return Err(IngressError::Unauthorized(SESSION_REJECTED.into()));
    }
    // storage::update_session_state refuses to move a session out of a
    // terminal state (done/failed): a late or out-of-order report lands
    // here as `false` and is rejected instead of regressing the session.
    if !storage.update_session_state(&report.session_id, &report.state)? {
        return Err(IngressError::Unauthorized(SESSION_REJECTED.into()));
    }
    Ok(())
}

/// Apply a task execution report to its execution row and the authoritative
/// session state. The execution must belong to the same node as the signed
/// connection before anything is written. HTTP-created task sessions carry an
/// empty `session.node_id`, so the execution row is the node-ownership truth
/// for this path; plain session events still use `session_owner_matches`. The
/// write is atomic
/// (storage::apply_task_state_report) and guarded by the session's current
/// state: a duplicate or out-of-order report after a terminal state matches
/// no row and is rejected instead of regressing the session. A zero-row
/// session update is likewise an error, never silent success.
fn handle_task_state(report: &TaskStateReport, storage: &Storage) -> Result<(), IngressError> {
    let execution = storage
        .get_execution(&report.session_id, &report.execution_id)?
        .ok_or_else(|| IngressError::Unauthorized(SESSION_REJECTED.into()))?;
    if execution.node_id != report.node_id {
        return Err(IngressError::Unauthorized(SESSION_REJECTED.into()));
    }
    let session = storage
        .get_session(&report.session_id)?
        .ok_or_else(|| IngressError::Unauthorized(SESSION_REJECTED.into()))?;
    let expected = session
        .state
        .clone()
        .ok_or_else(|| IngressError::Unauthorized(SESSION_REJECTED.into()))?;
    let state = report.state.as_str();
    let payload = serde_json::json!({
        "execution_id": report.execution_id,
        "state": state,
        "reason": report.reason,
        "finished_at": report.finished_at,
    })
    .to_string();
    let applied = storage.apply_task_state_report(&storage::TaskStateReport {
        session_id: report.session_id.clone(),
        expected_state: expected,
        execution_id: report.execution_id.clone(),
        state: state.to_owned(),
        reason: report.reason.clone(),
        output_json: report.output_json.clone(),
        finished_at: report.finished_at,
        kind: TASK_STATE_REPORT_KIND.to_owned(),
        payload_json: payload,
    })?;
    if !applied {
        return Err(IngressError::Unauthorized(SESSION_REJECTED.into()));
    }
    Ok(())
}

/// Store an accepted update-progress report in the device's `meta_json`.
/// The node identity was already verified in `decide_command`; this function
/// only merges the two update keys and preserves all other metadata. A
/// missing/malformed stored value is replaced with an empty object, so a bad
/// value cannot block status writes or crash the ingress.
/// Verify and enqueue one node branch bundle. Ownership: the execution
/// must belong to the reporting node and to the same task; the branch row
/// recorded at dispatch must match the bundle's branch/base pair. The
/// bundle bytes themselves are landed by the outbox worker, never here.
fn handle_task_branch_bundle(
    packet: &protocol::TaskBranchBundlePacket,
    storage: &Storage,
) -> Result<(), IngressError> {
    let execution = storage
        .get_execution(&packet.task_id, &packet.execution_id)?
        .ok_or_else(|| IngressError::Unauthorized(SESSION_REJECTED.into()))?;
    if execution.node_id != packet.node_id {
        return Err(IngressError::Unauthorized(SESSION_REJECTED.into()));
    }
    let branch = storage
        .get_task_branch(&packet.task_id)?
        .ok_or_else(|| IngressError::Unauthorized(SESSION_REJECTED.into()))?;
    if branch.branch_name != packet.branch_name || branch.base_sha != packet.base_sha {
        return Err(IngressError::Unauthorized(SESSION_REJECTED.into()));
    }
    let bundle_b64 = match packet.fd_bundle_b64.as_deref() {
        Some(bytes) if !bytes.trim().is_empty() => bytes,
        Some(_) => return Err(IngressError::Unauthorized(SESSION_REJECTED.into())),
        None => {
            // Empty outcome: the node ran and changed nothing
            // (`head == base`, no bundle bytes). Accept it without
            // enqueueing anything so "ran, no diff" stays distinct
            // from a broken frame. A missing payload claiming new
            // commits is still a protocol violation.
            if packet.head_sha == packet.base_sha {
                return Ok(());
            }
            return Err(IngressError::Unauthorized(SESSION_REJECTED.into()));
        }
    };
    let outbox_id = format!("fd-outbox-{}", now_millis()?);
    crate::git::enqueue_push_branch(
        storage,
        || outbox_id.clone(),
        &crate::git::PushBranchBundle {
            execution_id: packet.execution_id.clone(),
            session_id: packet.task_id.clone(),
            project_id: branch.project_id.clone(),
            branch_name: packet.branch_name.clone(),
            head_sha: packet.head_sha.clone(),
            bundle_b64: bundle_b64.to_owned(),
        },
    )?;
    Ok(())
}

fn handle_update_status(
    report: &UpdateStatusReport,
    storage: &Storage,
) -> Result<(), IngressError> {
    let Some(device) = storage.get_device(&report.node_id)? else {
        return Err(IngressError::Unauthorized(
            "update status from unregistered device".into(),
        ));
    };
    let mut meta = parse_meta_object(&device.meta_json);
    meta.insert("update_phase".to_owned(), serde_json::json!(report.phase));
    match &report.error {
        Some(error) => {
            meta.insert("update_error".to_owned(), serde_json::json!(error));
        }
        None => {
            meta.remove("update_error");
        }
    }
    storage.upsert_device(&storage::Device {
        meta_json: serde_json::Value::Object(meta).to_string(),
        ..device
    })?;
    Ok(())
}

fn decide_command(
    result: Result<Command, protocol::ProtocolError>,
    registered: &Option<String>,
) -> Result<CommandDecision, IngressError> {
    match result {
        Ok(Command::Hello(packet)) => Ok(CommandDecision::Hello {
            packet,
            timestamp: now_millis()?,
        }),
        Ok(Command::Join(packet)) => {
            if registered.is_some() {
                return Err(IngressError::Unauthorized(
                    "join requires an unregistered connection".into(),
                ));
            }
            Ok(CommandDecision::Join(packet))
        }
        Ok(Command::Heartbeat(packet)) => {
            if registered.as_deref() != Some(packet.heartbeat.node_id.as_str()) {
                return Err(IngressError::Unauthorized(
                    "heartbeat requires a prior hello on this connection".into(),
                ));
            }
            Ok(CommandDecision::Heartbeat(packet))
        }
        Ok(Command::AgentScanReport(packet)) => {
            if registered.as_deref() != Some(packet.node_id.as_str()) {
                return Err(IngressError::Unauthorized(AGENT_SCAN_REJECTED.into()));
            }
            Ok(CommandDecision::AgentScan(packet))
        }
        // `SessionEvent.seq` is a node-local counter. The persisted cursor is
        // SQLite's global `event_seq`, so the protocol field is consumed but
        // deliberately not copied into the fixed event table.
        Ok(Command::SessionEvent {
            session_id,
            seq: _,
            kind,
            payload_json,
            fd_started_at,
            fd_finished_at,
        }) => {
            let Some(node_id) = registered.clone() else {
                return Err(IngressError::Unauthorized(SESSION_REJECTED.into()));
            };
            Ok(CommandDecision::SessionEvent(SessionEventReport {
                node_id,
                session_id,
                kind,
                payload_json,
                fd_started_at,
                fd_finished_at,
            }))
        }
        Ok(Command::SessionState { session_id, state }) => {
            let Some(node_id) = registered.clone() else {
                return Err(IngressError::Unauthorized(SESSION_REJECTED.into()));
            };
            Ok(CommandDecision::SessionState(SessionStateReport {
                node_id,
                session_id,
                state,
            }))
        }
        Ok(Command::TaskStateReport(packet)) => {
            let Some(node_id) = registered.clone() else {
                return Err(IngressError::Unauthorized(SESSION_REJECTED.into()));
            };
            if !packet.node_id_matches(&node_id) {
                return Err(IngressError::Unauthorized(SESSION_REJECTED.into()));
            }
            Ok(CommandDecision::TaskState(TaskStateReport {
                node_id,
                execution_id: packet.execution_id,
                session_id: packet.task_id,
                state: packet.state,
                reason: packet.reason,
                output_json: packet.output_json,
                finished_at: packet.finished_at,
            }))
        }
        Ok(Command::TaskBranchBundle(packet)) => {
            let Some(node_id) = registered.clone() else {
                return Err(IngressError::Unauthorized(SESSION_REJECTED.into()));
            };
            if !packet.node_id_matches(&node_id) {
                return Err(IngressError::Unauthorized(SESSION_REJECTED.into()));
            }
            Ok(CommandDecision::TaskBranchBundle(packet))
        }
        Ok(Command::Shutdown) => Ok(CommandDecision::Shutdown),
        // UpdateStatus is node → Hub. The frame's self-reported node_id is
        // checked against the identity established at hello: a mismatch is
        // rejected so a node cannot write another device's update phase.
        Ok(Command::UpdateStatus {
            node_id,
            phase,
            error,
        }) => {
            let Some(connected) = registered.clone() else {
                return Err(IngressError::Unauthorized(
                    "update status requires a prior hello on this connection".into(),
                ));
            };
            if node_id != connected {
                return Err(IngressError::Unauthorized(
                    "update status node_id does not match this connection".into(),
                ));
            }
            Ok(CommandDecision::UpdateStatus(UpdateStatusReport {
                node_id: connected,
                phase,
                error,
            }))
        }
        // UpdateRequest, ScanAgents, JoinAck, the Session* commands and the
        // task-dispatch commands are Hub → node only. A node sending one of
        // those to the Hub is ignored rather than treated as fatal, matching
        // the "unknown message does not crash" contract.
        Ok(Command::UpdateRequest { .. })
        | Ok(Command::TaskAssign(_))
        | Ok(Command::ProjectArchiveAck { .. }) => Ok(CommandDecision::Ignore),
        // A node sending one to the Hub is ignored rather than treated as
        // fatal, matching the "unknown message does not crash" contract.
        Ok(Command::ScanAgents(_))
        | Ok(Command::JoinAck(_))
        | Ok(Command::SessionNew { .. })
        | Ok(Command::SessionPrompt { .. })
        | Ok(Command::SessionCancel { .. })
        | Ok(Command::SessionClose { .. })
        | Ok(Command::SessionList { .. })
        | Ok(Command::SessionResume { .. }) => Ok(CommandDecision::Ignore),
        Err(error) => {
            eprintln!("ingress ignoring undecodable frame: {error}");
            Ok(CommandDecision::Ignore)
        }
    }
}

/// Handle a decoded command against an owned storage connection. The actor
/// path executes the same decisions through [`decide_command`].
///
/// Returns `true` when the caller should stop reading (shutdown or disconnect).
pub fn handle_command(
    result: Result<Command, protocol::ProtocolError>,
    storage: &Storage,
    registered: &mut Option<String>,
) -> Result<(Option<String>, bool), IngressError> {
    match decide_command(result, registered)? {
        CommandDecision::Hello { packet, timestamp } => {
            let ack = handle_hello(&packet, storage, timestamp)?;
            let text = protocol::encode(&ack)?;
            *registered = Some(packet.hello.node_id.clone());
            Ok((Some(text), false))
        }
        CommandDecision::Join(packet) => {
            let ack = handle_join(&packet, storage, now_millis()?)?;
            let text = protocol::encode(&Command::JoinAck(ack))?;
            Ok((Some(text), false))
        }
        CommandDecision::Heartbeat(packet) => {
            let update = handle_heartbeat(&packet, storage)?;
            let reply = match update {
                Some(command) => Some(protocol::encode(&command)?),
                None => None,
            };
            Ok((reply, false))
        }
        CommandDecision::AgentScan(packet) => {
            handle_agent_scan(&packet, storage)?;
            Ok((None, false))
        }
        CommandDecision::SessionEvent(report) => {
            handle_session_event(&report, storage)?;
            Ok((None, false))
        }
        CommandDecision::SessionState(report) => {
            handle_session_state(&report, storage)?;
            Ok((None, false))
        }
        CommandDecision::TaskState(report) => {
            handle_task_state(&report, storage)?;
            Ok((None, false))
        }
        CommandDecision::TaskBranchBundle(packet) => {
            handle_task_branch_bundle(&packet, storage)?;
            Ok((None, false))
        }
        CommandDecision::UpdateStatus(report) => {
            handle_update_status(&report, storage)?;
            Ok((None, false))
        }
        CommandDecision::Shutdown => Ok((None, true)),
        CommandDecision::Ignore => Ok((None, false)),
    }
}

/// rusqlite's `Connection` is `Send` but not `Sync`, so a single owning task
/// performs all database work and spawned connections talk to it via messages.
/// The reply string is the encoded frame to send, or empty when no frame is due.
type StorageRequest = Box<dyn FnOnce(&mut Storage) -> Result<String, IngressError> + Send>;
type StorageReply = oneshot::Sender<Result<String, IngressError>>;

#[derive(Clone)]
struct StorageActor {
    sender: mpsc::Sender<(StorageRequest, StorageReply)>,
}

impl StorageActor {
    async fn handle_command(
        &self,
        command: Result<Command, protocol::ProtocolError>,
        registered: &mut Option<String>,
    ) -> Result<(Option<String>, bool), IngressError> {
        match decide_command(command, registered)? {
            CommandDecision::Hello { packet, timestamp } => {
                let node_id = packet.hello.node_id.clone();
                let text = self
                    .apply(move |storage| {
                        let ack = handle_hello(&packet, storage, timestamp)?;
                        protocol::encode(&ack).map_err(IngressError::from)
                    })
                    .await?;
                *registered = Some(node_id);
                Ok((Some(text), false))
            }
            CommandDecision::Join(packet) => {
                let timestamp = now_millis()?;
                let text = self
                    .apply(move |storage| {
                        let ack = handle_join(&packet, storage, timestamp)?;
                        protocol::encode(&Command::JoinAck(ack)).map_err(IngressError::from)
                    })
                    .await?;
                Ok((Some(text), false))
            }
            CommandDecision::Heartbeat(packet) => {
                let reply = self
                    .apply(move |storage| {
                        let update = handle_heartbeat(&packet, storage)?;
                        match update {
                            Some(command) => protocol::encode(&command).map_err(IngressError::from),
                            None => Ok(String::new()),
                        }
                    })
                    .await?;
                Ok(((!reply.is_empty()).then_some(reply), false))
            }
            CommandDecision::AgentScan(packet) => {
                self.apply(move |storage| {
                    handle_agent_scan(&packet, storage)?;
                    Ok(String::new())
                })
                .await?;
                Ok((None, false))
            }
            CommandDecision::SessionEvent(report) => {
                self.apply(move |storage| {
                    handle_session_event(&report, storage)?;
                    Ok(String::new())
                })
                .await?;
                Ok((None, false))
            }
            CommandDecision::SessionState(report) => {
                self.apply(move |storage| {
                    handle_session_state(&report, storage)?;
                    Ok(String::new())
                })
                .await?;
                Ok((None, false))
            }
            CommandDecision::TaskState(report) => {
                self.apply(move |storage| {
                    handle_task_state(&report, storage)?;
                    Ok(String::new())
                })
                .await?;
                Ok((None, false))
            }
            CommandDecision::TaskBranchBundle(packet) => {
                self.apply(move |storage| {
                    handle_task_branch_bundle(&packet, storage)?;
                    Ok(String::new())
                })
                .await?;
                Ok((None, false))
            }
            CommandDecision::UpdateStatus(report) => {
                self.apply(move |storage| {
                    handle_update_status(&report, storage)?;
                    Ok(String::new())
                })
                .await?;
                Ok((None, false))
            }
            CommandDecision::Shutdown => Ok((None, true)),
            CommandDecision::Ignore => Ok((None, false)),
        }
    }

    async fn mark_disconnected(&self, node_id: &str) -> Result<(), IngressError> {
        let node_id = node_id.to_owned();
        self.apply(move |storage| {
            mark_disconnected(&node_id, storage)?;
            Ok(String::new())
        })
        .await
        .map(|_| ())
    }

    async fn apply<F>(&self, work: F) -> Result<String, IngressError>
    where
        F: FnOnce(&mut Storage) -> Result<String, IngressError> + Send + 'static,
    {
        let (reply_tx, reply_rx) = oneshot::channel();
        let request: StorageRequest = Box::new(move |storage| work(storage));
        self.sender
            .send((request, reply_tx))
            .await
            .map_err(|_| IngressError::Storage("storage actor stopped".into()))?;
        reply_rx
            .await
            .map_err(|_| IngressError::Storage("storage actor reply missing".into()))?
    }
}

async fn run_storage_actor(
    mut requests: mpsc::Receiver<(StorageRequest, StorageReply)>,
    mut storage: Storage,
) {
    while let Some((request, reply)) = requests.recv().await {
        let result = request(&mut storage);
        if reply.send(result).is_err() {
            eprintln!("ingress storage reply receiver dropped");
        }
    }
}

/// Serve the ingress WebSocket endpoint until the listener is stopped.
pub async fn serve(
    bind: &str,
    storage: Storage,
    shutdown: ServeShutdown,
) -> Result<(), IngressError> {
    let addr = bind_addr(bind)?;
    let listener = TcpListener::bind(addr)
        .await
        .map_err(|error| IngressError::Bind(format!("cannot bind {bind}: {error}")))?;
    serve_bound(listener, storage, shutdown).await
}

/// Shutdown signal for the accept loop, used to stop the listener in tests.
#[derive(Clone, Default)]
pub struct ServeShutdown {
    stopped: Arc<AtomicBool>,
}

impl ServeShutdown {
    /// Ask a running accept loop to stop after its current connection.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }

    fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }
}

/// Run the accept loop on an already-bound listener.
async fn serve_bound(
    listener: TcpListener,
    storage: Storage,
    shutdown: ServeShutdown,
) -> Result<(), IngressError> {
    let (sender, requests) = mpsc::channel(16);
    tokio::spawn(run_storage_actor(requests, storage));
    let actor = StorageActor { sender };
    loop {
        let accepted = tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(10)) => {
                if shutdown.is_stopped() { return Ok(()); }
                continue;
            }
            result = listener.accept() => result,
        };
        let (stream, _peer) = accepted.map_err(|error| IngressError::Accept(error.to_string()))?;
        let actor = actor.clone();
        tokio::spawn(async move {
            serve_connection(stream, actor).await;
        });
    }
}

/// Drive one WebSocket connection: read frames, dispatch, mark offline on exit.
async fn serve_connection<S>(stream: S, actor: StorageActor)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let mut registered: Option<String> = None;
    if let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await {
        loop {
            match ws.next().await {
                Some(Ok(Message::Text(text))) => {
                    let result = protocol::decode::<Command>(text.as_ref());
                    match actor.handle_command(result, &mut registered).await {
                        Ok((Some(reply), _)) => {
                            if let Err(error) = ws.send(Message::Text(reply.into())).await {
                                eprintln!("ingress ack send failed: {error}");
                                break;
                            }
                        }
                        Ok((None, true)) => break,
                        Ok((None, false)) => {}
                        Err(error) => {
                            eprintln!("ingress command failed: {error}");
                            break;
                        }
                    }
                }
                Some(Ok(Message::Close(_))) | None => break,
                Some(Ok(_)) => {}
                Some(Err(error)) => {
                    eprintln!("ingress frame error: {error}");
                    break;
                }
            }
        }
    }
    if let Some(node_id) = registered {
        if let Err(error) = actor.mark_disconnected(&node_id).await {
            eprintln!("ingress disconnect bookkeeping failed: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::{SinkExt, StreamExt};
    use identity::{
        canonical_hello, fingerprint, node_id, public_key_bytes, sign, signature_bytes, KeyPair,
    };
    use protocol::{AgentState, Heartbeat, ScanAgentsRequest};
    use std::sync::atomic::AtomicUsize;
    use storage::JoinToken;
    use test_support::TempDb;
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;
    use tokio::time::{sleep, timeout, Duration};
    use tokio_tungstenite::connect_async;

    static CLEANUP_ERRORS: AtomicUsize = AtomicUsize::new(0);

    fn report_cleanup_error(error: &std::io::Error) {
        CLEANUP_ERRORS.fetch_add(1, Ordering::SeqCst);
        eprintln!("temp db cleanup failed: {error}")
    }

    fn ingress_temp_db() -> TempDb {
        TempDb::new("fd-ingress", report_cleanup_error).expect("create temp db dir")
    }

    fn valid_packet(key_pair: &KeyPair) -> HelloPacket {
        let vk = key_pair.public_key();
        let id = node_id(&vk);
        let fp = fingerprint(&vk);
        let capabilities = vec!["acp".to_owned()];
        let msg = canonical_hello(&id, &fp, &capabilities);
        let signature = sign(key_pair, msg.as_bytes());
        HelloPacket {
            hello: protocol::Hello {
                node_id: id,
                fingerprint: fp,
                capabilities,
            },
            signature: signature_bytes(&signature),
            public_key: public_key_bytes(&vk),
        }
    }

    fn sample_heartbeat(node_id: &str, timestamp: i64) -> Heartbeat {
        Heartbeat {
            node_id: node_id.to_owned(),
            timestamp,
            node_version: "0.2.0".to_owned(),
            capabilities: vec!["acp".to_owned()],
            load: serde_json::json!({ "cpu": 0.25 }),
            sessions: vec!["s1".to_owned()],
        }
    }

    fn heartbeat_packet_with_load(
        key_pair: &KeyPair,
        timestamp: i64,
        load: serde_json::Value,
    ) -> HeartbeatPacket {
        let vk = key_pair.public_key();
        let id = node_id(&vk);
        let fp = fingerprint(&vk);
        let mut hb = sample_heartbeat(&id, timestamp);
        hb.load = load;
        sign_heartbeat(key_pair, &id, &fp, hb)
    }

    fn valid_heartbeat_packet(key_pair: &KeyPair, timestamp: i64) -> HeartbeatPacket {
        let vk = key_pair.public_key();
        let id = node_id(&vk);
        let fp = fingerprint(&vk);
        let heartbeat = sample_heartbeat(&id, timestamp);
        sign_heartbeat(key_pair, &id, &fp, heartbeat)
    }

    /// Sign an arbitrary heartbeat with `key_pair`'s identity. Used by the
    /// update tests to vary node_version/capabilities while keeping the
    /// signature valid, so an update decision is isolated from identity checks.
    fn sign_heartbeat(
        key_pair: &KeyPair,
        node_id: &str,
        fingerprint: &str,
        heartbeat: Heartbeat,
    ) -> HeartbeatPacket {
        let vk = key_pair.public_key();
        let msg = identity::canonical_heartbeat(
            node_id,
            fingerprint,
            heartbeat.timestamp,
            &heartbeat.node_version,
            &heartbeat.capabilities,
            &heartbeat.load,
            &heartbeat.sessions,
        );
        let signature = sign(key_pair, msg.as_bytes());
        HeartbeatPacket {
            heartbeat,
            signature: signature_bytes(&signature),
            public_key: public_key_bytes(&vk),
        }
    }

    /// A heartbeat claiming a lower version and the `update` capability — the
    /// exact combination that makes the Hub offer an `UpdateRequest`.
    fn update_heartbeat_packet(
        key_pair: &KeyPair,
        timestamp: i64,
        version: &str,
    ) -> HeartbeatPacket {
        let vk = key_pair.public_key();
        let id = node_id(&vk);
        let fp = fingerprint(&vk);
        let mut heartbeat = sample_heartbeat(&id, timestamp);
        heartbeat.node_version = version.to_owned();
        heartbeat.capabilities = vec!["acp".to_owned(), "update".to_owned()];
        sign_heartbeat(key_pair, &id, &fp, heartbeat)
    }

    /// Set a device's `meta_json`, preserving its other fields, so update
    /// tests can seed a specific `update_phase` before sending a heartbeat.
    fn set_device_meta(storage: &Storage, node_id: &str, meta: serde_json::Value) {
        let device = storage
            .get_device(node_id)
            .expect("get device")
            .expect("device exists");
        storage
            .upsert_device(&storage::Device {
                meta_json: meta.to_string(),
                ..device
            })
            .expect("set device meta");
    }

    fn device_meta(storage: &Storage, node_id: &str) -> serde_json::Value {
        let meta = storage
            .get_device(node_id)
            .expect("get device")
            .expect("device exists")
            .meta_json;
        serde_json::from_str(&meta).expect("meta is json")
    }

    #[test]
    fn parse_meta_object_accepts_objects_and_degrades_bad_and_non_object_json() {
        let parsed = parse_meta_object(r#"{"update_phase":"idle","extra":7}"#);
        assert_eq!(parsed["update_phase"], serde_json::json!("idle"));
        assert_eq!(parsed["extra"], serde_json::json!(7));

        assert!(
            parse_meta_object("not json").is_empty(),
            "malformed JSON must degrade to an empty map"
        );
        assert!(
            parse_meta_object(r#"["not","an","object"]"#).is_empty(),
            "non-object JSON must degrade to an empty map"
        );
    }

    #[test]
    fn version_behind_with_error_reports_malformed_version_and_fails_safe() {
        let (behind, error) = version_behind_with_error("0.2.0");
        assert!(behind, "a lower version must be reported as behind");
        assert_eq!(error, None, "a valid comparison produces no error text");

        let (behind, error) = version_behind_with_error(HUB_VERSION);
        assert!(!behind, "the Hub's own version is never behind");
        assert_eq!(error, None);

        let (behind, error) = version_behind_with_error("not-a-version");
        assert!(!behind, "an unparseable version must not trigger an update");
        let message = error.expect("malformed version produces observable text");
        assert!(
            message.starts_with("fdnode: cannot compare node version not-a-version: "),
            "unexpected diagnostic: {message}"
        );
        assert!(
            message.contains("non-numeric"),
            "the underlying VersionError must be included: {message}"
        );
    }

    #[test]
    fn requested_is_stale_requires_a_timestamp_and_the_full_ttl() {
        const NOW: i64 = 1_000_000;

        // Missing timestamp: never speculative.
        assert!(!requested_is_stale(None, NOW, UPDATE_REQUEST_TTL_MS));
        // Control half: a fresh request and a skewed future timestamp are trusted.
        assert!(!requested_is_stale(
            Some(NOW - UPDATE_REQUEST_TTL_MS + 1),
            NOW,
            UPDATE_REQUEST_TTL_MS
        ));
        assert!(!requested_is_stale(
            Some(NOW + 5_000),
            NOW,
            UPDATE_REQUEST_TTL_MS
        ));
        // Experimental half: the boundary and an extreme old timestamp are stale.
        assert!(requested_is_stale(
            Some(NOW - UPDATE_REQUEST_TTL_MS),
            NOW,
            UPDATE_REQUEST_TTL_MS
        ));
        assert!(requested_is_stale(
            Some(i64::MIN),
            NOW,
            UPDATE_REQUEST_TTL_MS
        ));
    }

    #[test]
    fn update_phase_allows_request_dedups_by_phase_and_target_version() {
        for phase in ["", "idle", "rolled_back", "failed"] {
            assert!(
                update_phase_allows_request(phase, None, HUB_VERSION),
                "phase {phase} must allow a fresh request"
            );
        }
        assert!(
            !update_phase_allows_request("committed", Some(HUB_VERSION), HUB_VERSION),
            "committed against the current Hub version must not be re-sent"
        );
        assert!(
            update_phase_allows_request("committed", Some("0.7.0"), HUB_VERSION),
            "committed against an older Hub version must be re-sent"
        );
        assert!(
            update_phase_allows_request("committed", None, HUB_VERSION),
            "a committed record has no evidence it targeted this Hub version"
        );
        for phase in [
            "requested",
            "downloading",
            "verifying",
            "replacing",
            "restarting",
            "rolling_back",
            "starting_new",
            "error",
            "unknown_phase",
        ] {
            assert!(
                !update_phase_allows_request(phase, Some("0.7.0"), HUB_VERSION),
                "in-flight or unknown phase {phase} must not be interrupted"
            );
        }
    }

    fn sample_storage() -> (TempDb, Storage) {
        let db = ingress_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        (db, storage)
    }

    fn valid_scan_packet(key_pair: &KeyPair, node_id: &str) -> protocol::AgentScanReportPacket {
        let public_key = key_pair.public_key();
        let capabilities = vec!["prompt/image".to_owned(), "session/list".to_owned()];
        let canonical = identity::canonical_agent_scan(&identity::AgentScanFields {
            node_id,
            fingerprint: &fingerprint(&public_key),
            agent_id: "dsh",
            state: AgentState::Ready.as_str(),
            capabilities: &capabilities,
            note: Some("ok"),
            detected_bin: Some("/bin/dsh"),
            is_custom: false,
            scanned_at: 1234,
        });
        protocol::AgentScanReportPacket {
            node_id: node_id.to_owned(),
            agent_id: "dsh".to_owned(),
            state: AgentState::Ready,
            capabilities,
            note: Some("ok".to_owned()),
            detected_bin: Some("/bin/dsh".to_owned()),
            is_custom: false,
            scanned_at: 1234,
            signature: signature_bytes(&sign(key_pair, canonical.as_bytes())),
            public_key: public_key_bytes(&public_key),
        }
    }

    fn assert_unauthorized_scan(error: IngressError) {
        assert!(
            matches!(&error, IngressError::Unauthorized(detail) if detail == AGENT_SCAN_REJECTED),
            "unexpected rejection reason: {error:?}"
        );
    }

    fn assert_session_rejected(error: IngressError) {
        assert!(
            matches!(&error, IngressError::Unauthorized(detail) if detail == SESSION_REJECTED),
            "unexpected session rejection reason: {error:?}"
        );
    }

    fn sample_session_for_test(session_id: &str, node_id: &str) -> storage::Session {
        storage::Session {
            session_id: session_id.to_owned(),
            node_id: node_id.to_owned(),
            agent_id: "dsh".to_owned(),
            origin: "fd_created".to_owned(),
            title: Some("first question".to_owned()),
            cwd: "/workspace".to_owned(),
            state: None,
            created_at: 100,
            last_seq: 0,
            project_id: None,
            prompt: None,
            done_when_criteria: None,
            done_when_description: None,
            needs_human_acceptance: false,
            failure_reason: None,
            allowed_node_ids_json: None,
            allowed_agent_ids_json: None,
            profile_id: None,
            current_execution_id: None,
            updated_at: None,
        }
    }

    fn session_event_command(session_id: &str, seq: u64, kind: &str) -> Command {
        Command::SessionEvent {
            session_id: session_id.to_owned(),
            seq,
            kind: kind.to_owned(),
            payload_json: "{\"text\":\"hello\"}".to_owned(),
            fd_started_at: Some(10),
            fd_finished_at: None,
        }
    }

    fn start_actor(storage: Storage) -> (StorageActor, tokio::task::JoinHandle<()>) {
        let (sender, requests) = mpsc::channel(16);
        let task = tokio::spawn(run_storage_actor(requests, storage));
        (StorageActor { sender }, task)
    }

    fn insert_join_token(storage: &Storage, raw: &str, created_at: i64) {
        storage
            .insert_join_token(&JoinToken {
                token_id: format!("id-{raw}"),
                token_hash: auth::token_hash(raw),
                created_at,
                used_at: None,
            })
            .expect("insert join token");
    }

    #[test]
    fn handle_join_covers_consumed_used_and_unknown() {
        let (_db, storage) = sample_storage();
        insert_join_token(&storage, "raw-token", 10);

        let ok = handle_join(
            &JoinRequest {
                token: "raw-token".to_owned(),
            },
            &storage,
            100,
        )
        .expect("consume valid join token");
        assert_eq!(
            ok,
            JoinAckPacket {
                ok: true,
                error: None
            }
        );
        let tokens = storage.list_join_tokens().expect("list tokens");
        assert_eq!(tokens.len(), 1);
        assert_eq!(tokens[0].token_hash, auth::token_hash("raw-token"));
        assert_eq!(tokens[0].used_at, Some(100));

        let used = handle_join(
            &JoinRequest {
                token: "raw-token".to_owned(),
            },
            &storage,
            200,
        )
        .expect("join token already used");
        assert_eq!(
            used,
            JoinAckPacket {
                ok: false,
                error: Some("invalid or used join token".to_owned()),
            }
        );
        let unknown = handle_join(
            &JoinRequest {
                token: "never-issued".to_owned(),
            },
            &storage,
            300,
        )
        .expect("unknown join token");
        assert_eq!(used.error, unknown.error);
        assert!(!unknown.ok);
        assert_eq!(storage.list_join_tokens().expect("list tokens").len(), 1);
    }

    #[test]
    fn join_command_replies_with_ack_and_rejects_registered_connection() {
        let (_db, storage) = sample_storage();
        insert_join_token(&storage, "frame-token", 1);

        let mut unregistered = None;
        let (reply, stop) = handle_command(
            Ok(Command::Join(JoinRequest {
                token: "frame-token".to_owned(),
            })),
            &storage,
            &mut unregistered,
        )
        .expect("join command on unregistered connection");
        assert!(!stop);
        assert!(unregistered.is_none());
        let text = reply.expect("join ack frame");
        assert!(
            text.contains(r#""command":"join_ack""#),
            "join ack must carry command tag: {text}"
        );
        let command: Command = protocol::decode(&text).expect("decode join ack");
        assert_eq!(
            command,
            Command::JoinAck(JoinAckPacket {
                ok: true,
                error: None
            })
        );

        let mut registered = Some("already-registered".to_owned());
        let error = handle_command(
            Ok(Command::Join(JoinRequest {
                token: "frame-token".to_owned(),
            })),
            &storage,
            &mut registered,
        )
        .expect_err("join after registration rejected");
        assert!(matches!(error, IngressError::Unauthorized(_)));
        assert_eq!(registered.as_deref(), Some("already-registered"));
    }

    #[tokio::test]
    async fn storage_actor_replies_with_join_ack() {
        let db = ingress_temp_db();
        let (actor, task) = start_actor(Storage::open(&db.path()).expect("open storage"));
        insert_join_token(
            &Storage::open(&db.path()).expect("open second storage"),
            "actor-token",
            1,
        );

        let mut registered = None;
        let (reply, stop) = actor
            .handle_command(
                Ok(Command::Join(JoinRequest {
                    token: "actor-token".to_owned(),
                })),
                &mut registered,
            )
            .await
            .expect("join through actor");
        assert!(!stop);
        assert!(registered.is_none());
        let text = reply.expect("join ack frame");
        assert!(
            text.contains(r#""command":"join_ack""#),
            "join ack must carry command tag: {text}"
        );
        let command: Command = protocol::decode(&text).expect("decode join ack");
        assert_eq!(
            command,
            Command::JoinAck(JoinAckPacket {
                ok: true,
                error: None
            })
        );

        let mut registered = Some("already-registered".to_owned());
        let error = actor
            .handle_command(
                Ok(Command::Join(JoinRequest {
                    token: "actor-token".to_owned(),
                })),
                &mut registered,
            )
            .await
            .expect_err("join after registration rejected by actor");
        assert!(matches!(error, IngressError::Unauthorized(_)));
        drop(actor);
        task.await.expect("actor task");
    }

    #[test]
    fn valid_hello_registers_online_device() {
        let db = ingress_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let key_pair = KeyPair::generate();
        let packet = valid_packet(&key_pair);

        let ack = handle_hello(&packet, &storage, 1234).expect("handle hello");
        assert_eq!(ack, HelloAck { ok: true });
        let device = storage
            .get_device(&packet.hello.node_id)
            .expect("get device")
            .expect("device exists");
        assert_eq!(device.node_id, packet.hello.node_id);
        assert_eq!(device.fingerprint, packet.hello.fingerprint);
        assert_eq!(device.status, "online");
        assert_eq!(device.last_heartbeat, Some(1234));
        assert_eq!(device.created_at, 1234);
        assert_eq!(
            device.meta_json,
            serde_json::json!({ "capabilities": vec!["acp".to_owned()] }).to_string()
        );
    }

    #[test]
    fn tampered_signature_is_rejected_and_not_stored() {
        let db = ingress_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let key_pair = KeyPair::generate();
        let mut packet = valid_packet(&key_pair);
        let mut signature = packet.signature.clone();
        if let Some(first) = signature.first_mut() {
            *first ^= 0x01;
        }
        packet.signature = signature;

        let error = handle_hello(&packet, &storage, 1234).expect_err("bad signature rejected");
        assert!(error.to_string().contains("bad hello signature"));
        assert!(storage
            .get_device(&packet.hello.node_id)
            .expect("get device")
            .is_none());
    }

    #[test]
    fn mismatched_fingerprint_is_rejected() {
        let db = ingress_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let key_pair = KeyPair::generate();
        let mut packet = valid_packet(&key_pair);
        packet.hello.fingerprint = "0".repeat(32);

        let error = handle_hello(&packet, &storage, 1234).expect_err("fingerprint rejected");
        assert!(error.to_string().contains("fingerprint does not match"));
        assert!(storage
            .get_device(&packet.hello.node_id)
            .expect("get device")
            .is_none());

        packet.hello.fingerprint = fingerprint(&key_pair.public_key());
        packet.hello.node_id = "00000000000000000000000000000000".to_owned();
        let error = handle_hello(&packet, &storage, 1234).expect_err("node id rejected");
        assert!(error.to_string().contains("fingerprint does not match"));
    }

    #[test]
    fn heartbeat_rejects_unregistered_spoofed_and_tampered_packets() {
        let (_db, storage) = sample_storage();
        let key_pair = KeyPair::generate();
        let mut packet = valid_heartbeat_packet(&key_pair, 321);
        let error = handle_heartbeat(&packet, &storage).expect_err("unregistered heartbeat");
        assert!(error.to_string().contains("unregistered device"));

        let hello = valid_packet(&key_pair);
        handle_hello(&hello, &storage, 100).expect("register device");
        packet.heartbeat.node_id = "00000000000000000000000000000000".to_owned();
        let error = handle_heartbeat(&packet, &storage).expect_err("spoofed node id");
        assert!(
            matches!(error, IngressError::Unauthorized(_)),
            "spoofed node id must be Unauthorized, got {error:?}"
        );
        assert!(
            error
                .to_string()
                .contains("heartbeat identity or signature rejected"),
            "spoofed node id must fail signature verification, got {error}"
        );

        let mut packet = valid_heartbeat_packet(&key_pair, 322);
        packet.heartbeat.load = serde_json::json!({ "cpu": 0.99 });
        let error = handle_heartbeat(&packet, &storage).expect_err("tampered payload");
        assert!(
            matches!(error, IngressError::Unauthorized(_)),
            "tampered load must be Unauthorized, got {error:?}"
        );
        assert!(
            error
                .to_string()
                .contains("heartbeat identity or signature rejected"),
            "tampered load must fail signature verification, got {error}"
        );
        let device = storage
            .get_device(&hello.hello.node_id)
            .expect("get device")
            .expect("device exists");
        assert_eq!(device.last_heartbeat, Some(100));
        assert_eq!(device.fingerprint, hello.hello.fingerprint);
    }

    #[test]
    fn heartbeat_rejects_invalid_signature_bytes_and_missing_fingerprint() {
        let (_db, storage) = sample_storage();
        let key_pair = KeyPair::generate();

        // A malformed signature makes verify_heartbeat return Err (not Ok(false)).
        let mut bad_sig = valid_heartbeat_packet(&key_pair, 401);
        bad_sig.signature = vec![0; 5];
        let error = handle_heartbeat(&bad_sig, &storage).expect_err("invalid signature bytes");
        assert_eq!(error.to_string(), "invalid Ed25519 signature");

        // A registered device with no fingerprint must not accept a heartbeat.
        let hello = valid_packet(&key_pair);
        storage
            .upsert_device(&Device {
                node_id: hello.hello.node_id.clone(),
                fingerprint: String::new(),
                display_name: String::new(),
                status: DEVICE_STATUS_ONLINE.into(),
                last_heartbeat: None,
                meta_json: "{}".into(),
                created_at: 1,
            })
            .expect("register device without fingerprint");
        let packet = valid_heartbeat_packet(&key_pair, 402);
        let error = handle_heartbeat(&packet, &storage).expect_err("missing fingerprint");
        assert!(error
            .to_string()
            .contains("registered device has no fingerprint"));
    }

    #[test]
    fn invalid_public_key_and_signature_bytes_rejected() {
        let db = ingress_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let mut packet = valid_packet(&KeyPair::generate());
        packet.public_key = vec![0; 5];
        let error = handle_hello(&packet, &storage, 1).expect_err("invalid key");
        assert_eq!(error.to_string(), "invalid Ed25519 public key");

        let mut packet = valid_packet(&KeyPair::generate());
        packet.signature = vec![0; 5];
        let error = handle_hello(&packet, &storage, 1).expect_err("invalid signature");
        assert_eq!(error.to_string(), "invalid Ed25519 signature");
    }

    #[test]
    fn heartbeat_updates_last_heartbeat_and_status() {
        let db = ingress_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let key_pair = KeyPair::generate();
        let packet = valid_packet(&key_pair);
        handle_hello(&packet, &storage, 100).expect("handle hello");
        mark_disconnected(&packet.hello.node_id, &storage).expect("mark offline");
        assert_eq!(
            storage
                .get_device(&packet.hello.node_id)
                .expect("get device")
                .expect("device exists")
                .status,
            "offline"
        );

        // Use a heartbeat timestamp far in the past to prove `last_heartbeat`
        // records Hub receive time rather than echoing the client value.
        let stale_client_time = 1;
        let hb = valid_heartbeat_packet(&key_pair, stale_client_time);
        let before = now_millis().expect("clock before");
        handle_heartbeat(&hb, &storage).expect("handle heartbeat");
        let after = now_millis().expect("clock after");
        let device = storage
            .get_device(&packet.hello.node_id)
            .expect("get device")
            .expect("device exists");
        assert_eq!(device.status, "online");
        let recorded = device.last_heartbeat.expect("last_heartbeat set");
        assert!(
            recorded >= before && recorded <= after,
            "last_heartbeat {recorded} must be Hub receive time in [{before}, {after}], not client time {stale_client_time}"
        );
        assert_ne!(
            recorded, stale_client_time,
            "must not echo client timestamp"
        );
        assert_eq!(device.fingerprint, packet.hello.fingerprint);
        // Storage::upsert_device intentionally preserves created_at on conflict.
        assert_eq!(device.created_at, 100);
        assert_eq!(
            device.meta_json,
            serde_json::json!({
                "node_version": "0.2.0",
                "capabilities": vec!["acp".to_owned()],
                "load": serde_json::json!({ "cpu": 0.25 }),
                "sessions": vec!["s1".to_owned()],
            })
            .to_string()
        );
    }

    #[test]
    fn heartbeat_merges_valid_load_metrics_and_tolerates_non_object_load() {
        let db = ingress_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let key_pair = KeyPair::generate();
        let packet = valid_packet(&key_pair);
        handle_hello(&packet, &storage, 100).expect("handle hello");

        let load = serde_json::json!({
            "load_avg": 0.25,
            "memory_free_ratio": 0.5,
            "cpu_usage": 0.75,
        });
        let hb = heartbeat_packet_with_load(&key_pair, 1, load.clone());
        handle_heartbeat(&hb, &storage).expect("handle heartbeat");
        let meta: serde_json::Value = serde_json::from_str(
            &storage
                .get_device(&packet.hello.node_id)
                .expect("get device")
                .expect("device exists")
                .meta_json,
        )
        .expect("parse meta");
        assert_eq!(meta.get("load"), Some(&load));

        let hb = heartbeat_packet_with_load(&key_pair, 2, serde_json::json!(42));
        handle_heartbeat(&hb, &storage).expect("handle heartbeat");
        let meta: serde_json::Value = serde_json::from_str(
            &storage
                .get_device(&packet.hello.node_id)
                .expect("get device")
                .expect("device exists")
                .meta_json,
        )
        .expect("parse meta");
        assert_eq!(meta.get("load"), Some(&serde_json::json!(42)));
    }

    #[test]
    fn mark_disconnected_sets_offline() {
        let db = ingress_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let key_pair = KeyPair::generate();
        let packet = valid_packet(&key_pair);
        handle_hello(&packet, &storage, 1).expect("handle hello");
        mark_disconnected(&packet.hello.node_id, &storage).expect("mark disconnected");
        assert_eq!(
            storage
                .get_device(&packet.hello.node_id)
                .expect("get device")
                .expect("device exists")
                .status,
            "offline"
        );
    }

    #[test]
    fn bind_addr_accepts_valid_and_rejects_invalid() {
        let addr = bind_addr("127.0.0.1:8080").expect("valid bind");
        assert_eq!(addr.to_string(), "127.0.0.1:8080");
        let addr = bind_addr("0.0.0.0:8080").expect("wildcard bind is allowed");
        assert_eq!(addr.to_string(), "0.0.0.0:8080");
        let addr = bind_addr("[::]:8080").expect("ipv6 wildcard bind is allowed");
        assert_eq!(addr.to_string(), "[::]:8080");
        let error = bind_addr("not-an-address").expect_err("invalid bind");
        assert!(error.to_string().contains("invalid bind address"));
        assert!(matches!(error, IngressError::Bind(_)));

        for concrete_remote in ["192.168.1.10:8080", "203.0.113.5:9000"] {
            let error = bind_addr(concrete_remote).expect_err("concrete remote bind rejected");
            assert!(
                matches!(error, IngressError::Bind(_)),
                "{concrete_remote} must be Bind, got {error:?}"
            );
            assert!(
                error
                    .to_string()
                    .contains("only loopback or wildcard binding is allowed"),
                "{concrete_remote} must explain the binding rule, got {error}"
            );
        }
    }

    #[test]
    fn is_externally_bound_distinguishes_wildcard_from_loopback() {
        let loopback = bind_addr("127.0.0.1:8080").expect("loopback bind");
        assert!(!is_externally_bound(loopback));
        let loopback_v6 = bind_addr("[::1]:8080").expect("ipv6 loopback bind");
        assert!(!is_externally_bound(loopback_v6));
        let wildcard = bind_addr("0.0.0.0:8080").expect("wildcard bind");
        assert!(is_externally_bound(wildcard));
        let wildcard_v6 = bind_addr("[::]:8080").expect("ipv6 wildcard bind");
        assert!(is_externally_bound(wildcard_v6));
    }

    #[test]
    fn hello_ack_round_trips_through_protocol_codec() {
        let ack = HelloAck { ok: true };
        let frame = protocol::encode(&ack).expect("encode ack");
        let decoded: HelloAck = protocol::decode(&frame).expect("decode ack");
        assert_eq!(decoded, ack);
    }

    #[test]
    fn error_conversions_and_display_are_readable() {
        let protocol_error = protocol::decode::<HelloAck>("bad json").expect_err("decode fails");
        let converted: IngressError = protocol_error.into();
        assert!(converted.to_string().contains("protocol decode failed"));
        assert!(std::error::Error::source(&converted).is_none());

        let db = ingress_temp_db();
        let impossible = db.path().join("missing-parent").join("db.sqlite");
        let storage_error = Storage::open(&impossible)
            .err()
            .expect("missing parent rejected");
        let converted: IngressError = storage_error.into();
        assert!(matches!(converted, IngressError::Storage(_)));
        assert!(converted
            .to_string()
            .contains("unable to open database file"));

        for error in [
            IngressError::Bind("bind".into()),
            IngressError::Accept("accept".into()),
            IngressError::InvalidHello("invalid".into()),
            IngressError::Unauthorized("unauthorized".into()),
            IngressError::Protocol("protocol".into()),
            IngressError::Storage("storage".into()),
        ] {
            assert!(!error.to_string().is_empty());
        }
    }

    #[test]
    fn handle_command_decodes_hello_heartbeat_shutdown_and_ignores_bad_frames() {
        let db = ingress_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let key_pair = KeyPair::generate();
        let packet = valid_packet(&key_pair);

        let (reply, stop) = handle_command(Ok(Command::Hello(packet.clone())), &storage, &mut None)
            .expect("hello command");
        assert!(!stop);
        let reply = reply.expect("ack reply");
        let ack: HelloAck = protocol::decode(&reply).expect("decode ack");
        assert_eq!(ack, HelloAck { ok: true });

        let mut registered = Some(packet.hello.node_id.clone());
        let mut unregistered: Option<String> = None;
        assert!(handle_command(
            Ok(Command::Heartbeat(valid_heartbeat_packet(&key_pair, 41))),
            &storage,
            &mut unregistered,
        )
        .expect_err("heartbeat without a prior hello is rejected")
        .to_string()
        .contains("prior hello"));
        assert!(unregistered.is_none());
        let hb_before = now_millis().expect("clock before heartbeat command");
        let (reply, stop) = handle_command(
            Ok(Command::Heartbeat(valid_heartbeat_packet(&key_pair, 42))),
            &storage,
            &mut registered,
        )
        .expect("heartbeat command");
        let hb_after = now_millis().expect("clock after heartbeat command");
        assert_eq!(registered.as_deref(), Some(packet.hello.node_id.as_str()));
        assert!(reply.is_none());
        assert!(!stop);
        let recorded = storage
            .get_device(&packet.hello.node_id)
            .expect("get device")
            .expect("device exists")
            .last_heartbeat
            .expect("last_heartbeat set");
        assert!(
            recorded >= hb_before && recorded <= hb_after,
            "last_heartbeat {recorded} must be Hub receive time in [{hb_before}, {hb_after}]"
        );

        // Hub → node scan requests and join acks are ignored on the ingress
        // side; node → Hub reports are stored only with a prior hello on this
        // connection.
        let scan_request = Command::ScanAgents(ScanAgentsRequest {
            agent_id: "dsh".to_owned(),
            bin: None,
        });
        let (reply, stop) = handle_command(Ok(scan_request), &storage, &mut registered)
            .expect("scan request ignored");
        assert!(reply.is_none());
        assert!(!stop);
        let (reply, stop) = handle_command(
            Ok(Command::JoinAck(JoinAckPacket {
                ok: true,
                error: None,
            })),
            &storage,
            &mut registered,
        )
        .expect("join ack ignored on ingress");
        assert!(reply.is_none());
        assert!(!stop);
        // UpdateRequest is Hub → node and is ignored on the ingress side; an
        // UpdateStatus from the connected node is recorded in its meta_json.
        let (reply, stop) = handle_command(
            Ok(Command::UpdateRequest {
                version: "0.9.0".to_owned(),
                download_url: "https://example.test/fdnode".to_owned(),
                sha256: "deadbeef".to_owned(),
            }),
            &storage,
            &mut registered,
        )
        .expect("update request ignored on ingress");
        assert!(reply.is_none());
        assert!(!stop);
        let node = packet.hello.node_id.clone();
        let (reply, stop) = handle_command(
            Ok(Command::UpdateStatus {
                node_id: node.clone(),
                phase: "downloading".to_owned(),
                error: None,
            }),
            &storage,
            &mut registered,
        )
        .expect("update status accepted on ingress");
        assert!(reply.is_none());
        assert!(!stop);
        assert_eq!(
            device_meta(&storage, &node)["update_phase"],
            serde_json::json!("downloading")
        );
        let scan_report = valid_scan_packet(&key_pair, &packet.hello.node_id);
        let (reply, stop) = handle_command(
            Ok(Command::AgentScanReport(scan_report)),
            &storage,
            &mut registered,
        )
        .expect("valid scan report stored");
        assert!(reply.is_none());
        assert!(!stop);
        let scans = storage.list_agent_scans().expect("list scans");
        assert_eq!(scans.len(), 1);
        assert_eq!(scans[0].scan_id, format!("{}:dsh", packet.hello.node_id));

        let (reply, stop) = handle_command(Ok(Command::Shutdown), &storage, &mut registered)
            .expect("shutdown command");
        assert!(reply.is_none());
        assert!(stop);

        let (reply, stop) = handle_command(
            protocol::decode::<Command>(r#"{"command":"__unknown__"}"#),
            &storage,
            &mut registered,
        )
        .expect("unknown command ignored");
        assert!(reply.is_none());
        assert!(!stop);

        let mut malformed = valid_packet(&KeyPair::generate());
        malformed.hello.fingerprint = "0".repeat(32);
        let error = handle_command(Ok(Command::Hello(malformed)), &storage, &mut registered)
            .expect_err("malformed fingerprint rejected");
        assert!(error.to_string().contains("fingerprint does not match"));
    }

    #[test]
    fn agent_scan_rejects_unregistered_spoofed_and_tampered_packets() {
        let (_db, storage) = sample_storage();
        let key_pair = KeyPair::generate();
        let node_id = node_id(&key_pair.public_key());
        let valid = valid_scan_packet(&key_pair, &node_id);

        let mut unregistered = None;
        let error = handle_command(
            Ok(Command::AgentScanReport(valid.clone())),
            &storage,
            &mut unregistered,
        )
        .expect_err("unregistered report");
        assert_unauthorized_scan(error);
        assert!(storage.list_agent_scans().expect("list scans").is_empty());

        handle_hello(&valid_packet(&key_pair), &storage, 100).expect("register device");
        let mut spoofed = valid.clone();
        spoofed.node_id = "00000000000000000000000000000000".to_owned();
        let error = handle_agent_scan(&spoofed, &storage).expect_err("spoofed node id");
        assert_unauthorized_scan(error);

        let mut tampered = valid.clone();
        if let Some(first) = tampered.signature.first_mut() {
            *first ^= 0x01;
        }
        let error = handle_agent_scan(&tampered, &storage).expect_err("tampered signature");
        assert_unauthorized_scan(error);

        let mut bad_bytes = valid.clone();
        bad_bytes.public_key = vec![0; 5];
        let error = handle_agent_scan(&bad_bytes, &storage).expect_err("bad public key");
        assert_unauthorized_scan(error);
        assert!(storage.list_agent_scans().expect("list scans").is_empty());
    }

    #[test]
    fn agent_scan_upserts_deterministic_scan_id() {
        let (_db, storage) = sample_storage();
        let key_pair = KeyPair::generate();
        let node_id = node_id(&key_pair.public_key());
        let valid = valid_scan_packet(&key_pair, &node_id);
        handle_agent_scan(&valid, &storage).expect("store first scan");
        handle_agent_scan(&valid, &storage).expect("overwrite with rescan");

        let scans = storage.list_agent_scans().expect("list scans");
        assert_eq!(scans.len(), 1);
        assert_eq!(scans[0].scan_id, format!("{node_id}:dsh"));
        assert_eq!(scans[0].node_id, node_id);
        assert_eq!(scans[0].agent_id, "dsh");
        assert_eq!(scans[0].state, "ready");
        assert_eq!(
            scans[0].capabilities_json,
            serde_json::json!(["prompt/image", "session/list"]).to_string()
        );
        assert_eq!(scans[0].note.as_deref(), Some("ok"));
        assert_eq!(scans[0].detected_bin.as_deref(), Some("/bin/dsh"));
        assert!(!scans[0].is_custom);
        assert_eq!(scans[0].scanned_at, 1234);
    }

    #[test]
    fn session_reports_require_prior_hello() {
        let (_db, storage) = sample_storage();
        let mut unregistered = None;

        let error = handle_command(
            Ok(session_event_command("s", 1, "text")),
            &storage,
            &mut unregistered,
        )
        .expect_err("event without hello");
        assert_session_rejected(error);
        assert!(unregistered.is_none());

        let error = handle_command(
            Ok(Command::SessionState {
                session_id: "s".to_owned(),
                state: "Running".to_owned(),
            }),
            &storage,
            &mut unregistered,
        )
        .expect_err("state without hello");
        assert_session_rejected(error);
    }

    #[test]
    fn session_event_and_state_ingest_only_own_sessions() {
        let (_db, storage) = sample_storage();
        let key_pair = KeyPair::generate();
        let node_id = identity::node_id(&key_pair.public_key());
        let mut registered = Some(node_id.clone());
        storage
            .create_session(&sample_session_for_test("own", &node_id))
            .expect("create own session");
        storage
            .create_session(&sample_session_for_test("other", "another-node"))
            .expect("create other session");

        let (reply, stop) = handle_command(
            Ok(session_event_command("own", 7, "text")),
            &storage,
            &mut registered,
        )
        .expect("own event accepted");
        assert!(reply.is_none());
        assert!(!stop);
        let events = storage.events_after("own", 0).expect("list events");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].node_id, node_id);
        assert_eq!(events[0].kind, "text");
        assert_eq!(events[0].payload_json, "{\"text\":\"hello\"}");
        assert_eq!(events[0].fd_started_at, Some(10));
        assert_eq!(events[0].fd_finished_at, None);
        assert_eq!(
            storage
                .get_session("own")
                .expect("get own")
                .expect("own exists")
                .last_seq,
            events[0].event_seq
        );

        let state = Command::SessionState {
            session_id: "own".to_owned(),
            state: "Running".to_owned(),
        };
        let (reply, stop) = handle_command(Ok(state.clone()), &storage, &mut registered)
            .expect("own state accepted");
        assert!(reply.is_none());
        assert!(!stop);
        assert_eq!(
            storage
                .get_session("own")
                .expect("get own")
                .expect("own exists")
                .state
                .as_deref(),
            Some("Running")
        );

        // A node cannot claim another device's session even if it knows the
        // session id. This is the ownership negative sample required by the
        // milestone.
        let error = handle_command(
            Ok(session_event_command("other", 8, "text")),
            &storage,
            &mut registered,
        )
        .expect_err("event for foreign session rejected");
        assert_session_rejected(error);
        let error = handle_command(
            Ok(Command::SessionState {
                session_id: "other".to_owned(),
                state: "Failed".to_owned(),
            }),
            &storage,
            &mut registered,
        )
        .expect_err("state for foreign session rejected");
        assert_session_rejected(error);
        assert!(storage
            .events_after("other", 0)
            .expect("list other events")
            .is_empty());
        assert_eq!(
            storage
                .get_session("other")
                .expect("get other")
                .expect("other exists")
                .state
                .as_deref(),
            None
        );

        // An unknown session must not be auto-created by a report.
        let error = handle_command(
            Ok(session_event_command("missing", 9, "text")),
            &storage,
            &mut registered,
        )
        .expect_err("unknown session rejected");
        assert_session_rejected(error);
        let error = handle_command(
            Ok(Command::SessionState {
                session_id: "missing".to_owned(),
                state: "Running".to_owned(),
            }),
            &storage,
            &mut registered,
        )
        .expect_err("unknown state session rejected");
        assert_session_rejected(error);
        assert_eq!(storage.get_session("missing").expect("get missing"), None);
    }

    #[test]
    fn session_handlers_propagate_storage_errors() {
        let (_db, storage) = sample_storage();
        let mut registered = Some("node".to_owned());
        storage
            .create_session(&sample_session_for_test("s", "node"))
            .expect("create session");
        let event_db = Storage::open(&_db.path()).expect("reopen event db");
        event_db
            .storage_conn()
            .execute_batch("DROP TABLE event")
            .expect("drop event table");
        let error = handle_command(
            Ok(session_event_command("s", 1, "text")),
            &storage,
            &mut registered,
        )
        .expect_err("event storage error");
        assert!(matches!(error, IngressError::Storage(_)));

        event_db
            .storage_conn()
            .execute_batch("DROP TABLE session")
            .expect("drop session table");
        let state_error = handle_command(
            Ok(Command::SessionState {
                session_id: "s".to_owned(),
                state: "Running".to_owned(),
            }),
            &storage,
            &mut registered,
        )
        .expect_err("state storage error");
        // With the session table gone, ownership verification fails before
        // the state UPDATE. Both are intentional rejections, never panics.
        assert_session_rejected(state_error);

        let (_state_db, state_storage) = sample_storage();
        state_storage
            .create_session(&sample_session_for_test("s", "node"))
            .expect("create state session");
        state_storage
            .storage_conn()
            .execute_batch(
                "CREATE TRIGGER deny_state_update BEFORE UPDATE ON session \
                 BEGIN SELECT RAISE(ABORT, 'state update denied by test'); END;",
            )
            .expect("create deny-state-update trigger");
        let state_error = handle_session_state(
            &SessionStateReport {
                node_id: "node".to_owned(),
                session_id: "s".to_owned(),
                state: "Running".to_owned(),
            },
            &state_storage,
        )
        .expect_err("state storage error");
        assert!(matches!(state_error, IngressError::Storage(_)));
    }

    #[test]
    fn update_heartbeat_offers_request_once_then_suppresses_repeats() {
        let db = ingress_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let key_pair = KeyPair::generate();
        let packet = valid_packet(&key_pair);
        let mut registered = Some(packet.hello.node_id.clone());
        handle_command(
            Ok(Command::Hello(packet.clone())),
            &storage,
            &mut registered,
        )
        .expect("hello");

        let (reply, stop) = handle_command(
            Ok(Command::Heartbeat(update_heartbeat_packet(
                &key_pair, 50, "0.2.0",
            ))),
            &storage,
            &mut registered,
        )
        .expect("eligible heartbeat");
        assert!(!stop);
        let frame = reply.expect("an UpdateRequest is offered");
        let command = protocol::decode::<Command>(&frame).expect("decode update request");
        assert_eq!(
            command,
            Command::UpdateRequest {
                version: HUB_VERSION.to_owned(),
                download_url: protocol::NODE_UPDATE_DOWNLOAD_PATH.to_owned(),
                sha256: protocol::NODE_UPDATE_SHA256_FROM_HEADER.to_owned(),
            }
        );
        assert_eq!(
            device_meta(&storage, &packet.hello.node_id)["update_phase"],
            serde_json::json!("requested")
        );
        let meta = device_meta(&storage, &packet.hello.node_id);
        assert!(
            meta["update_requested_at"].as_i64().is_some(),
            "a request must carry a timestamp for stale self-healing: {meta}"
        );
        assert_eq!(
            meta["update_target_version"],
            serde_json::json!(HUB_VERSION)
        );

        // Repeating the same heartbeat must not offer a second request:
        // offering wrote `update_phase = requested`, which gates further offers.
        let (reply, stop) = handle_command(
            Ok(Command::Heartbeat(update_heartbeat_packet(
                &key_pair, 51, "0.2.0",
            ))),
            &storage,
            &mut registered,
        )
        .expect("repeated heartbeat");
        assert!(reply.is_none(), "no duplicate UpdateRequest");
        assert!(!stop);
    }

    #[test]
    fn update_heartbeat_gate_checks_version_capability_and_phase() {
        let db = ingress_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let key_pair = KeyPair::generate();
        let packet = valid_packet(&key_pair);
        let mut registered = Some(packet.hello.node_id.clone());
        handle_command(
            Ok(Command::Hello(packet.clone())),
            &storage,
            &mut registered,
        )
        .expect("hello");
        let node = packet.hello.node_id.clone();

        // A current-version node is not behind, even with the capability.
        let (reply, _) = handle_command(
            Ok(Command::Heartbeat(update_heartbeat_packet(
                &key_pair,
                52,
                HUB_VERSION,
            ))),
            &storage,
            &mut registered,
        )
        .expect("current version");
        assert!(reply.is_none(), "current version gets no update");

        // A lower-version node without the `update` capability is never sent
        // a frame it cannot decode.
        let vk = key_pair.public_key();
        let id = node_id(&vk);
        let fp = fingerprint(&vk);
        let mut no_cap = sample_heartbeat(&id, 53);
        no_cap.node_version = "0.2.0".to_owned();
        let (reply, _) = handle_command(
            Ok(Command::Heartbeat(sign_heartbeat(
                &key_pair, &id, &fp, no_cap,
            ))),
            &storage,
            &mut registered,
        )
        .expect("no update capability");
        assert!(reply.is_none(), "node without update cap gets no update");

        // An unparseable version cannot prove the node is behind: fail-safe
        // keeps the connection but offers no update.
        let (reply, _) = handle_command(
            Ok(Command::Heartbeat(update_heartbeat_packet(
                &key_pair,
                54,
                "not-a-version",
            ))),
            &storage,
            &mut registered,
        )
        .expect("unparseable version");
        assert!(reply.is_none(), "unparseable version gets no update");

        // In-progress phases block a fresh offer; idle, rolled_back and failed
        // phases permit one. `committed` is covered separately below because
        // its decision also depends on the stored target version.
        for phase in ["downloading", "verifying", "replacing", "requested"] {
            set_device_meta(
                &storage,
                &node,
                serde_json::json!({ "update_phase": phase }),
            );
            let (reply, _) = handle_command(
                Ok(Command::Heartbeat(update_heartbeat_packet(
                    &key_pair, 60, "0.2.0",
                ))),
                &storage,
                &mut registered,
            )
            .expect("blocked phase");
            assert!(reply.is_none(), "phase {phase} must block a new offer");
        }
        for phase in ["idle", "rolled_back", "failed"] {
            set_device_meta(
                &storage,
                &node,
                serde_json::json!({ "update_phase": phase }),
            );
            let (reply, _) = handle_command(
                Ok(Command::Heartbeat(update_heartbeat_packet(
                    &key_pair, 61, "0.2.0",
                ))),
                &storage,
                &mut registered,
            )
            .expect("allowed phase");
            assert!(reply.is_some(), "phase {phase} must allow a new offer");
        }

        // A malformed stored meta_json is treated as idle, not as a wedge.
        let device = storage.get_device(&node).expect("get").expect("exists");
        storage
            .upsert_device(&storage::Device {
                meta_json: "not json".to_owned(),
                ..device
            })
            .expect("seed malformed meta");
        let (reply, _) = handle_command(
            Ok(Command::Heartbeat(update_heartbeat_packet(
                &key_pair, 62, "0.2.0",
            ))),
            &storage,
            &mut registered,
        )
        .expect("malformed meta");
        assert!(reply.is_some(), "malformed meta must not wedge updates");
    }

    #[test]
    fn update_heartbeat_repushes_committed_nodes_whose_target_version_changed() {
        let (_db, storage) = sample_storage();
        let key_pair = KeyPair::generate();
        let hello = valid_packet(&key_pair);
        let node = hello.hello.node_id.clone();
        handle_hello(&hello, &storage, 100).expect("register device");
        let mut registered = Some(node.clone());

        // Control half: committed against this Hub version is deduplicated.
        set_device_meta(
            &storage,
            &node,
            serde_json::json!({
                "update_phase": "committed",
                "update_target_version": HUB_VERSION,
            }),
        );
        let (reply, _) = handle_command(
            Ok(Command::Heartbeat(update_heartbeat_packet(
                &key_pair, 71, "0.2.0",
            ))),
            &storage,
            &mut registered,
        )
        .expect("committed at current target");
        assert!(reply.is_none(), "same target must not be re-pushed");

        // Experimental half: a Hub upgrade makes the old commitment stale.
        set_device_meta(
            &storage,
            &node,
            serde_json::json!({
                "update_phase": "committed",
                "update_target_version": "0.7.0",
            }),
        );
        let (reply, _) = handle_command(
            Ok(Command::Heartbeat(update_heartbeat_packet(
                &key_pair, 72, "0.2.0",
            ))),
            &storage,
            &mut registered,
        )
        .expect("committed at older target");
        assert!(reply.is_some(), "a new Hub version must be re-pushed");

        // In-flight phases stay untouched even when the Hub version changed.
        for phase in ["requested", "downloading", "verifying", "rolling_back"] {
            set_device_meta(
                &storage,
                &node,
                serde_json::json!({
                    "update_phase": phase,
                    "update_target_version": "0.7.0",
                }),
            );
            let (reply, _) = handle_command(
                Ok(Command::Heartbeat(update_heartbeat_packet(
                    &key_pair, 73, "0.2.0",
                ))),
                &storage,
                &mut registered,
            )
            .expect("in-flight phase");
            assert!(reply.is_none(), "phase {phase} must not be interrupted");
        }
    }

    #[test]
    fn update_heartbeat_self_heals_stale_requested_but_not_fresh_ones() {
        let (_db, storage) = sample_storage();
        let key_pair = KeyPair::generate();
        let hello = valid_packet(&key_pair);
        let node = hello.hello.node_id.clone();
        handle_hello(&hello, &storage, 100).expect("register device");
        let mut registered = Some(node.clone());
        let now = now_millis().expect("clock");

        // An un-timestamped `requested` cannot be proven stale.
        set_device_meta(
            &storage,
            &node,
            serde_json::json!({ "update_phase": "requested" }),
        );
        let (reply, _) = handle_command(
            Ok(Command::Heartbeat(update_heartbeat_packet(
                &key_pair, 80, "0.2.0",
            ))),
            &storage,
            &mut registered,
        )
        .expect("requested without timestamp");
        assert!(reply.is_none(), "no timestamp means no speculative re-send");

        // Control half: a fresh request is still trusted.
        set_device_meta(
            &storage,
            &node,
            serde_json::json!({
                "update_phase": "requested",
                "update_requested_at": now,
            }),
        );
        let (reply, _) = handle_command(
            Ok(Command::Heartbeat(update_heartbeat_packet(
                &key_pair, 81, "0.2.0",
            ))),
            &storage,
            &mut registered,
        )
        .expect("fresh requested");
        assert!(reply.is_none(), "a fresh request must not be repeated");

        // Experimental half: a request older than the TTL is re-sent, and the
        // retry refreshes the timestamp so it does not loop on every heartbeat.
        set_device_meta(
            &storage,
            &node,
            serde_json::json!({
                "update_phase": "requested",
                "update_requested_at": now - UPDATE_REQUEST_TTL_MS,
            }),
        );
        let (reply, _) = handle_command(
            Ok(Command::Heartbeat(update_heartbeat_packet(
                &key_pair, 82, "0.2.0",
            ))),
            &storage,
            &mut registered,
        )
        .expect("stale requested");
        assert!(reply.is_some(), "a stale request must be re-sent");
        let meta = device_meta(&storage, &node);
        assert!(
            meta["update_requested_at"]
                .as_i64()
                .is_some_and(|at| at >= now),
            "a retry must refresh its timestamp: {meta}"
        );
        let (reply, _) = handle_command(
            Ok(Command::Heartbeat(update_heartbeat_packet(
                &key_pair, 83, "0.2.0",
            ))),
            &storage,
            &mut registered,
        )
        .expect("heartbeat after retry");
        assert!(reply.is_none(), "the retry must suppress further offers");
    }

    #[test]
    fn update_status_requires_matching_connection_and_records_progress() {
        let db = ingress_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let key_pair = KeyPair::generate();
        let packet = valid_packet(&key_pair);
        let mut registered = None;

        // No prior hello: rejected before any storage write.
        let error = handle_command(
            Ok(Command::UpdateStatus {
                node_id: "node-a".to_owned(),
                phase: "downloading".to_owned(),
                error: None,
            }),
            &storage,
            &mut registered,
        )
        .expect_err("update status without hello");
        assert!(error.to_string().contains("prior hello"));

        handle_command(
            Ok(Command::Hello(packet.clone())),
            &storage,
            &mut registered,
        )
        .expect("hello");
        let node = packet.hello.node_id.clone();

        // Control half: a status from the connection's own hello identity
        // really reaches storage. This prevents the spoof case below from
        // passing merely because status writes are always rejected.
        handle_command(
            Ok(Command::UpdateStatus {
                node_id: node.clone(),
                phase: "downloading".to_owned(),
                error: None,
            }),
            &storage,
            &mut registered,
        )
        .expect("own update status");
        let control_meta = device_meta(&storage, &node);
        assert_eq!(
            control_meta["update_phase"],
            serde_json::json!("downloading")
        );

        // Experimental half: a frame claiming another device's id is
        // rejected, leaving the control metadata untouched.
        let error = handle_command(
            Ok(Command::UpdateStatus {
                node_id: "00000000000000000000000000000000".to_owned(),
                phase: "committed".to_owned(),
                error: None,
            }),
            &storage,
            &mut registered,
        )
        .expect_err("spoofed update status");
        assert!(error.to_string().contains("does not match this connection"));
        assert_eq!(
            device_meta(&storage, &node),
            control_meta,
            "spoofed status must not pollute the victim's meta"
        );

        // A registered id with no device row is rejected by the handler.
        let mut ghost = Some("11111111111111111111111111111111".to_owned());
        let error = handle_command(
            Ok(Command::UpdateStatus {
                node_id: "11111111111111111111111111111111".to_owned(),
                phase: "downloading".to_owned(),
                error: None,
            }),
            &storage,
            &mut ghost,
        )
        .expect_err("update status for a device missing from storage");
        assert!(error.to_string().contains("unregistered device"));

        // Malformed stored meta_json does not block a status write.
        let device = storage.get_device(&node).expect("get").expect("exists");
        storage
            .upsert_device(&storage::Device {
                meta_json: "not json".to_owned(),
                ..device
            })
            .expect("seed malformed meta");
        handle_command(
            Ok(Command::UpdateStatus {
                node_id: node.clone(),
                phase: "downloading".to_owned(),
                error: Some("connection reset".to_owned()),
            }),
            &storage,
            &mut registered,
        )
        .expect("status over malformed meta");
        let meta = device_meta(&storage, &node);
        assert_eq!(meta["update_phase"], serde_json::json!("downloading"));
        assert_eq!(meta["update_error"], serde_json::json!("connection reset"));

        // A later error-free report clears the stale error key.
        handle_command(
            Ok(Command::UpdateStatus {
                node_id: node.clone(),
                phase: "verifying".to_owned(),
                error: None,
            }),
            &storage,
            &mut registered,
        )
        .expect("error-free status");
        let meta = device_meta(&storage, &node);
        assert_eq!(meta["update_phase"], serde_json::json!("verifying"));
        assert_eq!(meta.get("update_error"), None, "stale error cleared");
    }

    #[tokio::test]
    async fn storage_actor_update_path_offers_and_records_status() {
        let db = ingress_temp_db();
        let (actor, task) = start_actor(Storage::open(&db.path()).expect("open storage"));
        let key_pair = KeyPair::generate();
        let packet = valid_packet(&key_pair);
        let mut registered = None;
        actor
            .handle_command(Ok(Command::Hello(packet.clone())), &mut registered)
            .await
            .expect("hello through actor");
        let node = packet.hello.node_id.clone();

        // Eligible heartbeat through the actor path returns an encoded reply.
        let (reply, stop) = actor
            .handle_command(
                Ok(Command::Heartbeat(update_heartbeat_packet(
                    &key_pair, 70, "0.2.0",
                ))),
                &mut registered,
            )
            .await
            .expect("update heartbeat through actor");
        assert!(!stop);
        let frame = reply.expect("actor offers update");
        let command = protocol::decode::<Command>(&frame).expect("decode");
        assert!(matches!(command, Command::UpdateRequest { .. }));

        // UpdateStatus through the actor writes meta_json like the sync path.
        actor
            .handle_command(
                Ok(Command::UpdateStatus {
                    node_id: node.clone(),
                    phase: "downloading".to_owned(),
                    error: None,
                }),
                &mut registered,
            )
            .await
            .expect("status through actor");
        let storage = Storage::open(&db.path()).expect("reopen storage");
        assert_eq!(
            device_meta(&storage, &node)["update_phase"],
            serde_json::json!("downloading")
        );

        actor
            .handle_command(Ok(Command::Shutdown), &mut registered)
            .await
            .expect("shutdown through actor");
        drop(actor);
        task.await.expect("actor task");
    }

    #[tokio::test]
    async fn storage_actor_dispatches_commands_and_tracks_registration() {
        let db = ingress_temp_db();
        let (actor, task) = start_actor(Storage::open(&db.path()).expect("open storage"));
        let key_pair = KeyPair::generate();
        let packet = valid_packet(&key_pair);
        let mut registered = None;

        let (reply, stop) = actor
            .handle_command(Ok(Command::Hello(packet.clone())), &mut registered)
            .await
            .expect("hello through actor");
        assert!(!stop);
        let ack: HelloAck = protocol::decode(&reply.expect("ack")).expect("decode ack");
        assert_eq!(ack, HelloAck { ok: true });
        assert_eq!(registered.as_deref(), Some(packet.hello.node_id.as_str()));

        // Session reports go through the same actor path so storage writes
        // never run on the WebSocket reader task.
        let session_node = packet.hello.node_id.clone();
        let session_storage = Storage::open(&db.path()).expect("open session storage");
        session_storage
            .create_session(&sample_session_for_test("s", &session_node))
            .expect("create actor session");
        let mut session_registered = Some(session_node);
        let (reply, stop) = actor
            .handle_command(
                Ok(session_event_command("s", 1, "text")),
                &mut session_registered,
            )
            .await
            .expect("session event through actor");
        assert!(reply.is_none());
        assert!(!stop);
        let (reply, stop) = actor
            .handle_command(
                Ok(Command::SessionState {
                    session_id: "s".to_owned(),
                    state: "Running".to_owned(),
                }),
                &mut session_registered,
            )
            .await
            .expect("session state through actor");
        assert!(reply.is_none());
        assert!(!stop);
        let actor_events = session_storage.events_after("s", 0).expect("actor events");
        assert_eq!(actor_events.len(), 1);
        assert_eq!(
            session_storage
                .get_session("s")
                .expect("get actor session")
                .expect("actor session exists")
                .state
                .as_deref(),
            Some("Running")
        );

        // A heartbeat without a prior hello must be rejected by the actor too.
        let mut unregistered = None;
        let error = actor
            .handle_command(
                Ok(Command::Heartbeat(valid_heartbeat_packet(&key_pair, 54))),
                &mut unregistered,
            )
            .await
            .expect_err("heartbeat through actor without hello");
        assert!(error.to_string().contains("prior hello"));

        let (reply, stop) = actor
            .handle_command(
                Ok(Command::Heartbeat(valid_heartbeat_packet(&key_pair, 55))),
                &mut registered,
            )
            .await
            .expect("heartbeat through actor");
        assert!(reply.is_none());
        assert!(!stop);
        assert_eq!(registered.as_deref(), Some(packet.hello.node_id.as_str()));

        let scan_packet = valid_scan_packet(&key_pair, &packet.hello.node_id);
        let (reply, stop) = actor
            .handle_command(
                Ok(Command::AgentScanReport(scan_packet.clone())),
                &mut registered,
            )
            .await
            .expect("scan report through actor");
        assert!(reply.is_none());
        assert!(!stop);
        let mut actor_unregistered = None;
        let error = actor
            .handle_command(
                Ok(Command::AgentScanReport(scan_packet.clone())),
                &mut actor_unregistered,
            )
            .await
            .expect_err("actor scan without prior hello");
        assert_unauthorized_scan(error);
        let mut spoofed = scan_packet.clone();
        spoofed.node_id = "00000000000000000000000000000000".to_owned();
        let error = actor
            .handle_command(Ok(Command::AgentScanReport(spoofed)), &mut registered)
            .await
            .expect_err("actor rejects spoofed scan");
        assert_unauthorized_scan(error);
        let mut tampered = scan_packet;
        if let Some(first) = tampered.signature.first_mut() {
            *first ^= 0x01;
        }
        let error = actor
            .handle_command(Ok(Command::AgentScanReport(tampered)), &mut registered)
            .await
            .expect_err("actor rejects tampered scan");
        assert_unauthorized_scan(error);

        let (reply, stop) = actor
            .handle_command(Ok(Command::Shutdown), &mut registered)
            .await
            .expect("shutdown through actor");
        assert!(reply.is_none());
        assert!(stop);

        let (reply, stop) = actor
            .handle_command(
                protocol::decode::<Command>(r#"{"command":"__unknown__"}"#),
                &mut registered,
            )
            .await
            .expect("unknown through actor");
        assert!(reply.is_none());
        assert!(!stop);

        actor
            .mark_disconnected(&packet.hello.node_id)
            .await
            .expect("mark offline through actor");
        drop(actor);
        task.await.expect("actor task");

        let storage = Storage::open(&db.path()).expect("reopen storage");
        let device = storage
            .get_device(&packet.hello.node_id)
            .expect("get device")
            .expect("device exists");
        assert_eq!(device.status, "offline");
        assert!(
            device.last_heartbeat.expect("last_heartbeat set") >= 55,
            "actor heartbeat must record Hub receive time, not client time 55"
        );
    }

    #[tokio::test]
    async fn storage_actor_reports_stopped_and_dropped_receiver() {
        let db = ingress_temp_db();
        let (actor, task) = start_actor(Storage::open(&db.path()).expect("open storage"));
        task.abort();
        sleep(Duration::from_millis(20)).await;
        let error = actor
            .mark_disconnected("node")
            .await
            .expect_err("actor stopped");
        assert_eq!(error.to_string(), "storage actor stopped");

        let db = ingress_temp_db();
        let storage = Storage::open(&db.path()).expect("open storage");
        let (sender, requests) = mpsc::channel(1);
        let (reply_tx, reply_rx) = oneshot::channel();
        drop(reply_rx);
        let request: StorageRequest = Box::new(|_storage| Ok(String::new()));
        sender
            .send((request, reply_tx))
            .await
            .expect("queue dropped receiver request");
        drop(sender);
        run_storage_actor(requests, storage).await;
    }

    #[tokio::test]
    async fn serve_handles_hello_heartbeat_and_marks_offline_on_drop() {
        let (db, storage) = sample_storage();
        let db_path = db.path();
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral listener");
        let connect_bind = listener.local_addr().expect("local addr").to_string();
        let server_storage = Storage::open(&db_path).expect("open server storage");
        let shutdown = ServeShutdown::default();
        let test_shutdown = shutdown.clone();
        let server = tokio::spawn(async move {
            let _ = serve_bound(listener, server_storage, shutdown).await;
        });

        let (mut ws, _) = timeout(
            Duration::from_secs(2),
            connect_async(format!("ws://{connect_bind}")),
        )
        .await
        .expect("connect timeout")
        .expect("connect websocket");

        let key_pair = KeyPair::generate();
        let packet = valid_packet(&key_pair);
        let hello_frame = protocol::encode(&Command::Hello(packet.clone())).expect("encode hello");
        ws.send(Message::Text(hello_frame.into()))
            .await
            .expect("send hello");
        let reply = timeout(Duration::from_secs(2), ws.next())
            .await
            .expect("read ack timeout")
            .expect("ack message")
            .expect("ack frame");
        let text = reply.into_text().expect("text ack");
        let ack: HelloAck = protocol::decode(text.as_ref()).expect("decode ack");
        assert_eq!(ack, HelloAck { ok: true });

        let hb = valid_heartbeat_packet(&key_pair, 777);
        let hb_frame = protocol::encode(&Command::Heartbeat(hb)).expect("encode heartbeat");
        ws.send(Message::Text(hb_frame.into()))
            .await
            .expect("send heartbeat");
        sleep(Duration::from_millis(100)).await;

        let online = storage
            .get_device(&packet.hello.node_id)
            .expect("get device")
            .expect("device exists");
        assert_eq!(online.status, "online");
        assert!(
            online.last_heartbeat.expect("last_heartbeat set") >= 777,
            "integration heartbeat must record Hub receive time, not client time 777"
        );

        drop(ws);
        sleep(Duration::from_millis(100)).await;
        let offline = storage
            .get_device(&packet.hello.node_id)
            .expect("get device after drop")
            .expect("device exists after drop");
        assert_eq!(offline.status, "offline");
        test_shutdown.stop();
        let result = timeout(Duration::from_secs(2), server)
            .await
            .expect("serve stop timed out");
        assert!(matches!(result, Ok(())));
    }

    #[tokio::test]
    async fn serve_binds_parsed_address_and_accepts_a_connection() {
        let (_db, _storage) = sample_storage();
        let shutdown = ServeShutdown::default();
        let probe = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("reserve ephemeral port");
        let bind = probe.local_addr().expect("local addr").to_string();
        drop(probe);
        let (_db2, server_storage) = sample_storage();
        let serve_bind = bind.clone();
        let test_shutdown = shutdown.clone();
        let server = tokio::spawn(async move {
            let _ = serve(&serve_bind, server_storage, test_shutdown).await;
        });
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        let (mut ws, _) = loop {
            let attempt = connect_async(format!("ws://{bind}")).await;
            match attempt {
                Ok(pair) => break pair,
                Err(error) => {
                    assert!(
                        tokio::time::Instant::now() < deadline,
                        "connect failed: {error}"
                    );
                    sleep(Duration::from_millis(20)).await;
                }
            }
        };
        let frame = protocol::encode(&Command::Shutdown).expect("encode shutdown");
        ws.send(Message::Text(frame.into()))
            .await
            .expect("send shutdown");
        sleep(Duration::from_millis(100)).await;
        shutdown.stop();
        let result = timeout(Duration::from_secs(2), server)
            .await
            .expect("server task timed out");
        assert!(matches!(result, Ok(())));
    }

    #[tokio::test]
    async fn serve_rejects_invalid_bind_address() {
        let (_db, storage) = sample_storage();
        let error = serve("not-an-address", storage, ServeShutdown::default())
            .await
            .expect_err("invalid bind rejected");
        assert!(matches!(error, IngressError::Bind(_)));

        let (_db2, storage2) = sample_storage();
        let occupied = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("occupy ephemeral port");
        let bind = occupied.local_addr().expect("local addr").to_string();
        let error = serve(&bind, storage2, ServeShutdown::default())
            .await
            .expect_err("occupied bind rejected");
        assert!(matches!(error, IngressError::Bind(_)));
        drop(occupied);

        let (_db3, storage3) = sample_storage();
        let shutdown = ServeShutdown::default();
        let test_shutdown = shutdown.clone();
        let free_bind = bind.clone();
        let server = tokio::spawn(async move {
            let _ = serve(&free_bind, storage3, test_shutdown).await;
        });
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        let (mut ws, _) = loop {
            match connect_async(format!("ws://{bind}")).await {
                Ok(pair) => break pair,
                Err(error) => {
                    assert!(
                        tokio::time::Instant::now() < deadline,
                        "connect failed: {error}"
                    );
                    sleep(Duration::from_millis(20)).await;
                }
            }
        };
        let frame = protocol::encode(&Command::Shutdown).expect("encode shutdown");
        ws.send(Message::Text(frame.into()))
            .await
            .expect("send shutdown");
        shutdown.stop();
        let result = timeout(Duration::from_secs(2), server)
            .await
            .expect("server task timed out");
        assert!(matches!(result, Ok(())));
    }

    #[tokio::test]
    async fn serve_connection_breaks_on_command_error() {
        let (_db, storage) = sample_storage();
        let (actor, task) = start_actor(storage);
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral listener");
        let bind = listener.local_addr().expect("local addr").to_string();
        let conn = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.expect("accept client");
            serve_connection(stream, actor).await;
        });
        let (mut ws, _) = connect_async(format!("ws://{bind}"))
            .await
            .expect("connect websocket");
        // A validly framed Hello with a bad signature makes the storage
        // actor fail the command, which must break the connection loop.
        let key_pair = KeyPair::generate();
        let mut packet = valid_packet(&key_pair);
        packet.signature = vec![0; 64];
        let frame = serde_json::to_string(&Command::Hello(packet)).expect("encode bad hello");
        ws.send(Message::Text(frame.into()))
            .await
            .expect("send invalid-signature hello");
        timeout(Duration::from_secs(2), conn)
            .await
            .expect("connection task timed out")
            .expect("connection task");
        drop(ws);
        drop(task);
    }

    #[tokio::test]
    async fn serve_connection_ignores_binary_then_breaks_on_close() {
        let (_db, storage) = sample_storage();
        let (actor, task) = start_actor(storage);
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral listener");
        let bind = listener.local_addr().expect("local addr").to_string();
        let conn = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.expect("accept client");
            serve_connection(stream, actor).await;
        });
        let (mut ws, _) = connect_async(format!("ws://{bind}"))
            .await
            .expect("connect websocket");
        ws.send(Message::Binary(vec![1, 2, 3].into()))
            .await
            .expect("send binary frame");
        ws.send(Message::Close(None))
            .await
            .expect("send close frame");
        timeout(Duration::from_secs(2), conn)
            .await
            .expect("connection task timed out")
            .expect("connection task");
        drop(ws);
        drop(task);
    }

    #[tokio::test]
    async fn serve_connection_reports_ack_send_failure() {
        let (_db, storage) = sample_storage();
        let (actor, task) = start_actor(storage);
        let (client, server) = tokio::io::duplex(4096);
        let conn = tokio::spawn(async move {
            serve_connection(server, actor).await;
        });
        let (mut ws, _) = tokio_tungstenite::client_async("ws://localhost/", client)
            .await
            .expect("websocket handshake");
        let key_pair = KeyPair::generate();
        let packet = valid_packet(&key_pair);
        let frame = protocol::encode(&Command::Hello(packet)).expect("encode hello");
        ws.send(Message::Text(frame.into()))
            .await
            .expect("send hello");
        // Drop the raw stream without a Close frame: the server's ack write
        // then fails with BrokenPipe and takes the ack-failure branch.
        drop(ws);
        timeout(Duration::from_secs(2), conn)
            .await
            .expect("connection task timed out")
            .expect("connection task");
        drop(task);
    }

    #[tokio::test]
    async fn serve_connection_ignores_failed_websocket_handshake() {
        let (_db, storage) = sample_storage();
        let (actor, task) = start_actor(storage);
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral listener");
        let bind = listener.local_addr().expect("local addr").to_string();
        let conn = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.expect("accept client");
            serve_connection(stream, actor).await;
        });
        let mut stream = tokio::net::TcpStream::connect(bind)
            .await
            .expect("connect raw TCP");
        stream
            .write_all(b"GET /not-websocket HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .expect("send bad handshake");
        drop(stream);
        timeout(Duration::from_secs(2), conn)
            .await
            .expect("connection task timed out")
            .expect("connection task");
        drop(task);
    }

    #[tokio::test]
    async fn serve_connection_reports_disconnect_bookkeeping_failure() {
        let (_db, storage) = sample_storage();
        let (actor, task) = start_actor(storage);
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral listener");
        let bind = listener.local_addr().expect("local addr").to_string();
        let conn = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.expect("accept client");
            serve_connection(stream, actor).await;
        });
        let (mut ws, _) = connect_async(format!("ws://{bind}"))
            .await
            .expect("connect websocket");
        let key_pair = KeyPair::generate();
        let packet = valid_packet(&key_pair);
        let frame = protocol::encode(&Command::Hello(packet)).expect("encode hello");
        ws.send(Message::Text(frame.into()))
            .await
            .expect("send hello");
        let ack = timeout(Duration::from_secs(2), ws.next())
            .await
            .expect("ack timeout")
            .expect("ack frame")
            .expect("ack");
        assert!(ack.is_text());
        task.abort();
        let _ = task.await;
        drop(ws);
        timeout(Duration::from_secs(2), conn)
            .await
            .expect("connection task timed out")
            .expect("connection task");
    }

    #[test]
    fn temp_db_reports_cleanup_failure() {
        let before = CLEANUP_ERRORS.load(Ordering::SeqCst);
        let db = ingress_temp_db();
        // Removing the directory first makes `Drop`'s `remove_dir_all` fail,
        // which must flow through the shared reporting callback.
        db.sabotage_cleanup().expect("remove temp dir before Drop");
        drop(db);
        assert!(
            CLEANUP_ERRORS.load(Ordering::SeqCst) > before,
            "Drop must report the cleanup failure through the shared callback"
        );
    }

    fn seed_branch_bundle_storage(storage: &storage::Storage) {
        storage
            .insert_project(&storage::Project {
                project_id: "p1".to_owned(),
                name: "Foundry".to_owned(),
                has_code: true,
                status: "active".to_owned(),
                created_at: 10,
                archived_at: None,
            })
            .expect("insert project");
        storage
            .insert_binding(&storage::Binding {
                binding_id: "b1".to_owned(),
                project_id: "p1".to_owned(),
                node_id: "node-1".to_owned(),
                cwd: "/srv/work".to_owned(),
                created_at: 11,
            })
            .expect("insert binding");
        storage
            .create_session(&storage::Session {
                session_id: "t1".to_owned(),
                node_id: "node-1".to_owned(),
                agent_id: "dsh".to_owned(),
                origin: "fd_created".to_owned(),
                title: Some("Implement stage1".to_owned()),
                cwd: "/workspace".to_owned(),
                state: Some(protocol::vocabulary::TASK_STATE_PENDING.to_owned()),
                created_at: 12,
                last_seq: 0,
                project_id: Some("p1".to_owned()),
                prompt: Some("Read the milestone".to_owned()),
                done_when_criteria: Some("tests pass".to_owned()),
                done_when_description: Some("All gates green".to_owned()),
                needs_human_acceptance: true,
                failure_reason: None,
                allowed_node_ids_json: Some("[]".to_owned()),
                allowed_agent_ids_json: Some("[]".to_owned()),
                profile_id: None,
                current_execution_id: None,
                updated_at: Some(12),
            })
            .expect("insert task session");
        storage
            .insert_execution(&storage::Execution {
                execution_id: "e1".to_owned(),
                task_id: "t1".to_owned(),
                project_id: "p1".to_owned(),
                node_id: "node-1".to_owned(),
                agent_id: "claude".to_owned(),
                state: "queued".to_owned(),
                reason: None,
                output_json: None,
                created_at: 13,
                started_at: None,
                finished_at: None,
            })
            .expect("insert execution");
        storage
            .insert_task_branch(&storage::TaskBranch {
                session_id: "t1".to_owned(),
                project_id: "p1".to_owned(),
                branch_name: "fd/t1".to_owned(),
                base_sha: "base0001".to_owned(),
                head_sha: None,
                pushed_at: None,
            })
            .expect("insert task branch");
    }

    fn branch_bundle_packet(
        head_sha: &str,
        fd_bundle_b64: Option<String>,
    ) -> protocol::TaskBranchBundlePacket {
        protocol::TaskBranchBundlePacket {
            execution_id: "e1".to_owned(),
            task_id: "t1".to_owned(),
            node_id: "node-1".to_owned(),
            branch_name: "fd/t1".to_owned(),
            head_sha: head_sha.to_owned(),
            base_sha: "base0001".to_owned(),
            fd_bundle_b64,
        }
    }

    #[test]
    fn task_branch_bundle_empty_outcome_is_accepted_without_outbox() {
        let (_db, storage) = sample_storage();
        seed_branch_bundle_storage(&storage);
        handle_task_branch_bundle(&branch_bundle_packet("base0001", None), &storage)
            .expect("empty outcome accepted");
        assert!(
            storage
                .list_git_outbox("p1")
                .expect("list outbox")
                .is_empty(),
            "empty outcome must not enqueue any git work"
        );
    }

    #[test]
    fn task_branch_bundle_missing_payload_with_new_head_is_rejected() {
        let (_db, storage) = sample_storage();
        seed_branch_bundle_storage(&storage);
        let error = handle_task_branch_bundle(&branch_bundle_packet("head0002", None), &storage)
            .expect_err("missing payload with new head must be rejected");
        assert_session_rejected(error);
    }

    #[test]
    fn task_branch_bundle_blank_payload_is_rejected() {
        let (_db, storage) = sample_storage();
        seed_branch_bundle_storage(&storage);
        let error = handle_task_branch_bundle(
            &branch_bundle_packet("head0002", Some("  ".to_owned())),
            &storage,
        )
        .expect_err("blank bundle payload must be rejected");
        assert_session_rejected(error);
    }

    #[test]
    fn task_branch_bundle_nonempty_payload_enqueues_push_branch() {
        let (_db, storage) = sample_storage();
        seed_branch_bundle_storage(&storage);
        handle_task_branch_bundle(
            &branch_bundle_packet("head0002", Some("QUJD".to_owned())),
            &storage,
        )
        .expect("nonempty bundle accepted");
        let outbox = storage.list_git_outbox("p1").expect("list outbox");
        assert_eq!(outbox.len(), 1, "exactly one push-branch action enqueued");
        assert_eq!(outbox[0].kind, crate::git::OUTBOX_PUSH_BRANCH);
        assert_eq!(outbox[0].execution_id.as_deref(), Some("e1"));
        assert!(
            outbox[0].payload_json.contains("QUJD"),
            "payload carries the bundle bytes: {}",
            outbox[0].payload_json
        );
    }

    #[test]
    fn now_millis_returns_positive_epoch_millis() {
        let now = now_millis().expect("system clock");
        assert!(now > 1_600_000_000_000);
    }
}
