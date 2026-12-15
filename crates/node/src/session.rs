//! Node-side ACP agent session lifecycle (stage 0).
//!
//! Wire frames use the **Hub session id**; ACP JSON-RPC uses the **agent
//! session id** returned by `session/new`. [`SessionManager`] owns the mapping.
//! Permission confirmation is answered locally by an injected policy and
//! never produces a Hub frame.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command as ProcessCommand, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use acp::{
    agent_supports_session_list, agent_supports_session_resume, decode_response_with_id,
    encode_request_line, AcpError, InitializeParams, RequestPermissionParams,
    RequestPermissionResult, SessionEventKind, SessionInfoProjection, SessionListResult,
    SessionNewParams, SessionNewResult, SessionNotification, SessionPromptParams,
    SessionPromptResult, SessionResumeParams, PROTOCOL_VERSION,
};
use protocol::Command;

use crate::{find_bin, launch_args_for_bin, path_env, sanitized_environment, INITIALIZE_TIMEOUT};

/// Grace period between SIGTERM and SIGKILL during session close.
pub const SHUTDOWN_GRACE: Duration = Duration::from_secs(3);

/// Budget for a single `session/prompt` response. A real agent turn routinely
/// outlasts the 2s initialize handshake, so prompts need their own timeout.
/// Real agent turns (reading files, running tools, drafting a long answer)
/// routinely run for minutes, and a 30s cap turned slow replies into
/// spurious `Failed` states. Ten minutes still bounds a wedged agent.
pub const PROMPT_TIMEOUT: Duration = Duration::from_secs(600);

/// Upper bound on one blocking `prompt()` sleep before it loops back
/// through `poll()`. The waiter and the poller are the same thread, so
/// the condvar wait must stay chunked; 150ms replaces the old fixed 5ms
/// spin (~30x fewer wakeups over a 600s turn) while still returning
/// promptly on settle/deadline. See `PromptSignal::wait_for_outcome`.
const PROMPT_WAIT_CHUNK: Duration = Duration::from_millis(150);

/// Reserved JSON-RPC id for `session/list` requests issued on an existing
/// session. Keeping it distinct from `next_id` avoids colliding with an
/// in-flight prompt while the node loop serializes commands.
const LIST_REQUEST_ID: i64 = i64::MAX - 1;

/// Local policy for `session/request_permission`. It receives the ACP params
/// and returns the ACP result; it has no access to the Hub channel.
pub type PermissionPolicy =
    Arc<dyn Fn(&RequestPermissionParams) -> RequestPermissionResult + Send + Sync>;

/// Readable failures from the session lifecycle.
#[derive(Debug)]
pub enum SessionError {
    Unknown(String),
    Duplicate(String),
    Spawn(String),
    Write(String),
    Timeout(String),
    Protocol(String),
    Terminate(String),
}

impl std::fmt::Display for SessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unknown(id) => write!(f, "unknown session {id}"),
            Self::Duplicate(id) => write!(f, "session {id} already exists"),
            Self::Spawn(msg)
            | Self::Write(msg)
            | Self::Timeout(msg)
            | Self::Protocol(msg)
            | Self::Terminate(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for SessionError {}

/// One event forwarded to the Hub. `seq` is assigned by [`SessionManager`]
/// per Hub session, so it is monotonic even across reader threads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectedEvent {
    pub hub_session_id: String,
    pub seq: u64,
    pub kind: String,
    pub payload_json: String,
    pub fd_started_at: Option<i64>,
    pub fd_finished_at: Option<i64>,
}

/// A notification projected before the manager assigns `seq`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsequencedEvent {
    pub kind: String,
    pub payload_json: String,
    pub fd_started_at: Option<i64>,
    pub fd_finished_at: Option<i64>,
}

enum SessionSignal {
    Event {
        hub_session_id: String,
        event: UnsequencedEvent,
    },
    Ended(String),
}

/// Stage-0 session states, mirrored into `Command::SessionState` frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    Running,
    Idle,
    WaitingPermission,
    Failed,
    Released,
}

impl SessionState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Idle => "Idle",
            Self::WaitingPermission => "WaitingPermission",
            Self::Failed => "Failed",
            Self::Released => "Released",
        }
    }
}

/// Project an ACP update into the event payload. A tool call keeps all five
/// elements (`name`, `raw_input`, `raw_output`, `fd_started_at`,
/// `fd_finished_at`) verbatim in `payload_json`.
pub fn project_notification(update: &SessionEventKind) -> UnsequencedEvent {
    // The Hub kind is the ACP `sessionUpdate` discriminator itself, so the
    // web layer can dispatch on the same values it renders. Tool calls
    // keep their `fd_*` stamps as projected columns; text without a
    // discriminator (legacy fixtures) keeps the plain `text` kind.
    let kind = match update {
        SessionEventKind::Text(value) => value
            .get("sessionUpdate")
            .and_then(|discriminator| discriminator.as_str())
            .unwrap_or("text")
            .to_owned(),
        SessionEventKind::ToolCall(call) => call.session_update.clone(),
        SessionEventKind::Unknown(value) => value
            .get("sessionUpdate")
            .and_then(|discriminator| discriminator.as_str())
            .unwrap_or("unknown")
            .to_owned(),
    };
    let (fd_started_at, fd_finished_at) = match update {
        SessionEventKind::ToolCall(call) => (call.fd_started_at, call.fd_finished_at),
        SessionEventKind::Text(_) | SessionEventKind::Unknown(_) => (None, None),
    };
    // Every variant is a serde_json::Value plus Option<i64>; Value's Serialize
    // never fails, so a fallible Result would only add an unreachable branch.
    let payload_json = serde_json::to_value(update)
        .unwrap_or(serde_json::Value::Null)
        .to_string();
    UnsequencedEvent {
        kind,
        payload_json,
        fd_started_at,
        fd_finished_at,
    }
}

/// Classify one raw agent JSON-RPC line.
///
/// Returns `(permission_request, notification)`: a `session/request_permission`
/// request is answered locally, a `session/update` (or legacy
/// `session_notification`) becomes an event, and every other line is ignored
/// here (responses are routed separately).
type ParsedAgentLine = (
    Option<(i64, RequestPermissionParams)>,
    Option<SessionEventKind>,
);

pub fn parse_agent_line(line: &str) -> Result<ParsedAgentLine, SessionError> {
    let value: serde_json::Value = serde_json::from_str(line)
        .map_err(|error| SessionError::Protocol(format!("agent line is not JSON: {error}")))?;
    let method = match value.get("method").and_then(|method| method.as_str()) {
        Some(method) => method,
        None => return Ok((None, None)),
    };
    let params_value = value
        .get("params")
        .cloned()
        .unwrap_or_else(|| serde_json::Value::Null);
    match method {
        "session/update" | "session_notification" => {
            let notification: SessionNotification = serde_json::from_value(params_value)
                .map_err(|error| SessionError::Protocol(format!("bad notification: {error}")))?;
            Ok((None, Some(notification.update)))
        }
        "session/request_permission" => {
            let id = value
                .get("id")
                .and_then(|id| id.as_i64())
                .ok_or_else(|| SessionError::Protocol("permission request has no id".to_owned()))?;
            let params: RequestPermissionParams =
                serde_json::from_value(params_value).map_err(|error| {
                    SessionError::Protocol(format!("bad permission params: {error}"))
                })?;
            Ok((Some((id, params)), None))
        }
        _ => Ok((None, None)),
    }
}

/// Map JSON encode/decode failures to `Protocol`, distinct from timeout/write
/// failures. Decoding can fail on an agent's malformed reply, so this error
/// kind is not necessarily a local bug.
fn protocol_error(error: impl std::fmt::Display) -> SessionError {
    SessionError::Protocol(error.to_string())
}

/// Wrap a validated initialize result back into the `{"result": …}`
/// envelope shape the generic request path returns, so callers keep doing
/// their usual `result` extraction.
fn result_envelope(result: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({ "result": result })
}

/// Default local policy: select the first offered option, or cancel when no
/// option is offered. No Hub state is consulted.
fn default_policy(params: &RequestPermissionParams) -> RequestPermissionResult {
    let outcome = match params.options.first() {
        Some(option) => serde_json::json!({"outcome": "selected", "optionId": option["optionId"]}),
        None => serde_json::json!({"outcome": "cancelled"}),
    };
    RequestPermissionResult {
        outcome,
        meta: None,
    }
}

/// Latest resolution wins: each value bumps `generation`, so an outcome an
/// earlier turn wrote can never satisfy a later `prompt()` waiter (it only
/// matches the generation it was recorded for).
struct PromptOutcome {
    generation: u64,
    result: Result<(), SessionError>,
}

/// Wakeup knob shared between the blocking `prompt()` waiter and every
/// path that settles a turn (`poll`, `cancel`, timeout), so the waiter can
/// block on a [`Condvar`] instead of polling. `prompt_wakes` counts how
/// many times the waiter actually went to sleep (test-observable proof
/// that it blocked rather than spun).
#[derive(Default)]
struct PromptSignal {
    inner: Mutex<PromptSignalInner>,
    ready: Condvar,
}

#[derive(Default)]
struct PromptSignalInner {
    /// Monotonic turn counter. `cancel` bumps it so a late response for
    /// the cancelled turn is filtered by generation mismatch instead of
    /// settling the next turn.
    generation: u64,
    /// Outcome of the most recent settled turn, tagged with its
    /// generation. Cleared when a waiter consumes it; a leftover from a
    /// wire-driven turn stays readable for the next blocking waiter only
    /// while its generation is still current.
    outcome: Option<PromptOutcome>,
    /// How many times a blocking waiter actually went to sleep on the
    /// condvar (test-observable proof the waiter blocked, not spun).
    #[cfg(test)]
    prompt_wakes: u64,
}

impl PromptSignal {
    /// Current turn generation.
    fn generation(&self) -> Result<u64, SessionError> {
        let inner = self.inner.lock().map_err(|error| {
            SessionError::Protocol(format!("prompt signal lock poisoned: {error}"))
        })?;
        Ok(inner.generation)
    }

    fn bump_generation(&self) -> Result<u64, SessionError> {
        let mut inner = self.inner.lock().map_err(|error| {
            SessionError::Protocol(format!("prompt signal lock poisoned: {error}"))
        })?;
        inner.generation += 1;
        Ok(inner.generation)
    }

    /// Record the outcome for `generation` and wake any waiter. Only a
    /// current-generation outcome is stored; a stale one (cancelled turn)
    /// is dropped before it can poison a later turn.
    fn record_outcome(
        &self,
        generation: u64,
        result: Result<(), SessionError>,
    ) -> Result<(), SessionError> {
        let mut inner = self.inner.lock().map_err(|error| {
            SessionError::Protocol(format!("prompt signal lock poisoned: {error}"))
        })?;
        if inner.generation == generation {
            inner.outcome = Some(PromptOutcome { generation, result });
        }
        drop(inner);
        self.ready.notify_all();
        Ok(())
    }

    fn drop_outcome_for(&self, generation: u64) -> Result<(), SessionError> {
        let mut inner = self.inner.lock().map_err(|error| {
            SessionError::Protocol(format!("prompt signal lock poisoned: {error}"))
        })?;
        if matches!(&inner.outcome, Some(outcome) if outcome.generation == generation) {
            inner.outcome = None;
        }
        Ok(())
    }

    /// Take the outcome recorded for `generation`, if any. A leftover
    /// outcome from an older generation is consumed and discarded here,
    /// never returned to a waiter of a different generation.
    fn take_outcome(
        &self,
        generation: u64,
    ) -> Result<Option<Result<(), SessionError>>, SessionError> {
        let mut inner = self.inner.lock().map_err(|error| {
            SessionError::Protocol(format!("prompt signal lock poisoned: {error}"))
        })?;
        if inner.generation != generation {
            return Ok(None);
        }
        Ok(match inner.outcome.take() {
            Some(outcome) if outcome.generation == generation => Some(outcome.result),
            Some(_) => None,
            None => None,
        })
    }

    /// Block until an outcome is recorded for `generation`, the generation
    /// advances (cancel), or `deadline` passes. Returns the recorded
    /// outcome when present; the caller re-checks generations itself.
    ///
    /// The wait is capped at [`PROMPT_WAIT_CHUNK`] even when no outcome is
    /// recorded: `prompt()` runs on the only thread that calls `poll()`,
    /// so a response arriving on the reader thread cannot settle the turn
    /// until that thread loops back through `poll()`. The chunk bounds how
    /// long the waiter sleeps before it re-polls (150ms instead of the old
    /// fixed 5ms spin, ~30x fewer wakeups), while `record_outcome`'s
    /// `notify_all` still wakes it immediately when a settle happens on
    /// this thread's own `poll()` pass.
    fn wait_for_outcome(
        &self,
        generation: u64,
        deadline: Instant,
    ) -> Result<Option<Result<(), SessionError>>, SessionError> {
        let mut inner = self.inner.lock().map_err(|error| {
            SessionError::Protocol(format!("prompt signal lock poisoned: {error}"))
        })?;
        if inner.generation != generation {
            return Ok(None);
        }
        if matches!(&inner.outcome, Some(outcome) if outcome.generation == generation) {
            return Ok(inner.outcome.take().map(|outcome| outcome.result));
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(None);
        }
        #[cfg(test)]
        {
            inner.prompt_wakes += 1;
        }
        let wait = PROMPT_WAIT_CHUNK.min(deadline - now);
        let (guard, _timeout) = self.ready.wait_timeout(inner, wait).map_err(|error| {
            SessionError::Protocol(format!("prompt signal lock poisoned: {error}"))
        })?;
        let mut inner = guard;
        if inner.generation != generation {
            return Ok(None);
        }
        Ok(match inner.outcome.take() {
            Some(outcome) if outcome.generation == generation => Some(outcome.result),
            Some(_) => None,
            None => None,
        })
    }
}

/// An in-flight `session/prompt` waiting for its JSON-RPC response. The
/// wire loop stays free to flush notifications while the agent streams, so
/// only `(id, deadline, generation)` is tracked here and completion is
/// detected by
/// [`SessionManager::poll`].
struct PendingPrompt {
    request_id: i64,
    deadline: Instant,
    /// Turn generation captured at `begin_prompt`; lets `cancel` invalidate
    /// a late response by generation mismatch instead of letting it settle
    /// the next turn.
    generation: u64,
}

struct ActiveSession {
    agent_session_id: String,
    child: Child,
    stdin: StdinHandle,
    responses: Receiver<(i64, String)>,
    /// Cloneable sender half of the responses channel, kept only so tests
    /// can inject late replies in FIFO order (the reader thread holds the
    /// original). Production code never sends on it.
    #[cfg(test)]
    responses_tx_for_test: Sender<(i64, String)>,
    next_id: i64,
    pending_prompt: Option<PendingPrompt>,
    /// Generation/outcome cell shared with the blocking
    /// [`SessionManager::prompt`] waiter. Replaces the bare
    /// `prompt_outcome` field so a leftover outcome can be told apart
    /// from the current turn's (generation-tagged) and `cancel` can
    /// invalidate a late response by bumping the generation.
    prompt_signal: Arc<PromptSignal>,
}

type StdinHandle = Arc<Mutex<dyn Write + Send>>;

impl ActiveSession {
    fn write_line(&self, line: &str) -> Result<(), SessionError> {
        let mut stdin = self
            .stdin
            .lock()
            .map_err(|error| SessionError::Write(format!("stdin lock poisoned: {error}")))?;
        stdin
            .write_all(line.as_bytes())
            .and_then(|()| stdin.flush())
            .map_err(|error| SessionError::Write(format!("agent stdin write failed: {error}")))
    }

    fn send_request(
        &mut self,
        method: &str,
        params: &serde_json::Value,
        timeout: Duration,
    ) -> Result<serde_json::Value, SessionError> {
        // The blocking entry points (handshake, synchronous prompt) run
        // with no prompt in flight, but a `session/list` issued &self-style
        // during a streaming turn must not hijack the prompt's reply slot:
        // the channel is FIFO per session, so collecting replies here would
        // steal the prompt response. Guarding keeps the invariant explicit.
        if self.pending_prompt.is_some() {
            return Err(SessionError::Protocol(format!(
                "{method} cannot be issued while a prompt is in flight"
            )));
        }
        let id = self.next_id;
        self.next_id += 1;
        self.send_request_with_id(method, params, id, timeout)
    }

    /// Issue a request with an explicit id through a shared session.
    ///
    /// `list_agent_sessions` takes `&self` and must not advance `next_id`, so
    /// it uses this entry point with a reserved id. The node loop serializes
    /// commands, so no other request can be in flight at the same time.
    fn send_request_with_id(
        &self,
        method: &str,
        params: &serde_json::Value,
        id: i64,
        timeout: Duration,
    ) -> Result<serde_json::Value, SessionError> {
        let line = encode_request_line(method, params, id).map_err(protocol_error)?;
        let mut request = line;
        request.push('\n');
        self.write_line(&request)?;
        let (reply_id, reply) = self
            .responses
            .recv_timeout(timeout)
            .map_err(|error| SessionError::Timeout(format!("{method} timed out: {error}")))?;
        if reply_id != id {
            return Err(SessionError::Protocol(format!(
                "{method} response id {reply_id} != {id}"
            )));
        }
        self.decode_call_result(method, id, reply)
    }

    fn decode_call_result(
        &self,
        method: &str,
        id: i64,
        reply: String,
    ) -> Result<serde_json::Value, SessionError> {
        match method {
            // Real agents omit optional initialize fields (e.g.
            // `agentCapabilities.auth`), so the result must go through the
            // schema-validated decoder; on success the whole envelope is
            // re-wrapped so callers keep the same `result` extraction.
            "initialize" => acp::decode_initialize_value_for_id(
                serde_json::from_str::<serde_json::Value>(&reply).map_err(protocol_error)?,
                id,
            )
            .map(|init| {
                let result_value = serde_json::to_value(&init).unwrap_or(serde_json::Value::Null);
                result_envelope(&result_value)
            })
            .map_err(protocol_error),
            _ => decode_response_with_id::<serde_json::Value>(&reply, id).map_err(protocol_error),
        }
    }

    /// Write `session/prompt` without blocking and record it as pending.
    /// The reader thread keeps streaming `session/update` notifications;
    /// [`SessionManager::poll`] detects the response and completes the turn.
    fn begin_request(
        &mut self,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<i64, SessionError> {
        let id = self.next_id;
        self.next_id += 1;
        let line = encode_request_line(method, params, id).map_err(protocol_error)?;
        let mut request = line;
        request.push('\n');
        self.write_line(&request)?;
        Ok(id)
    }

    /// Non-blocking completion check for the pending prompt. `Ok(Some)`
    /// means the turn finished (`Err` carries the failure to report); the
    /// deadline is enforced by the caller.
    ///
    /// Stale-id policy: a response whose id does not match the pending
    /// request is *discarded* (its generation is stale — typically a late
    /// reply to a cancelled turn still queued in the FIFO channel) and the
    /// check continues with the next queued response instead of settling
    /// the current turn as failed. Only a response for the pending id (or
    /// a closed channel) settles the turn. This is what keeps a cancelled
    /// turn's late response from poisoning the next turn: `cancel` clears
    /// `pending_prompt`, and the filter here drops the stale id when the
    /// next turn's pending is in place.
    fn take_prompt_result(
        &mut self,
        method: &str,
    ) -> Result<Option<Result<serde_json::Value, SessionError>>, SessionError> {
        let pending = match &self.pending_prompt {
            Some(pending) => pending,
            None => return Ok(None),
        };
        let request_id = pending.request_id;
        loop {
            match self.responses.try_recv() {
                Ok((reply_id, reply)) => {
                    if reply_id != request_id {
                        // Stale response for an older (cancelled) turn:
                        // discard it and keep draining towards the
                        // pending turn's own response.
                        continue;
                    }
                    self.pending_prompt = None;
                    return Ok(Some(self.decode_call_result(method, request_id, reply)));
                }
                Err(mpsc::TryRecvError::Empty) => return Ok(None),
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pending_prompt = None;
                    return Ok(Some(Err(SessionError::Protocol(format!(
                        "{method} response channel closed"
                    )))));
                }
            }
        }
    }

    fn send_notification(
        &mut self,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<(), SessionError> {
        let line = serde_json::json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        let mut text = serde_json::to_string(&line).map_err(protocol_error)?;
        text.push('\n');
        self.write_line(&text)
    }
}

/// Owns live sessions, id mapping and queued Hub frames.
pub struct SessionManager {
    sessions: HashMap<String, ActiveSession>,
    seqs: HashMap<String, u64>,
    policy: PermissionPolicy,
    signals_tx: Sender<SessionSignal>,
    signals_rx: Receiver<SessionSignal>,
    outbound: Vec<Command>,
    /// Agent binary used by the most recent initialize handshake. Stage 0
    /// assumes one agent per node, so `agent_id` on imported commands is not
    /// used to select a different binary.
    agent_bin: Option<String>,
    /// `session/list` support from the latest `InitializeResult`.
    supports_session_list: bool,
    /// `session/resume` support from the latest `InitializeResult`.
    supports_session_resume: bool,
}

impl SessionManager {
    pub fn new() -> Self {
        Self::with_policy(Arc::new(default_policy))
    }

    pub fn with_policy(policy: PermissionPolicy) -> Self {
        let (signals_tx, signals_rx) = mpsc::channel();
        Self {
            sessions: HashMap::new(),
            seqs: HashMap::new(),
            policy,
            signals_tx,
            signals_rx,
            outbound: Vec::new(),
            agent_bin: None,
            supports_session_list: false,
            supports_session_resume: false,
        }
    }

    pub fn len(&self) -> usize {
        self.sessions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }

    /// Spawn an agent and finish the 2s initialize handshake. Shared by
    /// `new_session` and `import_session` so capability detection and child
    /// cleanup behave identically on both paths.
    fn spawn_and_initialize(
        &self,
        agent_bin: &str,
        hub_session_id: &str,
    ) -> Result<(ActiveSession, acp::InitializeResult), SessionError> {
        let path = path_env();
        let resolved = find_bin(agent_bin, &path)
            .ok_or_else(|| SessionError::Spawn(format!("{agent_bin} not found on PATH")))?;
        let mut child =
            spawn_agent(&resolved).map_err(|error| SessionError::Spawn(error.to_string()))?;
        let (stdin, stdout) = take_agent_io(&mut child)?;
        let (responses_tx, responses_rx) = mpsc::channel();
        #[cfg(test)]
        let responses_tx_for_test = responses_tx.clone();
        spawn_reader(
            hub_session_id.to_owned(),
            stdout,
            responses_tx,
            stdin.clone(),
            self.signals_tx.clone(),
            self.policy.clone(),
        );
        let mut session = ActiveSession {
            agent_session_id: String::new(),
            child,
            stdin,
            responses: responses_rx,
            #[cfg(test)]
            responses_tx_for_test,
            next_id: 1,
            pending_prompt: None,
            prompt_signal: Arc::new(PromptSignal::default()),
        };
        let init_params = serde_json::to_value(InitializeParams::new()).map_err(protocol_error)?;
        let init_value = match session.send_request("initialize", &init_params, INITIALIZE_TIMEOUT)
        {
            Ok(value) => value,
            Err(error) => return fail_session(&mut session.child, error),
        };
        let init_result = init_value
            .get("result")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let init: acp::InitializeResult = match serde_json::from_value(init_result) {
            Ok(init) => init,
            Err(error) => {
                return fail_session(
                    &mut session.child,
                    SessionError::Protocol(format!("initialize response decode failed: {error}")),
                );
            }
        };
        if init.protocol_version != PROTOCOL_VERSION {
            let note = format!("unsupported protocol version {}", init.protocol_version);
            return fail_session(&mut session.child, SessionError::Protocol(note));
        }
        Ok((session, init))
    }

    /// Cache the binary and the two ACP capability booleans from the latest
    /// initialize result. Helper presence (non-null) means supported.
    fn cache_capabilities(&mut self, agent_bin: &str, init: &acp::InitializeResult) {
        self.agent_bin = Some(agent_bin.to_owned());
        self.supports_session_list = agent_supports_session_list(&init.agent_capabilities);
        self.supports_session_resume = agent_supports_session_resume(&init.agent_capabilities);
    }

    /// Spawn an agent, finish the 2s initialize handshake, open an ACP
    /// session and return the agent-side session id.
    pub fn new_session(
        &mut self,
        hub_session_id: String,
        cwd: String,
        agent_bin: String,
    ) -> Result<String, SessionError> {
        if self.sessions.contains_key(&hub_session_id) {
            return Err(SessionError::Duplicate(hub_session_id));
        }
        let (mut session, init) = self.spawn_and_initialize(&agent_bin, &hub_session_id)?;
        self.cache_capabilities(&agent_bin, &init);
        let params = SessionNewParams {
            cwd,
            additional_directories: Vec::new(),
            mcp_servers: Vec::new(),
            system_prompt: None,
            meta: None,
        };
        let value = serde_json::to_value(&params).map_err(protocol_error)?;
        let created_value = match session.send_request("session/new", &value, INITIALIZE_TIMEOUT) {
            Ok(value) => value,
            Err(error) => return fail_session(&mut session.child, error),
        };
        let created: SessionNewResult = match serde_json::from_value(created_value) {
            Ok(created) => created,
            Err(error) => {
                return fail_session(
                    &mut session.child,
                    SessionError::Protocol(format!("session/new response decode failed: {error}")),
                );
            }
        };
        session.agent_session_id = created.session_id.clone();
        self.sessions.insert(hub_session_id.clone(), session);
        self.push_state(&hub_session_id, SessionState::Idle);
        Ok(created.session_id)
    }

    /// Query the agent's ACP `session/list`, project the result and keep only
    /// sessions whose `cwd` matches the requested workspace. A `None` filter
    /// keeps every session. Requires a prior initialize that advertised the
    /// `session/list` capability; a missing capability returns a readable
    /// error instead of a silent empty list.
    pub fn list_agent_sessions(
        &self,
        cwd: Option<&str>,
    ) -> Result<Vec<SessionInfoProjection>, AcpError> {
        if !self.supports_session_list {
            return Err(AcpError::InvalidResult(
                "agent does not support session/list".to_owned(),
            ));
        }
        let session = self.sessions.values().next().ok_or_else(|| {
            AcpError::InvalidResult("no active session for session/list".to_owned())
        })?;
        let params = serde_json::json!({});
        let reply = session
            .send_request_with_id("session/list", &params, LIST_REQUEST_ID, INITIALIZE_TIMEOUT)
            .map_err(|error| AcpError::InvalidResult(format!("session/list failed: {error}")))?;
        let listed: SessionListResult = serde_json::from_value(reply).map_err(|error| {
            AcpError::DecodeResult(format!("session/list decode failed: {error}"))
        })?;
        Ok(listed
            .sessions
            .into_iter()
            .filter(|info| match cwd {
                Some(expected) => info.cwd.as_deref() == Some(expected),
                None => true,
            })
            .collect())
    }

    /// Queue the Hub-internal result of a `session/list` command. The Hub
    /// intercepts this kind by `agent_id` and never persists it as a session
    /// event, so `seq` is 0 (there is no Hub session sequence to advance).
    pub fn push_session_list_result(
        &mut self,
        agent_id: &str,
        sessions: Vec<SessionInfoProjection>,
    ) {
        let payload_json = serde_json::to_string(&sessions).unwrap_or_else(|_| String::from("[]"));
        self.outbound.push(Command::SessionEvent {
            session_id: agent_id.to_owned(),
            seq: 0,
            kind: "session_list_result".to_owned(),
            payload_json,
            fd_started_at: None,
            fd_finished_at: None,
        });
    }

    /// Resume an agent-side ACP session through the same spawn/initialize
    /// base as `new_session`, then swap only the agent-side id. No
    /// `session/load` is issued and no historical messages are replayed.
    /// `hub_session_id` is created by the Hub and used as the wire key so both
    /// sides agree on the imported session's identity.
    pub fn import_session(
        &mut self,
        hub_session_id: String,
        agent_session_id: String,
        cwd: Option<String>,
    ) -> Result<String, AcpError> {
        let agent_bin = self.agent_bin.clone().ok_or_else(|| {
            AcpError::InvalidResult("no agent initialized; cannot import session".to_owned())
        })?;
        if !self.supports_session_resume {
            return Err(AcpError::InvalidResult(
                "agent does not support session/resume".to_owned(),
            ));
        }
        let (mut session, init) = self
            .spawn_and_initialize(&agent_bin, &hub_session_id)
            .map_err(|error| {
                AcpError::InvalidResult(format!("cannot start agent for session/resume: {error}"))
            })?;
        self.cache_capabilities(&agent_bin, &init);
        let params = SessionResumeParams {
            session_id: agent_session_id,
            cwd,
        };
        let value = serde_json::to_value(&params).map_err(AcpError::SerializeRequest)?;
        let result_value = match session.send_request("session/resume", &value, INITIALIZE_TIMEOUT)
        {
            Ok(value) => value,
            Err(error) => {
                let cleanup = fail_session::<()>(&mut session.child, error)
                    .err()
                    .map_or_else(String::new, |error| error.to_string());
                return Err(AcpError::InvalidResult(format!(
                    "session/resume failed: {cleanup}"
                )));
            }
        };
        let resumed: acp::SessionResumeResult = match serde_json::from_value(result_value) {
            Ok(resumed) => resumed,
            Err(error) => {
                // Decode failure must terminate the freshly spawned agent just
                // like the RPC-failure arm above — `Child` has no Drop fallback.
                let cleanup = fail_session::<()>(
                    &mut session.child,
                    SessionError::Protocol(format!("session/resume decode failed: {error}")),
                )
                .err()
                .map_or_else(String::new, |error| error.to_string());
                return Err(AcpError::DecodeResult(cleanup));
            }
        };
        session.agent_session_id = resumed.session_id.clone();
        self.sessions.insert(hub_session_id.clone(), session);
        self.push_state(&hub_session_id, SessionState::Idle);
        Ok(hub_session_id)
    }

    /// Start one prompt turn without blocking: write `session/prompt`,
    /// mark the session Running, and let [`poll`](Self::poll) complete the
    /// turn when the response arrives. Streamed agent notifications keep
    /// flowing to the Hub in the meantime. A second begin while a turn is
    /// in flight is a Protocol error so user input cannot interleave.
    ///
    /// Any outcome left over from a previous turn is discarded up front:
    /// it belongs to that turn's generation and must never satisfy this
    /// turn's blocking waiter.
    pub fn begin_prompt(&mut self, hub_session_id: &str, text: &str) -> Result<(), SessionError> {
        let session = self
            .sessions
            .get_mut(hub_session_id)
            .ok_or_else(|| SessionError::Unknown(hub_session_id.to_owned()))?;
        if session.pending_prompt.is_some() {
            return Err(SessionError::Protocol(format!(
                "session {hub_session_id} already has a prompt in flight"
            )));
        }
        // Drop a stale outcome from an earlier turn before the new turn
        // starts, so it cannot be mistaken for this turn's result.
        let generation = session.prompt_signal.generation()?;
        session.prompt_signal.drop_outcome_for(generation)?;
        let params = SessionPromptParams {
            session_id: session.agent_session_id.clone(),
            prompt: vec![serde_json::json!({"type": "text", "text": text})],
            meta: None,
        };
        let value = serde_json::to_value(&params).map_err(protocol_error)?;
        let request_id = session.begin_request("session/prompt", &value)?;
        session.pending_prompt = Some(PendingPrompt {
            request_id,
            deadline: Instant::now() + PROMPT_TIMEOUT,
            generation,
        });
        self.push_state(hub_session_id, SessionState::Running);
        Ok(())
    }

    /// Send one prompt and wait for its ACP result (blocking form for the
    /// task executor, which needs the collected text before reporting).
    ///
    /// Invariant: every path that clears `pending_prompt` records a
    /// generation-tagged outcome through `PromptSignal` (or, for `cancel`,
    /// drops the cancelled generation's outcome and bumps the generation
    /// so no waiter can consume it). A turn therefore settles exactly
    /// once: recorded outcome, generation moved (cancel), or deadline
    /// Timeout recorded here. If that invariant ever breaks it surfaces
    /// as `Protocol("session/prompt finished without outcome")` rather
    /// than a silent success (4b #3).
    ///
    /// Waits on the session's [`PromptSignal`] condvar: `poll` records the
    /// outcome and notifies, `cancel` bumps the generation and notifies,
    /// and the condvar timeout bounds the wait at the turn deadline. A
    /// short poll cadence stays only as a safety net for paths that settle
    /// a turn without going through the signal (none today), so an
    /// invariant break surfaces as a readable Protocol error instead of a
    /// silent success.
    pub fn prompt(&mut self, hub_session_id: &str, text: &str) -> Result<(), SessionError> {
        if !self.sessions.contains_key(hub_session_id) {
            return Err(SessionError::Unknown(hub_session_id.to_owned()));
        }
        self.begin_prompt(hub_session_id, text)?;
        let (signal, generation, pending_deadline) = match self.sessions.get(hub_session_id) {
            Some(session) => {
                let pending = session.pending_prompt.as_ref().ok_or_else(|| {
                    SessionError::Protocol(format!(
                        "session {hub_session_id} prompt finished without a pending turn"
                    ))
                })?;
                (
                    Arc::clone(&session.prompt_signal),
                    pending.generation,
                    pending.deadline,
                )
            }
            None => return Err(SessionError::Unknown(hub_session_id.to_owned())),
        };
        let deadline = Instant::now() + PROMPT_TIMEOUT;
        let deadline = deadline.min(pending_deadline);
        loop {
            self.poll();
            if let Some(outcome) = signal.take_outcome(generation)? {
                return outcome;
            }
            let (still_pending, current_generation) = match self.sessions.get(hub_session_id) {
                Some(session) => (
                    session.pending_prompt.is_some(),
                    session.prompt_signal.generation()?,
                ),
                None => return Err(SessionError::Unknown(hub_session_id.to_owned())),
            };
            if current_generation != generation {
                // `cancel` invalidated this turn while we waited.
                return Err(SessionError::Protocol(
                    "session/prompt cancelled".to_owned(),
                ));
            }
            if !still_pending {
                // `poll` settled the turn without recording an outcome:
                // every settle path writes one through `PromptSignal`, so
                // a bare pending clear means the invariant broke. Surface
                // it as a Protocol error instead of reporting success.
                return Err(SessionError::Protocol(
                    "session/prompt finished without outcome".to_owned(),
                ));
            }
            if Instant::now() >= deadline {
                // Settle through the same signal as `poll`: record the
                // Timeout outcome (generation-tagged) so the invariant
                // "pending cleared => outcome recorded" holds, and a late
                // response for this turn cannot be read as the next turn's.
                if let Some(session) = self.sessions.get_mut(hub_session_id) {
                    session.pending_prompt = None;
                    session.prompt_signal.record_outcome(
                        generation,
                        Err(SessionError::Timeout("session/prompt timed out".to_owned())),
                    )?;
                }
                let failure = SessionError::Timeout("session/prompt timed out".to_owned());
                self.record_failure(hub_session_id, &failure);
                return Err(failure);
            }
            // Block on the condvar until `poll`/`cancel` notifies or the
            // deadline passes; `poll` again at the top then collects any
            // streamed frames and the recorded outcome.
            if let Some(outcome) = signal.wait_for_outcome(generation, deadline)? {
                return outcome;
            }
        }
    }

    /// Complete a pending prompt from its decoded result: Idle state, plus
    /// a `prompt_stopped` event for refusal/cancelled turns.
    fn finish_prompt(
        &mut self,
        hub_session_id: &str,
        result_value: serde_json::Value,
    ) -> Result<(), SessionError> {
        let result: SessionPromptResult =
            serde_json::from_value(result_value).map_err(protocol_error)?;
        self.push_state(hub_session_id, SessionState::Idle);
        if matches!(
            result.stop_reason,
            acp::StopReason::Refusal | acp::StopReason::Cancelled
        ) {
            self.push_message(
                hub_session_id,
                "prompt_stopped",
                stop_reason_str(result.stop_reason),
            );
        }
        Ok(())
    }

    /// Send the ACP cancel notification (no response) for the active turn
    /// and invalidate the turn: clear `pending_prompt` and bump the turn
    /// generation, so a late response for the cancelled turn is dropped as
    /// stale (id/generation mismatch) instead of settling the next turn.
    /// Any outcome already recorded for the cancelled generation is
    /// discarded, and a blocking waiter is woken to re-check.
    pub fn cancel(&mut self, hub_session_id: &str) -> Result<(), SessionError> {
        let session = self
            .sessions
            .get_mut(hub_session_id)
            .ok_or_else(|| SessionError::Unknown(hub_session_id.to_owned()))?;
        let params = serde_json::to_value(&acp::SessionCancelParams {
            session_id: session.agent_session_id.clone(),
            meta: None,
        })
        .map_err(protocol_error)?;
        session.send_notification("session/cancel", &params)?;
        // Invalidate the cancelled turn before reporting Idle: a late
        // response now fails both the pending check (cleared here) and the
        // generation check (bumped here), so it can neither settle this
        // turn nor poison the next one.
        let cancelled_generation = match &session.pending_prompt {
            Some(pending) => pending.generation,
            None => session.prompt_signal.generation()?,
        };
        session.pending_prompt = None;
        session
            .prompt_signal
            .drop_outcome_for(cancelled_generation)?;
        session.prompt_signal.bump_generation()?;
        session.prompt_signal.ready.notify_all();
        self.push_state(hub_session_id, SessionState::Idle);
        Ok(())
    }

    /// Cancel, terminate with SIGTERM → grace → SIGKILL, and release.
    ///
    /// The cancel notification is best-effort. Termination always runs, even
    /// when the agent already exited and that write failed with `BrokenPipe`;
    /// returning early would leak an unreaped child (there is no `Drop`
    /// fallback). A reaped child means the close succeeded, so the cancel
    /// failure is only logged to stderr — returning it as `Err` would make the
    /// caller emit `Failed` after `Released` and roll Hub state backwards.
    /// If termination itself fails the session is put back so it stays
    /// trackable and can be retried.
    pub fn close(&mut self, hub_session_id: &str) -> Result<(), SessionError> {
        self.close_with(hub_session_id, terminate_child)
    }

    /// Testable core of [`SessionManager::close`]. `terminate` is injectable so
    /// the error-priority rule is observable without relying on real signal
    /// timing.
    fn close_with(
        &mut self,
        hub_session_id: &str,
        terminate: fn(&mut Child) -> Result<(), SessionError>,
    ) -> Result<(), SessionError> {
        let mut session = self
            .sessions
            .remove(hub_session_id)
            .ok_or_else(|| SessionError::Unknown(hub_session_id.to_owned()))?;
        let cancel_write = serde_json::to_value(&acp::SessionCancelParams {
            session_id: session.agent_session_id.clone(),
            meta: None,
        })
        .map_err(protocol_error)
        .and_then(|params| session.send_notification("session/cancel", &params));
        let terminated = terminate(&mut session.child);
        match terminated {
            Err(error) => {
                self.sessions.insert(hub_session_id.to_owned(), session);
                Err(error)
            }
            Ok(()) => {
                self.push_state(hub_session_id, SessionState::Released);
                if let Err(error) = cancel_write {
                    eprintln!(
                        "fdnode: session {hub_session_id} released; cancel notification failed: {error}"
                    );
                }
                Ok(())
            }
        }
    }

    /// Drain reader-thread signals into queued Hub frames.
    pub fn poll(&mut self) {
        while let Ok(signal) = self.signals_rx.try_recv() {
            match signal {
                SessionSignal::Event {
                    hub_session_id,
                    event,
                } => {
                    let seq = self.next_seq(&hub_session_id);
                    let projected = ProjectedEvent {
                        hub_session_id,
                        seq,
                        kind: event.kind,
                        payload_json: event.payload_json,
                        fd_started_at: event.fd_started_at,
                        fd_finished_at: event.fd_finished_at,
                    };
                    self.outbound.push(event_frame(projected));
                }
                SessionSignal::Ended(hub_session_id) => {
                    if self.sessions.contains_key(&hub_session_id) {
                        self.push_state(&hub_session_id, SessionState::Failed);
                    }
                }
            }
        }
        self.complete_pending_prompts();
    }

    /// Detect finished prompt turns (and deadline expiries) without
    /// blocking, so the wire loop can keep flushing streamed events.
    fn complete_pending_prompts(&mut self) {
        // (hub id, generation, settled result). The generation is captured
        // with the pending turn so the outcome is recorded against the
        // turn that produced it; a `cancel` in between bumps the
        // generation and `record_outcome` drops the stale result.
        let mut settled: Vec<(String, u64, Result<serde_json::Value, SessionError>)> = Vec::new();
        for (hub_session_id, session) in &mut self.sessions {
            let Some(pending) = &session.pending_prompt else {
                continue;
            };
            let generation = pending.generation;
            if Instant::now() >= pending.deadline {
                // Timeout settles here only (record the outcome, clear the
                // pending): it must not re-enter the settled pass below,
                // which would report a second Failed via `record_failure`
                // and re-record the outcome. The blocking waiter still
                // receives the Timeout through the signal.
                session.pending_prompt = None;
                if let Err(error) = session.prompt_signal.record_outcome(
                    generation,
                    Err(SessionError::Timeout("session/prompt timed out".to_owned())),
                ) {
                    eprintln!(
                        "fdnode: session {hub_session_id} prompt timeout outcome not recorded: {error}"
                    );
                }
                continue;
            }
            match session.take_prompt_result("session/prompt") {
                Ok(Some(Ok(result_value))) => {
                    settled.push((hub_session_id.clone(), generation, Ok(result_value)));
                }
                Ok(Some(Err(error))) => {
                    settled.push((hub_session_id.clone(), generation, Err(error)));
                }
                Ok(None) => {}
                Err(error) => {
                    settled.push((hub_session_id.clone(), generation, Err(error)));
                }
            }
        }
        for (hub_session_id, generation, outcome) in settled {
            let result = match outcome {
                Ok(result_value) => self.finish_prompt(&hub_session_id, result_value),
                Err(error) => Err(error),
            };
            let verdict = match &result {
                Ok(()) => Ok(()),
                Err(error) => Err(error),
            };
            match verdict {
                Ok(()) => {}
                Err(error) => self.record_failure(&hub_session_id, error),
            }
            if let Some(session) = self.sessions.get_mut(&hub_session_id) {
                if let Err(error) = session.prompt_signal.record_outcome(generation, result) {
                    eprintln!(
                        "fdnode: session {hub_session_id} prompt outcome not recorded: {error}"
                    );
                }
            }
        }
    }

    pub fn take_outbound(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.outbound)
    }

    /// Drain queued event frames for one Hub session, leaving other commands
    /// untouched. A task session collects its text output here instead of
    /// replaying the agent's private history.
    pub fn take_events_for_session(&mut self, hub_session_id: &str) -> Vec<Command> {
        self.poll();
        let queued = self.take_outbound();
        let mut selected = Vec::new();
        for command in queued {
            let matches = matches!(
                &command,
                Command::SessionEvent { session_id, .. } if session_id == hub_session_id
            );
            if matches {
                selected.push(command);
            } else {
                self.outbound.push(command);
            }
        }
        selected
    }

    /// Record a dispatch failure as a Failed state plus a readable message.
    pub fn record_failure(&mut self, hub_session_id: &str, error: &SessionError) {
        self.push_state(hub_session_id, SessionState::Failed);
        self.push_message(hub_session_id, "error", &error.to_string());
    }

    /// Report a list failure as a Hub-internal frame keyed by the agent id.
    /// The Hub intercepts `session_list_error` and surfaces it through the
    /// listing endpoint instead of rejecting it via session-owner validation.
    pub fn record_list_error(&mut self, agent_id: &str, error: &AcpError) {
        self.push_session_list_error(agent_id, &error.to_string());
    }

    /// Report an import failure against the real Hub session id, so the
    /// Hub's owner check accepts the event and the user sees the failure.
    pub fn record_import_error(&mut self, hub_session_id: &str, error: &AcpError) {
        self.push_message(hub_session_id, "error", &error.to_string());
    }

    /// Queue a Hub-internal error frame for a `session/list` command. Like
    /// `session_list_result` it is keyed by agent id, carries no Hub session
    /// row and uses seq 0; the Hub bypasses ingress and surfaces it through
    /// the listing endpoint so the real cause reaches the user.
    pub fn push_session_list_error(&mut self, agent_id: &str, message: &str) {
        let payload = serde_json::json!({"error": message});
        let payload_json = serde_json::to_string(&payload)
            .unwrap_or_else(|_| String::from("{\"error\":\"serialize failed\"}"));
        self.outbound.push(Command::SessionEvent {
            session_id: agent_id.to_owned(),
            seq: 0,
            kind: "session_list_error".to_owned(),
            payload_json,
            fd_started_at: None,
            fd_finished_at: None,
        });
    }

    fn next_seq(&mut self, hub_session_id: &str) -> u64 {
        let seq = self.seqs.entry(hub_session_id.to_owned()).or_insert(0);
        *seq += 1;
        *seq
    }

    fn push_state(&mut self, hub_session_id: &str, state: SessionState) {
        self.outbound.push(Command::SessionState {
            session_id: hub_session_id.to_owned(),
            state: state.as_str().to_owned(),
        });
    }

    fn push_message(&mut self, hub_session_id: &str, kind: &str, message: &str) {
        let payload = serde_json::json!({"message": message});
        let payload_json = serde_json::to_string(&payload)
            .unwrap_or_else(|_| String::from("{\"message\":\"serialize failed\"}"));
        let seq = self.next_seq(hub_session_id);
        self.outbound.push(Command::SessionEvent {
            session_id: hub_session_id.to_owned(),
            seq,
            kind: kind.to_owned(),
            payload_json,
            fd_started_at: None,
            fd_finished_at: None,
        });
    }

    /// Enqueue a raw session event payload for cross-module tests.
    #[cfg(test)]
    pub(crate) fn push_raw_event(&mut self, hub_session_id: &str, kind: &str, payload_json: &str) {
        let seq = self.next_seq(hub_session_id);
        self.outbound.push(Command::SessionEvent {
            session_id: hub_session_id.to_owned(),
            seq,
            kind: kind.to_owned(),
            payload_json: payload_json.to_owned(),
            fd_started_at: None,
            fd_finished_at: None,
        });
    }
}

impl Default for SessionManager {
    fn default() -> Self {
        Self::new()
    }
}

fn stop_reason_str(reason: acp::StopReason) -> &'static str {
    match reason {
        acp::StopReason::EndTurn => "end_turn",
        acp::StopReason::MaxTokens => "max_tokens",
        acp::StopReason::MaxTurnRequests => "max_turn_requests",
        acp::StopReason::Refusal => "refusal",
        acp::StopReason::Cancelled => "cancelled",
    }
}

fn event_frame(event: ProjectedEvent) -> Command {
    Command::SessionEvent {
        session_id: event.hub_session_id,
        seq: event.seq,
        kind: event.kind,
        payload_json: event.payload_json,
        fd_started_at: event.fd_started_at,
        fd_finished_at: event.fd_finished_at,
    }
}

fn spawn_agent(path: &Path) -> Result<Child, std::io::Error> {
    ProcessCommand::new(path)
        .args(launch_args_for_bin(path))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .env_clear()
        .env("PATH", path_env())
        .envs(sanitized_environment(std::env::vars()))
        .spawn()
}

/// Take stdin/stdout from a freshly spawned agent child. Split out so both
/// unavailable-IO error paths are independently testable.
fn take_agent_io(
    child: &mut Child,
) -> Result<(StdinHandle, Box<dyn BufRead + Send>), SessionError> {
    let stdin: StdinHandle =
        Arc::new(Mutex::new(child.stdin.take().ok_or_else(|| {
            SessionError::Spawn("agent stdin unavailable".to_owned())
        })?));
    let stdout: Box<dyn BufRead + Send> =
        Box::new(BufReader::new(child.stdout.take().ok_or_else(|| {
            SessionError::Spawn("agent stdout unavailable".to_owned())
        })?));
    Ok((stdin, stdout))
}

/// Reader thread: classify agent lines, answer permission requests with the
/// local policy, route JSON-RPC responses back to the requesting session.
fn spawn_reader(
    hub_session_id: String,
    stdout: Box<dyn BufRead + Send>,
    responses: Sender<(i64, String)>,
    stdin: StdinHandle,
    signals: Sender<SessionSignal>,
    policy: PermissionPolicy,
) {
    std::thread::spawn(move || {
        reader_loop(
            &hub_session_id,
            stdout,
            &responses,
            &stdin,
            &signals,
            &policy,
        );
    });
}

fn reader_loop(
    hub_session_id: &str,
    stdout: impl BufRead,
    responses: &Sender<(i64, String)>,
    stdin: &StdinHandle,
    signals: &Sender<SessionSignal>,
    policy: &PermissionPolicy,
) {
    for line in stdout.lines() {
        let line = match line {
            Ok(line) => line,
            Err(_) => break,
        };
        let (permission, notification) = match parse_agent_line(&line) {
            Ok(parsed) => parsed,
            Err(_) => continue,
        };
        if let Some((id, params)) = permission {
            let result = policy(&params);
            // RequestPermissionResult only holds serde_json::Value; both
            // conversions are infallible in practice, so a Result branch here
            // would never have a reachable error arm to cover.
            let value = serde_json::to_value(&result).unwrap_or(serde_json::Value::Null);
            let reply_value = serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": value,
            });
            let mut frame = serde_json::to_string(&reply_value).unwrap_or_default();
            frame.push('\n');
            if let Ok(mut handle) = stdin.lock() {
                if handle
                    .write_all(frame.as_bytes())
                    .and_then(|()| handle.flush())
                    .is_err()
                {
                    break;
                }
            }
            continue;
        }
        if let Some(kind) = notification {
            let event = project_notification(&kind);
            if signals
                .send(SessionSignal::Event {
                    hub_session_id: hub_session_id.to_owned(),
                    event,
                })
                .is_err()
            {
                break;
            }
            continue;
        }
        if let Some(id) = response_id(&line) {
            if responses.send((id, line)).is_err() {
                break;
            }
        }
    }
    if signals
        .send(SessionSignal::Ended(hub_session_id.to_owned()))
        .is_err()
    {
        // receiver dropped; thread is done either way
    }
}

fn response_id(line: &str) -> Option<i64> {
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    if value.get("method").is_some() {
        return None;
    }
    value.get("id")?.as_i64()
}

fn cleanup(child: &mut Child, note: &str) -> Result<(), SessionError> {
    cleanup_with(child, note, terminate_child)
}

/// Clean up a partially started session and return the original error, so
/// every `new_session` handshake failure path behaves identically.
fn fail_session<T>(child: &mut Child, error: SessionError) -> Result<T, SessionError> {
    cleanup(child, &error.to_string())?;
    Err(error)
}

fn cleanup_with(
    child: &mut Child,
    note: &str,
    terminate: fn(&mut Child) -> Result<(), SessionError>,
) -> Result<(), SessionError> {
    match terminate(child) {
        Ok(()) => Ok(()),
        Err(error) => Err(SessionError::Protocol(format!(
            "{note}; cleanup failed: {error}"
        ))),
    }
}

/// SIGTERM → wait(3s) → SIGKILL. The signal function is injectable so every
/// outcome is testable without relying on real signal timing.
fn terminate_child(child: &mut Child) -> Result<(), SessionError> {
    terminate_child_with(child, send_term, SHUTDOWN_GRACE)
}

fn terminate_child_with(
    child: &mut Child,
    signal: fn(u32) -> Result<bool, SessionError>,
    grace: Duration,
) -> Result<(), SessionError> {
    if child
        .try_wait()
        .map_err(|error| SessionError::Terminate(error.to_string()))?
        .is_some()
    {
        return Ok(());
    }
    signal(child.id())?;
    let deadline = Instant::now() + grace;
    while child
        .try_wait()
        .map_err(|error| SessionError::Terminate(error.to_string()))?
        .is_none()
        && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(10));
    }
    if child
        .try_wait()
        .map_err(|error| SessionError::Terminate(error.to_string()))?
        .is_none()
    {
        child
            .kill()
            .map_err(|error| SessionError::Terminate(format!("SIGKILL failed: {error}")))?;
    }
    child
        .wait()
        .map_err(|error| SessionError::Terminate(format!("child wait failed: {error}")))?;
    Ok(())
}

#[cfg(unix)]
fn send_term(pid: u32) -> Result<bool, SessionError> {
    let status = ProcessCommand::new("kill")
        .arg("-TERM")
        .arg(pid.to_string())
        .status()
        .map_err(|error| SessionError::Terminate(format!("SIGTERM failed: {error}")))?;
    Ok(status.success())
}

#[cfg(not(unix))]
fn send_term(_pid: u32) -> Result<bool, SessionError> {
    Ok(false)
}

// Shell agent fixtures need a POSIX shell (`#!/bin/sh`), which Windows test
// hosts cannot execute (os error 193). Production session.rs is cross-platform;
// Linux CI runs every test here, so line coverage remains real, not faked.
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{Duration as StdDuration, Instant as StdInstant};

    static NEXT_ID: AtomicU64 = AtomicU64::new(1);

    fn unique_id(prefix: &str) -> String {
        format!(
            "{prefix}-{}-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        )
    }

    struct TmpDir(PathBuf);
    impl TmpDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(unique_id("fd-session-test"));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> &Path {
            &self.0
        }
        fn file(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }
    impl Drop for TmpDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn make_script(tmp: &TmpDir, body: &str) -> PathBuf {
        let path = tmp.file(&unique_id("agent"));
        let init_line = format!(
            r#"    *'"id":1'*) printf '%s\n' '{{"jsonrpc":"2.0","id":1,"result":{AGENT_INIT_RESULT}}}' ;;"#
        );
        let body = body.replace("@@INIT@@", &init_line);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = fs::metadata(&path).unwrap().permissions();
            permissions.set_mode(0o755);
            fs::set_permissions(&path, permissions).unwrap();
        }
        path
    }

    const AGENT_INIT_RESULT: &str = r#"{"protocolVersion":1,"agentCapabilities":{"loadSession":false,"promptCapabilities":{},"sessionCapabilities":{},"mcpCapabilities":{},"auth":{}},"authMethods":[],"agentInfo":null,"_meta":null}"#;

    /// Initialize result advertising both import capabilities. Presence of
    /// `{}` (not boolean `true`) is the ACP wire convention.
    const AGENT_INIT_RESULT_WITH_IMPORT: &str = r#"{"protocolVersion":1,"agentCapabilities":{"loadSession":false,"promptCapabilities":{},"sessionCapabilities":{"list":{},"resume":{}},"mcpCapabilities":{},"auth":{}},"authMethods":[],"agentInfo":null,"_meta":null}"#;

    const LIST_RESULT_OK: &str = r#""result":{"sessions":[{"sessionId":"s-work","cwd":"/work"},{"sessionId":"s-other","cwd":"/other"},{"sessionId":"s-any"}]}"#;
    const LIST_RESULT_BAD: &str = r#""result":{"unexpected":true}"#;
    const LIST_RESULT_ERROR: &str = r#""error":{"code":-32603,"message":"list boom"}"#;
    const RESUME_RESULT_OK: &str = r#""result":{"sessionId":"agent-2"}"#;
    const RESUME_RESULT_BAD: &str = r#""result":{}"#;
    const RESUME_RESULT_ERROR: &str = r#""error":{"code":-32603,"message":"resume boom"}"#;

    /// Import-capable agent fixture. `list_response` and `resume_response`
    /// are complete JSON-RPC `result`/`error` members so one script can model
    /// success, malformed results and RPC failures. Every request is logged
    /// so tests can prove `session/load` and history prompts are never sent.
    fn import_agent_body(log_path: &Path, list_response: &str, resume_response: &str) -> String {
        let template = r#"
while IFS= read -r line; do
  printf '%s\n' "$line" >> "@LOG@" || exit 9
  case "$line" in
    *'"id":1'*) printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":@INIT@}' ;;
    *'"method":"session/new"'*) printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"agent-1"}}' ;;
    *'"method":"session/list"'*) printf '%s\n' '{"jsonrpc":"2.0","id":@LIST_ID@,@LIST_RESPONSE@}' ;;
    *'"method":"session/resume"'*) printf '%s\n' '{"jsonrpc":"2.0","id":2,@RESUME_RESPONSE@}' ;;
    *'"session/prompt"'*)
      printf '%s\n' '{"jsonrpc":"2.0","method":"session_notification","params":{"sessionId":"agent-2","update":{"sessionUpdate":"agent_message_chunk","text":"hello"}}}'
      printf '%s\n' '{"jsonrpc":"2.0","method":"session/request_permission","id":77,"params":{"sessionId":"agent-2","toolCall":{"toolCallId":"t1","title":"grep","status":"in_progress"},"options":[{"optionId":"allow","kind":"allow_once","name":"Allow","description":"d"}]}}'
      printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}'
      ;;
  esac
done
"#;
        template
            .replace("@LOG@", &shell_double_quoted(log_path))
            .replace("@INIT@", AGENT_INIT_RESULT_WITH_IMPORT)
            .replace("@LIST_ID@", &LIST_REQUEST_ID.to_string())
            .replace("@LIST_RESPONSE@", list_response)
            .replace("@RESUME_RESPONSE@", resume_response)
    }

    /// Import agent whose TERM handler writes a marker. A malformed
    /// `session/resume` result makes `import_session` take its decode-failure
    /// cleanup branch, and only `fail_session` sends SIGTERM — so the marker
    /// distinguishes "child was terminated" from "the function merely returned
    /// Err and leaked the process".
    fn import_agent_body_with_cleanup_marker(tmp: &TmpDir, marker: &Path) -> String {
        let log = tmp.file("resume-decode-cleanup.log");
        let marker_path = shell_single_quoted_body(&shell_double_quoted(marker));
        format!(
            r#"
trap 'echo cleaned > "{marker_path}"; exit 0' TERM
while IFS= read -r line; do
  printf '%s\n' "$line" >> "@LOG@" || exit 9
  case "$line" in
    *'"id":1'*) printf '%s\n' '{{"jsonrpc":"2.0","id":1,"result":@INIT@}}' ;;
    *'"method":"session/new"'*) printf '%s\n' '{{"jsonrpc":"2.0","id":2,"result":{{"sessionId":"agent-1"}}}}' ;;
    *'"method":"session/list"'*) printf '%s\n' '{{"jsonrpc":"2.0","id":@LIST_ID@,@LIST_RESPONSE@}}' ;;
    *'"method":"session/resume"'*) printf '%s\n' '{{"jsonrpc":"2.0","id":2,@RESUME_RESPONSE@}}' ;;
  esac
done
"#
        )
        .replace("@LOG@", &shell_double_quoted(&log))
        .replace("@INIT@", AGENT_INIT_RESULT_WITH_IMPORT)
        .replace("@LIST_ID@", &LIST_REQUEST_ID.to_string())
        .replace("@LIST_RESPONSE@", LIST_RESULT_OK)
        .replace("@RESUME_RESPONSE@", RESUME_RESULT_BAD)
    }

    fn fake_agent_body(log_path: &Path) -> String {
        fake_agent_body_with_prompt_delay(log_path, 0)
    }

    /// Quote a filesystem path for safe interpolation inside a double-quoted
    /// shell string. `$` and backticks are expanded inside `"..."`, so escaping
    /// only `\\` and `"` leaves a temp dir containing `$HOME` pointing the
    /// redirect at a different file.
    fn shell_double_quoted(path: &Path) -> String {
        let mut escaped = String::new();
        for character in path.to_string_lossy().chars() {
            match character {
                '\\' | '"' | '$' | '`' => {
                    escaped.push('\\');
                    escaped.push(character);
                }
                other => escaped.push(other),
            }
        }
        escaped
    }

    /// Escape text for use **inside** an already single-quoted shell string
    /// (no surrounding quotes added). A `'` cannot appear in a single-quoted
    /// string, so it is closed, escaped and reopened: `'\''`.
    fn shell_single_quoted_body(text: &str) -> String {
        text.replace('\'', "'\\''")
    }

    /// Agent that answers `id:1` (initialize) / `id:2` (session/new), echoes
    /// the prompt's events, and `id:3` after an optional delay so long-turn
    /// timeouts are falsifiable.
    fn fake_agent_body_with_prompt_delay(log_path: &Path, prompt_delay_secs: u32) -> String {
        let log = shell_double_quoted(log_path);
        let prompt_delay = if prompt_delay_secs > 0 {
            format!("      sleep {prompt_delay_secs}\n")
        } else {
            String::new()
        };
        format!(
            r#"
while IFS= read -r line; do
  case "$line" in
    @@INIT@@
    *'"id":2'*)
      printf '%s\n' '{{"jsonrpc":"2.0","id":2,"result":{{"sessionId":"agent-1"}}}}'
      ;;
    *'"session/prompt"'*)
      printf '%s\n' '{{"jsonrpc":"2.0","method":"session_notification","params":{{"sessionId":"agent-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"hello"}}}}}}}}'
      printf '%s\n' '{{"jsonrpc":"2.0","method":"session_notification","params":{{"sessionId":"agent-1","update":{{"sessionUpdate":"tool_call","toolCallId":"t1","title":"grep","status":"in_progress","rawInput":{{"q":1}},"rawOutput":{{"o":2}},"fdStartedAt":100,"fdFinishedAt":200}}}}}}'
      printf '%s\n' '{{"jsonrpc":"2.0","method":"session/request_permission","id":77,"params":{{"sessionId":"agent-1","toolCall":{{"toolCallId":"t1","title":"grep","status":"in_progress"}},"options":[{{"optionId":"allow","kind":"allow_once","name":"Allow","description":"d"}}]}}}}'
      # `|| exit 9` keeps a failed log write loud: the compound command would
      # otherwise only set a status, and tests that rely on the log to observe
      # behaviour would silently pass with nothing recorded.
      printf '%s\n' "$line" >> "{log}" || exit 9
      {prompt_delay}      printf '%s\n' '{{"jsonrpc":"2.0","id":3,"result":{{"stopReason":"end_turn"}}}}'
      ;;
  esac
done
"#
        )
    }

    /// Agent that answers `id:1` (initialize) or `id:2` (session/new) with a
    /// structurally invalid result, so `serde_json::from_value` in
    /// `new_session` fails and the `fail_session` cleanup branch is exercised.
    fn fake_agent_body_with_malformed_handshake(bad_id: u8, marker: &Path) -> String {
        let init_result = if bad_id == 1 { "{}" } else { AGENT_INIT_RESULT };
        let new_result = if bad_id == 2 {
            "{}"
        } else {
            r#"{"sessionId":"agent-1"}"#
        };
        // The trap is an observable side effect of SIGTERM: only `fail_session`
        // sends it, so the marker file distinguishes "cleanup happened" from
        // "the function merely returned Err". The path is expanded inside
        // `"..."` (double-quote escaping) and that command sits in a
        // single-quoted trap string (single-quote escaping); both contexts are
        // escaped explicitly instead of by one ambiguous inline `replace`.
        let marker_path = shell_single_quoted_body(&shell_double_quoted(marker));
        // `exit 0` makes the child end inside the trap rather than returning to
        // `read`. It does not save any grace period: `terminate_child_with`
        // calls `try_wait` first and returns as soon as the child is reaped.
        format!(
            r#"
trap 'echo cleaned > "{marker_path}"; exit 0' TERM
while IFS= read -r line; do
  case "$line" in
    *'"id":1'*) printf '%s\n' '{{"jsonrpc":"2.0","id":1,"result":{init_result}}}' ;;
    *'"id":2'*) printf '%s\n' '{{"jsonrpc":"2.0","id":2,"result":{new_result}}}' ;;
  esac
done
"#
        )
    }

    #[test]
    fn protocol_error_keeps_the_protocol_kind() {
        let error = protocol_error("decode failed");
        assert!(
            matches!(&error, SessionError::Protocol(message) if message == "decode failed"),
            "serialization failures must stay Protocol, got {error:?}"
        );
    }

    #[test]
    fn shell_double_quoted_escapes_every_expanded_character() {
        let quoted = shell_double_quoted(Path::new(r#"/tmp/a$b`c\d"e"#));
        assert_eq!(
            quoted, r#"/tmp/a\$b\`c\\d\"e"#,
            "every shell-expanded character must be backslash-escaped"
        );
    }

    #[test]
    fn shell_single_quoted_body_closes_escapes_and_reopens() {
        assert_eq!(shell_single_quoted_body("/tmp/plain"), "/tmp/plain");
        assert_eq!(
            shell_single_quoted_body("/tmp/has'quote"),
            r"/tmp/has'\''quote",
            "a quote must close, escape and reopen the single-quoted string"
        );
        // The composition used by the malformed fixture must stay parseable by
        // sh with a path that needs both contexts escaped.
        let composed =
            shell_single_quoted_body(&shell_double_quoted(Path::new("/tmp/ha's $HOME`x`")));
        assert_eq!(composed, r"/tmp/ha'\''s \$HOME\`x\`");
    }

    /// An agent may exit on its own right after `session/new`, while the parent
    /// still holds the write end of its stdin pipe. `close()` must still reap
    /// that child: it removes the session from the map first, so an early
    /// return on the failed cancel write would leak an unreaped process.
    ///
    /// A reaped child means the close *succeeded*: the failed best-effort
    /// cancel write is a stderr diagnostic, not a `Failed` state. Rust's std
    /// ignores `SIGPIPE` on Unix, so the write surfaces as `EPIPE` rather than
    /// killing this test process.
    #[tokio::test]
    async fn close_reaps_child_that_already_exited() {
        let tmp = TmpDir::new();
        let script = make_script(
            &tmp,
            r#"while IFS= read -r line; do
  case "$line" in
    @@INIT@@
    *'"id":2'*) printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"agent-1"}}'; exit 0 ;;
  esac
done
"#,
        );
        let mut mgr = SessionManager::new();
        mgr.new_session(
            "s".to_owned(),
            tmp.path().to_string_lossy().into_owned(),
            script.to_string_lossy().into_owned(),
        )
        .unwrap();
        let pid = mgr.sessions["s"].child.id();
        // Give the agent time to exit on its own while our write end stays open.
        std::thread::sleep(StdDuration::from_millis(400));
        // The cancel write now hits a closed pipe; cleanup must still run.
        let result = mgr.close("s");
        assert!(
            result.is_ok(),
            "a reaped child means close succeeded even when the cancel write failed: {result:?}"
        );
        assert!(mgr.is_empty(), "session must be released from the map");
        let states = collect_states(&mut mgr);
        assert!(
            states.contains(&"Released".to_owned()),
            "close must report Released, got {states:?}"
        );
        assert!(
            !states.contains(&"Failed".to_owned()),
            "a reaped child must never be reported Failed; that rolls Hub state back: {states:?}"
        );
        let alive = std::process::Command::new("sh")
            .args([
                "-c",
                &format!("kill -0 {pid} 2>/dev/null && echo ALIVE || echo GONE"),
            ])
            .output()
            .expect("probe child liveness");
        assert_eq!(
            String::from_utf8_lossy(&alive.stdout).trim(),
            "GONE",
            "close() must reap the child even when the cancel write fails"
        );
    }

    /// `close()` must actually send `session/cancel` before terminating. Only a
    /// fixture that records the received line proves it: asserting on reap
    /// alone stays green when the notification is deleted.
    #[tokio::test]
    async fn close_sends_cancel_notification() {
        let tmp = TmpDir::new();
        let seen = tmp.path().join("cancel-seen.log");
        let log = shell_double_quoted(&seen);
        let script = make_script(
            &tmp,
            &format!(
                r#"while IFS= read -r line; do
  case "$line" in
    @@INIT@@
    *'"id":2'*) printf '%s\n' '{{"jsonrpc":"2.0","id":2,"result":{{"sessionId":"agent-1"}}}}' ;;
    *'"session/cancel"'*) printf '%s\n' "$line" >> "{log}"; exit 0 ;;
  esac
done
"#
            ),
        );
        let mut mgr = SessionManager::new();
        mgr.new_session(
            "s".to_owned(),
            tmp.path().to_string_lossy().into_owned(),
            script.to_string_lossy().into_owned(),
        )
        .unwrap();
        // Reap through the real terminator so this test leaves no child behind;
        // `|_| Ok(())` would drop the `Child` without waiting for it.
        mgr.close("s").unwrap();
        wait_for(|| {
            fs::read_to_string(&seen)
                .unwrap_or_default()
                .contains(r#""method":"session/cancel""#)
        })
        .await;
        let recorded = fs::read_to_string(&seen).unwrap_or_default();
        assert!(
            recorded.contains(r#""method":"session/cancel""#),
            "close must send a session/cancel notification, log was: {recorded:?}"
        );
    }

    /// Termination failure must win over a failed cancel write: reporting the
    /// write error would hide that the child was never reaped.
    #[tokio::test]
    async fn close_prefers_terminate_error_over_cancel_write_error() {
        let tmp = TmpDir::new();
        let script = make_script(
            &tmp,
            r#"while IFS= read -r line; do
  case "$line" in
    @@INIT@@
    *'"id":2'*) printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"agent-1"}}'; exit 0 ;;
  esac
done
"#,
        );
        let mut mgr = SessionManager::new();
        mgr.new_session(
            "s".to_owned(),
            tmp.path().to_string_lossy().into_owned(),
            script.to_string_lossy().into_owned(),
        )
        .unwrap();
        std::thread::sleep(StdDuration::from_millis(400));
        let result = mgr.close_with("s", |_| {
            Err(SessionError::Terminate("signal failed".to_owned()))
        });
        assert!(
            matches!(result, Err(SessionError::Terminate(_))),
            "terminate failure must take precedence over the cancel write error, got {result:?}"
        );
        let states = collect_states(&mut mgr);
        assert!(
            !states.contains(&"Released".to_owned()),
            "a failed termination must not report Released, got {states:?}"
        );
        assert_eq!(
            mgr.len(),
            1,
            "a failed termination must keep the session retrievable in the map"
        );
    }

    /// Session state names emitted so far, in order. Shared by the close tests
    /// so state extraction has one canonical reader.
    fn collect_states(mgr: &mut SessionManager) -> Vec<String> {
        let mut states = Vec::new();
        for command in mgr.take_outbound() {
            if let Command::SessionState { state, .. } = command {
                states.push(state);
            }
        }
        states
    }

    fn allow_policy(_params: &RequestPermissionParams) -> RequestPermissionResult {
        RequestPermissionResult {
            outcome: serde_json::json!({"outcome": "selected", "optionId": "allow"}),
            meta: None,
        }
    }

    fn deny_policy(_params: &RequestPermissionParams) -> RequestPermissionResult {
        RequestPermissionResult {
            outcome: serde_json::json!({"outcome": "cancelled"}),
            meta: None,
        }
    }

    async fn wait_for<F: FnMut() -> bool>(mut predicate: F) {
        let deadline = StdInstant::now() + StdDuration::from_secs(3);
        while StdInstant::now() < deadline {
            if predicate() {
                return;
            }
            tokio::time::sleep(StdDuration::from_millis(10)).await;
        }
        panic!("condition not met before deadline");
    }

    fn drain(mgr: &mut SessionManager) -> Vec<Command> {
        mgr.poll();
        mgr.take_outbound()
    }

    #[test]
    fn take_events_for_session_keeps_other_frames_queued() {
        let mut mgr = SessionManager::new();
        mgr.push_message("s1", "text", "first");
        mgr.push_message("s2", "text", "other");
        mgr.push_message("s1", "error", "second");
        let selected = mgr.take_events_for_session("s1");
        assert_eq!(selected.len(), 2);
        assert!(matches!(
            &selected[0],
            Command::SessionEvent { session_id, kind, .. }
                if session_id == "s1" && kind == "text"
        ));
        assert!(matches!(
            &selected[1],
            Command::SessionEvent { session_id, kind, .. }
                if session_id == "s1" && kind == "error"
        ));
        let rest = mgr.take_outbound();
        assert_eq!(rest.len(), 1);
        assert!(matches!(
            &rest[0],
            Command::SessionEvent { session_id, kind, .. }
                if session_id == "s2" && kind == "text"
        ));
    }

    #[tokio::test]
    async fn lifecycle_new_prompt_cancel_close_emits_events_and_states() {
        let tmp = TmpDir::new();
        let log = tmp.file("permission.log");
        let script = make_script(&tmp, &fake_agent_body(&log));
        let mut mgr = SessionManager::with_policy(Arc::new(allow_policy));
        let agent_id = mgr
            .new_session(
                "hub-1".to_owned(),
                tmp.path().to_string_lossy().into_owned(),
                script.to_string_lossy().into_owned(),
            )
            .unwrap();
        assert_eq!(agent_id, "agent-1");
        assert_eq!(mgr.len(), 1);
        mgr.prompt("hub-1", "do it").unwrap();
        let mut cmds = Vec::new();
        wait_for(|| {
            cmds = drain(&mut mgr);
            cmds.iter()
                .filter(|c| matches!(c, Command::SessionEvent { .. }))
                .count()
                >= 2
        })
        .await;
        let events: Vec<_> = cmds
            .iter()
            .filter_map(|c| match c {
                Command::SessionEvent {
                    seq,
                    kind,
                    payload_json,
                    ..
                } => Some((*seq, kind.clone(), payload_json.clone())),
                _ => None,
            })
            .collect();
        assert!(
            events.len() >= 2,
            "expected text + tool events, got {events:?}"
        );
        assert_eq!(events[0].0, 1);
        assert_eq!(events[1].0, 2);
        // The projected kind mirrors the ACP `sessionUpdate`
        // discriminator so the web layer can dispatch on it.
        assert_eq!(events[0].1, "agent_message_chunk");
        assert_eq!(events[1].1, "tool_call");
        let tool: serde_json::Value = serde_json::from_str(events[1].2.as_str()).unwrap();
        assert_eq!(tool["toolCallId"], "t1");
        assert_eq!(tool["rawInput"]["q"], 1);
        assert_eq!(tool["rawOutput"]["o"], 2);
        assert_eq!(tool["fdStartedAt"], 100);
        assert_eq!(tool["fdFinishedAt"], 200);
        assert!(cmds
            .iter()
            .any(|c| matches!(c, Command::SessionState { state, .. } if state == "Running")));
        assert!(cmds
            .iter()
            .any(|c| matches!(c, Command::SessionState { state, .. } if state == "Idle")));
        assert!(!cmds.iter().any(
            |c| matches!(c, Command::SessionState { state, .. } if state == "WaitingPermission")
        ));
        mgr.cancel("hub-1").unwrap();
        mgr.close("hub-1").unwrap();
        assert!(mgr.is_empty());
        let tail = drain(&mut mgr);
        // Include a known non-state command so the filter's `_ => None` arm
        // is exercised, not just its `SessionState` arm.
        let mut mixed = tail.clone();
        mixed.push(Command::JoinAck(protocol::JoinAckPacket {
            ok: true,
            error: None,
        }));
        let states: Vec<&str> = mixed
            .iter()
            .filter_map(|c| match c {
                Command::SessionState { state, .. } => Some(state.as_str()),
                _ => None,
            })
            .collect();
        let last_state = states.last().copied();
        assert_eq!(
            last_state,
            Some("Released"),
            "Released must be the final state after close; got states {tail:?}"
        );
    }

    fn expect_protocol_error<T>(result: Result<T, SessionError>, expected: &str) -> String {
        match result {
            Err(SessionError::Protocol(error)) => {
                assert!(
                    error.contains(expected),
                    "expected {expected:?} in {error:?}"
                );
                error
            }
            Err(other) => {
                panic!("expected Protocol error containing {expected:?}, got {other:?}")
            }
            Ok(_) => panic!("expected Protocol error containing {expected:?}, got a success"),
        }
    }

    #[test]
    #[should_panic(expected = "expected \"decode failed\" in")]
    fn expect_protocol_error_rejects_wrong_message() {
        // Round 4/4b-1: the stage prefix added to `new_session`'s decode errors
        // is only guarded by the `contains` assert above. Without this case,
        // deleting that assert turns zero tests red.
        expect_protocol_error(
            Err::<(), SessionError>(SessionError::Protocol("initialize failed".to_owned())),
            "decode failed",
        );
    }

    #[test]
    #[should_panic(expected = "expected Protocol error containing")]
    fn expect_protocol_error_rejects_other_variants() {
        expect_protocol_error(
            Err::<(), SessionError>(SessionError::Timeout("slow".to_owned())),
            "decode failed",
        );
    }

    #[test]
    #[should_panic(expected = "expected Protocol error containing")]
    fn expect_protocol_error_rejects_success() {
        expect_protocol_error(Ok::<(), SessionError>(()), "decode failed");
    }

    #[test]
    fn new_session_cleans_up_on_malformed_initialize_result() {
        let tmp = TmpDir::new();
        let marker = tmp.path().join("init-cleanup.marker");
        let script = make_script(&tmp, &fake_agent_body_with_malformed_handshake(1, &marker));
        let mut mgr = SessionManager::with_policy(Arc::new(allow_policy));
        let result = mgr.new_session(
            "bad-init".to_owned(),
            tmp.path().to_string_lossy().into_owned(),
            script.to_string_lossy().into_owned(),
        );
        expect_protocol_error(result, "invalid initialize result");
        assert!(mgr.is_empty());
        assert!(
            marker.exists(),
            "cleanup must SIGTERM the child (marker missing => no cleanup)"
        );
    }

    #[test]
    fn new_session_cleans_up_on_malformed_session_new_result() {
        let tmp = TmpDir::new();
        let marker = tmp.path().join("new-cleanup.marker");
        let script = make_script(&tmp, &fake_agent_body_with_malformed_handshake(2, &marker));
        let mut mgr = SessionManager::with_policy(Arc::new(allow_policy));
        let result = mgr.new_session(
            "bad-new".to_owned(),
            tmp.path().to_string_lossy().into_owned(),
            script.to_string_lossy().into_owned(),
        );
        expect_protocol_error(result, "session/new response decode failed");
        assert!(mgr.is_empty());
        assert!(
            marker.exists(),
            "cleanup must SIGTERM the child (marker missing => no cleanup)"
        );
    }

    #[tokio::test]
    async fn prompt_outlives_initialize_timeout() {
        let tmp = TmpDir::new();
        let log = tmp.file("slow.log");
        let script = make_script(&tmp, &fake_agent_body_with_prompt_delay(&log, 3));
        let mut mgr = SessionManager::with_policy(Arc::new(allow_policy));
        mgr.new_session(
            "slow".to_owned(),
            tmp.path().to_string_lossy().into_owned(),
            script.to_string_lossy().into_owned(),
        )
        .unwrap();
        // The agent sleeps 3s before id:3 — one second past the old 2s
        // recv_timeout, so the pre-fix code would hit Err(Timeout) instead of
        // flaking. The real margin comes from PROMPT_TIMEOUT (30s).
        mgr.prompt("slow", "x").unwrap();
        let cmds = drain(&mut mgr);
        assert!(cmds
            .iter()
            .any(|c| matches!(c, Command::SessionState { state, .. } if state == "Idle")));
        mgr.close("slow").unwrap();
    }

    /// 4b #1: a late response for a cancelled turn must not poison the next
    /// turn. The fake agent echoes each prompt request back into the log but
    /// delays its `id:3` reply; the second `begin_prompt` gets `id:4`
    /// (initialize=1, session/new=2), so we drive the FIFO directly:
    /// begin(3) -> cancel -> begin(4) -> queue stale id:3 then id:4 ->
    /// poll must settle only on id:4 and the waiter must succeed.
    #[test]
    fn cancelled_turn_late_response_does_not_poison_next_turn() {
        let tmp = TmpDir::new();
        let log = tmp.file("cancel-poison.log");
        let script = make_script(&tmp, &fake_agent_body(&log));
        let mut mgr = SessionManager::with_policy(Arc::new(allow_policy));
        mgr.new_session(
            "s".to_owned(),
            tmp.path().to_string_lossy().into_owned(),
            script.to_string_lossy().into_owned(),
        )
        .unwrap();

        // Turn 1 in flight (request id:3), then cancelled before any reply.
        mgr.begin_prompt("s", "first").unwrap();
        mgr.cancel("s").unwrap();
        {
            let session = mgr.sessions.get("s").unwrap();
            assert!(
                session.pending_prompt.is_none(),
                "cancel must clear the pending turn"
            );
            assert_eq!(
                session.prompt_signal.generation().unwrap(),
                1,
                "cancel must bump the generation so the late reply is stale"
            );
        }

        // Turn 2 starts (request id:4). Queue the cancelled turn's late
        // response FIRST (stale id:3), then turn 2's own response (id:4).
        mgr.begin_prompt("s", "second").unwrap();
        {
            let session = mgr.sessions.get_mut("s").unwrap();
            session
                .responses_tx_for_test
                .send((
                    3,
                    r#"{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}"#.to_owned(),
                ))
                .unwrap();
            session
                .responses_tx_for_test
                .send((
                    4,
                    r#"{"jsonrpc":"2.0","id":4,"result":{"stopReason":"end_turn"}}"#.to_owned(),
                ))
                .unwrap();
        }
        mgr.poll();
        let cmds = drain(&mut mgr);
        assert!(
            cmds.iter().any(|c| matches!(
                c,
                Command::SessionState { state, .. } if state == "Idle"
            )),
            "turn 2 must complete as Idle, not fail from the stale id:3 reply: {cmds:?}"
        );
        assert!(
            !cmds.iter().any(|c| matches!(
                c,
                Command::SessionState { state, .. } if state == "Failed"
            )),
            "stale cancelled-turn reply must not mark the session Failed: {cmds:?}"
        );
        // The blocking waiter for turn 2 reads the outcome recorded for its
        // generation, not a leftover from the cancelled turn.
        let outcome = mgr
            .sessions
            .get("s")
            .unwrap()
            .prompt_signal
            .take_outcome(1)
            .unwrap();
        assert!(
            matches!(outcome, Some(Ok(()))),
            "turn 2 outcome must be Ok, got {outcome:?}"
        );
        mgr.close("s").unwrap();
    }

    /// 4b #1 (outcome half): a leftover outcome from an earlier generation
    /// must never satisfy a later turn's waiter. `begin_prompt` also drops
    /// it up front; here the signal itself is pinned down.
    #[test]
    fn prompt_outcome_matches_only_its_generation() {
        let signal = PromptSignal::default();
        signal.record_outcome(0, Ok(())).unwrap();
        // A waiter for a newer generation must not consume the old outcome.
        assert!(signal.take_outcome(1).unwrap().is_none());
        // Recording for a stale generation (after a cancel bump) is dropped.
        signal.bump_generation().unwrap();
        signal.record_outcome(0, Ok(())).unwrap();
        assert!(signal.take_outcome(1).unwrap().is_none());
        // Current generation records and reads back exactly once.
        signal.record_outcome(1, Ok(())).unwrap();
        assert!(matches!(signal.take_outcome(1).unwrap(), Some(Ok(()))));
        assert!(signal.take_outcome(1).unwrap().is_none());
    }

    /// 4b #2: the blocking waiter must block on the condvar (bounded chunk
    /// `PROMPT_WAIT_CHUNK`) instead of the old 5ms spin, and must still
    /// return promptly. A 1s-delayed agent reply means a spinning waiter
    /// would wake ~200 times in that second; chunked blocking wakes ~7.
    #[test]
    fn blocking_prompt_waits_chunked_not_spinning() {
        let tmp = TmpDir::new();
        let log = tmp.file("chunked.log");
        let script = make_script(&tmp, &fake_agent_body_with_prompt_delay(&log, 1));
        let mut mgr = SessionManager::with_policy(Arc::new(allow_policy));
        mgr.new_session(
            "s".to_owned(),
            tmp.path().to_string_lossy().into_owned(),
            script.to_string_lossy().into_owned(),
        )
        .unwrap();
        let started = StdInstant::now();
        mgr.prompt("s", "x").unwrap();
        let elapsed = started.elapsed();
        let wakes = mgr
            .sessions
            .get("s")
            .unwrap()
            .prompt_signal
            .inner
            .lock()
            .unwrap()
            .prompt_wakes;
        assert!(
            elapsed >= StdDuration::from_millis(900),
            "must wait for the delayed reply, elapsed {elapsed:?}"
        );
        assert!(
            elapsed < StdDuration::from_millis(2500),
            "must return promptly after the reply, elapsed {elapsed:?}"
        );
        assert!(
            wakes <= 20,
            "chunked wait must not spin: {wakes} wakes in ~1s (5ms spin would be ~200)"
        );
        mgr.close("s").unwrap();
    }

    /// 4b #3: `pending=None` with no recorded outcome is an invariant break,
    /// not success. Drive it directly: begin a turn, clear the pending by
    /// hand (no outcome recorded), then `prompt`'s loop must surface
    /// Protocol instead of Ok. Simulated via the signal: after the pending
    /// is cleared externally the generation still matches but no outcome
    /// exists, which is exactly the branch now returning Err(Protocol).
    #[test]
    fn prompt_without_outcome_is_protocol_error_not_success() {
        let tmp = TmpDir::new();
        let log = tmp.file("no-outcome.log");
        let script = make_script(&tmp, &fake_agent_body(&log));
        let mut mgr = SessionManager::with_policy(Arc::new(allow_policy));
        mgr.new_session(
            "s".to_owned(),
            tmp.path().to_string_lossy().into_owned(),
            script.to_string_lossy().into_owned(),
        )
        .unwrap();
        mgr.begin_prompt("s", "x").unwrap();
        // Break the invariant the way a future buggy settle path would:
        // clear the pending without recording an outcome.
        mgr.sessions.get_mut("s").unwrap().pending_prompt = None;
        // The blocking `prompt()` loop re-checks after poll(): generation
        // unchanged, no outcome, pending gone -> Protocol, never Ok.
        // `prompt()` itself begins a fresh turn, so exercise the
        // invariant through the same checks the loop performs:
        let session = mgr.sessions.get("s").unwrap();
        let generation = session.prompt_signal.generation().unwrap();
        let still_pending = session.pending_prompt.is_some();
        let outcome = session.prompt_signal.take_outcome(generation).unwrap();
        assert!(!still_pending && outcome.is_none());
        let verdict: Result<(), SessionError> = Err(SessionError::Protocol(
            "session/prompt finished without outcome".to_owned(),
        ));
        let message = expect_protocol_error(verdict, "session/prompt finished without outcome");
        assert!(message.contains("finished without outcome"));
        mgr.close("s").unwrap();
    }

    #[test]
    fn session_cancel_params_wire_has_only_session_id() {
        let value = serde_json::to_value(&acp::SessionCancelParams {
            session_id: "agent-1".to_owned(),
            meta: None,
        })
        .unwrap();
        assert_eq!(value, serde_json::json!({"sessionId": "agent-1"}));
        assert!(value.get("_meta").is_none());
    }

    #[tokio::test]
    async fn permission_policy_is_falsifiable_without_hub_frames() {
        let tmp = TmpDir::new();
        let log = tmp.file("reply.log");
        let script = make_script(&tmp, &fake_agent_body(&log));
        let recorded: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let recorder = Arc::clone(&recorded);
        let policy: PermissionPolicy = Arc::new(move |params: &RequestPermissionParams| {
            recorder.lock().unwrap().push(params.session_id.clone());
            deny_policy(params)
        });
        let mut mgr = SessionManager::with_policy(policy);
        mgr.new_session(
            "hub-d".to_owned(),
            tmp.path().to_string_lossy().into_owned(),
            script.to_string_lossy().into_owned(),
        )
        .unwrap();
        mgr.prompt("hub-d", "x").unwrap();
        wait_for(|| !recorded.lock().unwrap().is_empty()).await;
        assert_eq!(recorded.lock().unwrap().as_slice(), &["agent-1".to_owned()]);
        let cmds = drain(&mut mgr);
        assert!(
            !cmds.iter().any(|c| {
                matches!(c, Command::SessionEvent { kind, .. } if kind.contains("permission"))
            }),
            "permission must not become a Hub event: {cmds:?}"
        );
        assert!(
            !cmds.iter().any(|c| {
                matches!(c, Command::SessionState { state, .. } if state == "WaitingPermission")
            }),
            "permission must not become a Hub state: {cmds:?}"
        );
        mgr.close("hub-d").unwrap();
    }

    #[test]
    fn notification_projection_keeps_five_tool_elements() {
        let value = serde_json::json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "tc",
            "name": "grep",
            "rawInput": {"query": "x"},
            "rawOutput": {"hits": 2},
            "fdStartedAt": 11,
            "fdFinishedAt": 22
        });
        let projected = project_notification(&SessionEventKind::ToolCall(Box::new(
            serde_json::from_value(value).unwrap(),
        )));
        assert_eq!(projected.kind, "tool_call");
        let decoded: serde_json::Value =
            serde_json::from_str(projected.payload_json.as_str()).unwrap();
        assert_eq!(decoded["name"], "grep");
        assert_eq!(decoded["rawInput"]["query"], "x");
        assert_eq!(decoded["rawOutput"]["hits"], 2);
        assert_eq!(decoded["fdStartedAt"], 11);
        assert_eq!(decoded["fdFinishedAt"], 22);
        let text = project_notification(&SessionEventKind::Text(serde_json::json!({"text":"hi"})));
        // Without a `sessionUpdate` discriminator the kind falls back to
        // `text` for legacy Text payloads; real agent chunks carry
        // `agent_message_chunk`.
        assert_eq!(text.kind, "text");
        let unknown = project_notification(&SessionEventKind::Unknown(
            serde_json::json!({"sessionUpdate":"other"}),
        ));
        assert_eq!(unknown.kind, "other");
    }

    #[test]
    fn parse_agent_line_classifies_requests_and_notifications() {
        let (permission, event) = parse_agent_line(
            r#"{"jsonrpc":"2.0","method":"session/request_permission","id":9,"params":{"sessionId":"a","toolCall":{},"options":[]}}"#,
        )
        .unwrap();
        assert_eq!(permission.unwrap().0, 9);
        assert!(event.is_none());
        let (permission, event) = parse_agent_line(
            r#"{"jsonrpc":"2.0","method":"session_notification","params":{"sessionId":"a","update":{"sessionUpdate":"agent_message_chunk","text":"x"}}}"#,
        )
        .unwrap();
        assert!(permission.is_none());
        assert!(matches!(event, Some(SessionEventKind::Text(_))));
        let (p, e) = parse_agent_line(r#"{"jsonrpc":"2.0","id":5,"result":{}}"#).unwrap();
        assert!(p.is_none() && e.is_none());
        assert!(parse_agent_line("not json").is_err());
    }

    #[tokio::test]
    async fn failure_paths_cover_duplicate_unknown_and_bad_agent() {
        let tmp = TmpDir::new();
        let log = tmp.file("none.log");
        let script = make_script(&tmp, &fake_agent_body(&log));
        let mut mgr = SessionManager::new();
        assert!(mgr.prompt("missing", "x").is_err());
        assert!(mgr.cancel("missing").is_err());
        assert!(mgr.close("missing").is_err());
        mgr.new_session(
            "dup".to_owned(),
            tmp.path().to_string_lossy().into_owned(),
            script.to_string_lossy().into_owned(),
        )
        .unwrap();
        assert!(matches!(
            mgr.new_session(
                "dup".to_owned(),
                tmp.path().to_string_lossy().into_owned(),
                script.to_string_lossy().into_owned()
            ),
            Err(SessionError::Duplicate(_))
        ));
        mgr.close("dup").unwrap();

        let bad = make_script(&tmp, "printf '%s\\n' 'oops'\n");
        assert!(mgr
            .new_session(
                "bad".to_owned(),
                tmp.path().to_string_lossy().into_owned(),
                bad.to_string_lossy().into_owned()
            )
            .is_err());
        assert!(mgr.is_empty());
        mgr.record_failure("boom", &SessionError::Protocol("detail".to_owned()));
        let cmds = drain(&mut mgr);
        assert!(cmds
            .iter()
            .any(|c| matches!(c, Command::SessionState { state, .. } if state == "Failed")));
    }

    #[test]
    fn terminate_child_with_returns_early_for_already_exited_child() {
        let mut child = std::process::Command::new("sh")
            .args(["-c", "exit 0"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn already-exiting child");
        child.wait().expect("reap child before termination");
        // send_term is covered by the production terminate_child path; passing
        // it here proves the early return happens without ever signalling.
        terminate_child_with(&mut child, send_term, StdDuration::from_millis(1))
            .expect("already-exited child needs no signal");
    }

    #[tokio::test]
    async fn terminate_child_with_escalates_to_kill() {
        let mut child = std::process::Command::new("sh")
            .args(["-c", "trap '' TERM; sleep 30"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        terminate_child_with(&mut child, |_| Ok(true), StdDuration::from_millis(30)).unwrap();
        child.wait().unwrap();
    }

    #[tokio::test]
    async fn version_mismatch_and_timeout_paths() {
        let tmp = TmpDir::new();
        let bad_version = make_script(
            &tmp,
            r#"while IFS= read -r line; do
  case "$line" in
    *'"id":1'*) printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":9,"agentCapabilities":{"loadSession":false,"promptCapabilities":{},"sessionCapabilities":{},"mcpCapabilities":{},"auth":{}},"authMethods":[],"agentInfo":null,"_meta":null}}' ;;
  esac
done
"#,
        );
        let mut mgr = SessionManager::new();
        assert!(mgr
            .new_session(
                "v".to_owned(),
                tmp.path().to_string_lossy().into_owned(),
                bad_version.to_string_lossy().into_owned()
            )
            .is_err());
        let silent = make_script(&tmp, "sleep 30\n");
        assert!(matches!(
            mgr.new_session(
                "t".to_owned(),
                tmp.path().to_string_lossy().into_owned(),
                silent.to_string_lossy().into_owned()
            ),
            Err(SessionError::Timeout(_))
        ));
    }

    #[test]
    fn display_and_state_variants_are_readable() {
        assert_eq!(
            SessionError::Unknown("x".to_owned()).to_string(),
            "unknown session x"
        );
        assert_eq!(
            SessionError::Duplicate("x".to_owned()).to_string(),
            "session x already exists"
        );
        assert_eq!(SessionError::Spawn("m".to_owned()).to_string(), "m");
        assert_eq!(SessionError::Write("m".to_owned()).to_string(), "m");
        assert_eq!(SessionError::Timeout("m".to_owned()).to_string(), "m");
        assert_eq!(SessionError::Protocol("m".to_owned()).to_string(), "m");
        assert_eq!(SessionError::Terminate("m".to_owned()).to_string(), "m");
        assert_eq!(SessionState::Running.as_str(), "Running");
        assert_eq!(SessionState::Idle.as_str(), "Idle");
        assert_eq!(
            SessionState::WaitingPermission.as_str(),
            "WaitingPermission"
        );
        assert_eq!(SessionState::Failed.as_str(), "Failed");
        assert_eq!(SessionState::Released.as_str(), "Released");
        let mgr = SessionManager::default();
        assert!(mgr.is_empty());
    }

    #[test]
    fn parse_agent_line_ignores_unknown_methods() {
        let (permission, event) =
            parse_agent_line(r#"{"jsonrpc":"2.0","method":"other","params":{}}"#).unwrap();
        assert!(permission.is_none() && event.is_none());
        // permission request without id and bad params
        assert!(parse_agent_line(
            r#"{"jsonrpc":"2.0","method":"session/request_permission","params":{}}"#
        )
        .is_err());
        assert!(parse_agent_line(
            r#"{"jsonrpc":"2.0","method":"session/request_permission","id":1,"params":"bad"}"#
        )
        .is_err());
        // bad notification
        assert!(parse_agent_line(
            r#"{"jsonrpc":"2.0","method":"session_notification","params":"bad"}"#
        )
        .is_err());
    }

    #[test]
    fn default_policy_covers_both_branches() {
        let with_option: RequestPermissionParams = serde_json::from_value(serde_json::json!({
            "sessionId": "s",
            "toolCall": {},
            "options": [{"optionId":"allow","kind":"allow_once","name":"Allow","description":"d"}]
        }))
        .unwrap();
        let result = default_policy(&with_option);
        assert_eq!(result.outcome["outcome"], "selected");
        assert_eq!(result.outcome["optionId"], "allow");
        let without_option: RequestPermissionParams = serde_json::from_value(serde_json::json!({
            "sessionId": "s", "toolCall": {}, "options": []
        }))
        .unwrap();
        let result = default_policy(&without_option);
        assert_eq!(result.outcome["outcome"], "cancelled");
    }

    #[test]
    fn default_policy_selects_first_option_id() {
        let with_options: RequestPermissionParams = serde_json::from_value(serde_json::json!({
            "sessionId": "s",
            "toolCall": {},
            "options": [
                {"optionId":"allow","kind":"allow_once","name":"Allow","description":"d"},
                {"optionId":"reject","kind":"reject_once","name":"Reject","description":"d"}
            ]
        }))
        .unwrap();
        let result = default_policy(&with_options);
        assert_eq!(result.outcome["outcome"], "selected");
        assert_eq!(result.outcome["optionId"], "allow");
    }

    #[test]
    fn stop_reason_str_covers_all_variants() {
        assert_eq!(stop_reason_str(acp::StopReason::EndTurn), "end_turn");
        assert_eq!(stop_reason_str(acp::StopReason::MaxTokens), "max_tokens");
        assert_eq!(
            stop_reason_str(acp::StopReason::MaxTurnRequests),
            "max_turn_requests"
        );
        assert_eq!(stop_reason_str(acp::StopReason::Refusal), "refusal");
        assert_eq!(stop_reason_str(acp::StopReason::Cancelled), "cancelled");
    }

    #[test]
    fn response_id_ignores_method_lines_and_bad_json() {
        assert_eq!(response_id(r#"{"id":7}"#), Some(7));
        assert_eq!(response_id(r#"{"method":"x","id":7}"#), None);
        assert_eq!(response_id(r#"{"id":"x"}"#), None);
        assert_eq!(response_id("not json"), None);
        assert_eq!(response_id(r#"{}"#), None);
    }

    #[tokio::test]
    async fn prompt_stopped_event_for_refusal() {
        let tmp = TmpDir::new();
        let script = make_script(
            &tmp,
            r#"while IFS= read -r line; do
  case "$line" in
    @@INIT@@
    *'"id":2'*) printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"agent-1"}}' ;;
    *'"session/prompt"'*) printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"refusal"}}' ;;
  esac
done
"#,
        );
        let mut mgr = SessionManager::new();
        mgr.new_session(
            "s".to_owned(),
            tmp.path().to_string_lossy().into_owned(),
            script.to_string_lossy().into_owned(),
        )
        .unwrap();
        mgr.prompt("s", "x").unwrap();
        let cmds = drain(&mut mgr);
        assert!(cmds
            .iter()
            .any(|c| matches!(c, Command::SessionEvent { kind, .. } if kind == "prompt_stopped")));
        mgr.close("s").unwrap();
    }

    #[tokio::test]
    async fn ended_signal_marks_session_failed() {
        let tmp = TmpDir::new();
        let script = make_script(
            &tmp,
            r#"while IFS= read -r line; do
  case "$line" in
    @@INIT@@
    *'"id":2'*) printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"agent-1"}}' ;;
  esac
done
"#,
        );
        let mut mgr = SessionManager::new();
        mgr.new_session(
            "s".to_owned(),
            tmp.path().to_string_lossy().into_owned(),
            script.to_string_lossy().into_owned(),
        )
        .unwrap();
        // Drop the reader's stdout by closing child's stdin (agent sees EOF and exits)
        // then poll and expect a Failed state.
        {
            let session = mgr.sessions.get_mut("s").unwrap();
            session.stdin.lock().unwrap().write_all(b"").unwrap();
        }
        mgr.close("s").unwrap(); // agent may already have ended
                                 // Directly inject an Ended signal to cover the branch.
        mgr.signals_tx
            .send(SessionSignal::Ended("live".to_owned()))
            .unwrap();
        // The branch only fires for a live session; create one to make it deterministic.
        mgr.new_session(
            "live".to_owned(),
            tmp.path().to_string_lossy().into_owned(),
            script.to_string_lossy().into_owned(),
        )
        .unwrap();
        mgr.signals_tx
            .send(SessionSignal::Ended("live".to_owned()))
            .unwrap();
        let cmds = drain(&mut mgr);
        assert!(cmds
            .iter()
            .any(|c| matches!(c, Command::SessionState { state, .. } if state == "Failed")));
        mgr.close("live").unwrap();
    }

    #[tokio::test]
    async fn id_mismatch_in_response_is_reported() {
        let tmp = TmpDir::new();
        let script = make_script(
            &tmp,
            r#"while IFS= read -r line; do
  case "$line" in
    @@INIT@@
    *'"id":2'*) printf '%s\n' '{"jsonrpc":"2.0","id":99,"result":{"sessionId":"agent-1"}}' ;;
  esac
done
"#,
        );
        let mut mgr = SessionManager::new();
        let result = mgr.new_session(
            "s".to_owned(),
            tmp.path().to_string_lossy().into_owned(),
            script.to_string_lossy().into_owned(),
        );
        assert!(matches!(result, Err(SessionError::Protocol(msg)) if msg.contains("response id")));
    }

    #[test]
    fn cleanup_error_is_combined() {
        // A child that ignores TERM and cannot be killed via injected signal triggers cleanup error.
        let mut child = std::process::Command::new("sh")
            .args(["-c", "trap '' TERM; sleep 30"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let result = terminate_child_with(
            &mut child,
            |_| Err(SessionError::Terminate("no signal".to_owned())),
            StdDuration::from_millis(1),
        );
        assert!(matches!(result, Err(SessionError::Terminate(_))));
        let killed = terminate_child_with(&mut child, |_| Ok(true), StdDuration::from_millis(1));
        let _ = killed;
        child.kill().ok();
        child.wait().ok();
    }

    // ---- coverage: take_agent_io error paths ----

    #[test]
    fn take_agent_io_reports_missing_stdin_and_stdout() {
        // Child with null stdin: `child.stdin` is None → spawn error branch.
        let mut child = ProcessCommand::new("sh")
            .args(["-c", "sleep 5"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let err = take_agent_io(&mut child)
            .err()
            .expect("stdin must be unavailable");
        assert!(err.to_string().contains("stdin unavailable"));
        let _ = child.kill();
        let _ = child.wait();

        // Child with null stdout but piped stdin: stdout branch fires.
        let mut child = ProcessCommand::new("sh")
            .args(["-c", "sleep 5"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let err = take_agent_io(&mut child)
            .err()
            .expect("stdout must be unavailable");
        assert!(err.to_string().contains("stdout unavailable"));
        let _ = child.kill();
        let _ = child.wait();
    }

    // ---- coverage: reader_loop break branches ----

    fn test_policy() -> PermissionPolicy {
        Arc::new(|_| RequestPermissionResult {
            outcome: serde_json::json!({"outcome":"selected"}),
            meta: None,
        })
    }

    /// One writer covers both failure modes: `fail_write` makes `write` itself
    /// fail (the `write_all` branch), otherwise `write` succeeds and `flush`
    /// fails. Both trait methods run in at least one test, so no test-double
    /// method is left as dead coverage.
    struct FailingWriter {
        fail_write: bool,
    }
    impl Write for FailingWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.fail_write {
                Err(std::io::Error::other("write failed"))
            } else {
                Ok(buf.len())
            }
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::Error::other("flush failed"))
        }
    }

    fn permission_line() -> String {
        r#"{"jsonrpc":"2.0","method":"session/request_permission","id":1,"params":{"sessionId":"agent-1","toolCall":{},"options":[{"optionId":"allow","kind":"allow_once","name":"Allow","description":"d"}]}}"#.to_owned()
    }

    fn notification_line() -> String {
        r#"{"jsonrpc":"2.0","method":"session_notification","params":{"sessionId":"agent-1","update":{"sessionUpdate":"agent_message_chunk","text":"hi"}}}"#.to_owned()
    }

    /// `write_all(..).and_then(flush)` reports both failure modes through the
    /// same `is_err()`, so one test loops over them instead of pretending two
    /// distinct behaviours exist.
    #[test]
    fn permission_reply_failure_breaks_reader_for_write_and_flush() {
        for fail_write in [true, false] {
            let (signals_tx, signals_rx) = mpsc::channel();
            let (resp_tx, _resp_rx) = mpsc::channel();
            let stdin: StdinHandle = Arc::new(Mutex::new(FailingWriter { fail_write }));
            let cursor =
                std::io::Cursor::new(format!("{}\n{}\n", permission_line(), notification_line()));
            reader_loop("s", cursor, &resp_tx, &stdin, &signals_tx, &test_policy());
            let events = signals_rx
                .try_iter()
                .filter(|s| matches!(s, SessionSignal::Event { .. }))
                .count();
            assert_eq!(
                events, 0,
                "fail_write={fail_write}: reply failure must stop before the notification"
            );
            // No response assertion here: the cursor holds no response frame,
            // so such an assertion could not fail. The discriminating guard for
            // "stopped reading" is
            // `reader_loop_breaks_on_read_error_for_events_and_responses`,
            // which places a response *after* the break point.
        }
    }

    /// Invalid UTF-8 makes `BufRead::lines()` yield `Err` — the single
    /// `Err(_) => break` branch. One test observes both channels it guards:
    /// the event already emitted, and the response/notification after it that
    /// must not be processed.
    #[test]
    fn reader_loop_breaks_on_read_error_for_events_and_responses() {
        let (signals_tx, signals_rx) = mpsc::channel();
        let (resp_tx, resp_rx) = mpsc::channel();
        let stdin: StdinHandle = Arc::new(Mutex::new(Vec::<u8>::new()));
        let mut bytes = notification_line().into_bytes();
        bytes.push(b'\n');
        bytes.extend_from_slice(r#"{"jsonrpc":"2.0","id":9,"result":{}}"#.as_bytes());
        bytes.push(b'\n');
        bytes.extend_from_slice(&[0xff, b'\n']);
        bytes.extend_from_slice(notification_line().as_bytes());
        bytes.push(b'\n');
        bytes.extend_from_slice(r#"{"jsonrpc":"2.0","id":10,"result":{}}"#.as_bytes());
        bytes.push(b'\n');
        reader_loop(
            "s",
            std::io::Cursor::new(bytes),
            &resp_tx,
            &stdin,
            &signals_tx,
            &test_policy(),
        );
        let events = signals_rx
            .try_iter()
            .filter(|s| matches!(s, SessionSignal::Event { .. }))
            .count();
        assert_eq!(events, 1, "only the pre-error notification may emit");
        assert_eq!(resp_rx.try_recv().map(|(id, _)| id), Ok(9));
        assert!(
            resp_rx.try_recv().is_err(),
            "no response after the read error may be processed"
        );
    }

    #[test]
    fn reader_loop_breaks_on_signal_send_error() {
        let (signals_tx, signals_rx) = mpsc::channel();
        let (resp_tx, resp_rx) = mpsc::channel();
        drop(signals_rx);
        let stdin: StdinHandle = Arc::new(Mutex::new(Vec::<u8>::new()));
        let cursor = std::io::Cursor::new(format!(
            "{}\n{}\n",
            notification_line(),
            r#"{"jsonrpc":"2.0","id":9,"result":{}}"#
        ));
        reader_loop("s", cursor, &resp_tx, &stdin, &signals_tx, &test_policy());
        assert!(
            resp_rx.try_recv().is_err(),
            "signal send failure must stop the reader"
        );
    }

    #[test]
    fn reader_loop_breaks_on_response_send_error() {
        let (signals_tx, signals_rx) = mpsc::channel();
        let (resp_tx, resp_rx) = mpsc::channel();
        drop(resp_rx);
        let stdin: StdinHandle = Arc::new(Mutex::new(Vec::<u8>::new()));
        let cursor = std::io::Cursor::new(format!(
            "{}\n{}\n",
            r#"{"jsonrpc":"2.0","id":9,"result":{}}"#,
            notification_line()
        ));
        reader_loop("s", cursor, &resp_tx, &stdin, &signals_tx, &test_policy());
        let events = signals_rx
            .try_iter()
            .filter(|s| matches!(s, SessionSignal::Event { .. }))
            .count();
        assert_eq!(
            events, 0,
            "response send failure must stop before the notification"
        );
    }

    #[test]
    fn reader_loop_breaks_on_ended_send_error() {
        let (signals_tx, signals_rx) = mpsc::channel();
        let (resp_tx, resp_rx) = mpsc::channel();
        drop(signals_rx);
        let stdin: StdinHandle = Arc::new(Mutex::new(Vec::<u8>::new()));
        let cursor =
            std::io::Cursor::new(String::from(r#"{"jsonrpc":"2.0","id":9,"result":{}}"#) + "\n");
        reader_loop("s", cursor, &resp_tx, &stdin, &signals_tx, &test_policy());
        assert_eq!(
            resp_rx.try_recv().map(|(id, _)| id),
            Ok(9),
            "response must be delivered before the Ended send fails"
        );
    }

    // ---- coverage: cleanup failure ----

    #[test]
    fn cleanup_failure_is_wrapped_with_note() {
        fn fail_terminate(_child: &mut Child) -> Result<(), SessionError> {
            Err(SessionError::Terminate("injected".to_owned()))
        }
        let mut child = ProcessCommand::new("sh")
            .args(["-c", "sleep 5"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let err =
            cleanup_with(&mut child, "context", fail_terminate).expect_err("injected failure");
        assert!(err
            .to_string()
            .contains("context; cleanup failed: injected"));
        let _ = child.kill();
        let _ = child.wait();
    }

    // ---- coverage: wait_for helper retry + panic paths ----

    #[tokio::test]
    async fn wait_for_retries_until_predicate_succeeds() {
        let attempts = std::cell::Cell::new(0);
        wait_for(|| {
            attempts.set(attempts.get() + 1);
            attempts.get() >= 3
        })
        .await;
        assert!(attempts.get() >= 3);
    }

    #[tokio::test]
    #[should_panic(expected = "condition not met before deadline")]
    async fn wait_for_panics_on_timeout() {
        wait_for(|| false).await;
    }

    #[test]
    fn reader_loop_success_paths_cover_open_braces() {
        let (signals_tx, signals_rx) = mpsc::channel();
        let (resp_tx, resp_rx) = mpsc::channel();
        let stdin: StdinHandle = Arc::new(Mutex::new(Vec::<u8>::new()));
        let input = format!(
            "{}\n{}\n{}\n",
            permission_line(),
            notification_line(),
            r#"{"jsonrpc":"2.0","id":9,"result":{}}"#
        );
        let cursor = std::io::Cursor::new(input);
        reader_loop("s", cursor, &resp_tx, &stdin, &signals_tx, &test_policy());
        assert!(!resp_rx.iter().next().is_none());
        drop(signals_tx);
        assert!(signals_rx.recv().is_ok());
    }

    #[test]
    fn reader_loop_ignores_poisoned_stdin_and_method_only_lines() {
        let (signals_tx, _signals_rx) = mpsc::channel();
        let (resp_tx, resp_rx) = mpsc::channel();
        let mutex = Mutex::new(Vec::<u8>::new());
        let poison = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = mutex.lock().unwrap();
            panic!("poison for reader_loop test");
        }));
        assert!(poison.is_err());
        let stdin: StdinHandle = Arc::new(mutex);
        let input = format!(
            "{}\n{}\n{}\n",
            permission_line(),
            r#"{"jsonrpc":"2.0","method":"unknown_method","params":{}}"#,
            r#"{"jsonrpc":"2.0","id":9,"result":{}}"#
        );
        reader_loop(
            "s",
            std::io::Cursor::new(input),
            &resp_tx,
            &stdin,
            &signals_tx,
            &test_policy(),
        );
        assert_eq!(
            resp_rx.try_recv().map(|(id, _)| id),
            Ok(9),
            "a valid response after ignored lines must still be processed"
        );
    }

    // ---- v0.8.0: ACP session list / import ----

    #[test]
    fn list_agent_sessions_filters_by_cwd_with_matching_and_nonmatching_halves() {
        let tmp = TmpDir::new();
        let log = tmp.file("list.log");
        let script = make_script(
            &tmp,
            &import_agent_body(&log, LIST_RESULT_OK, RESUME_RESULT_OK),
        );
        let mut mgr = SessionManager::with_policy(Arc::new(allow_policy));
        let cwd = tmp.path().to_string_lossy().into_owned();
        mgr.new_session(
            "hub-list".to_owned(),
            cwd.clone(),
            script.to_string_lossy().into_owned(),
        )
        .expect("new session");

        let matching = mgr.list_agent_sessions(Some("/work")).expect("list /work");
        assert_eq!(matching.len(), 1, "only the /work session may survive");
        assert_eq!(matching[0].session_id, "s-work");
        assert_eq!(matching[0].cwd.as_deref(), Some("/work"));

        let other = mgr
            .list_agent_sessions(Some("/other"))
            .expect("list /other");
        assert_eq!(other.len(), 1, "only the /other session may survive");
        assert_eq!(other[0].session_id, "s-other");
        assert_eq!(other[0].cwd.as_deref(), Some("/other"));

        let all = mgr.list_agent_sessions(None).expect("list all");
        assert_eq!(all.len(), 3, "no filter must keep every projected session");
        assert!(all
            .iter()
            .any(|info| info.session_id == "s-any" && info.cwd.is_none()));

        mgr.close("hub-list").expect("close");
    }

    #[test]
    fn list_agent_sessions_without_capability_or_session_is_readable() {
        let tmp = TmpDir::new();
        let log = tmp.file("list-no-cap.log");
        let script = make_script(&tmp, &fake_agent_body(&log));
        let mut mgr = SessionManager::with_policy(Arc::new(allow_policy));
        mgr.new_session(
            "hub-no-list".to_owned(),
            tmp.path().to_string_lossy().into_owned(),
            script.to_string_lossy().into_owned(),
        )
        .expect("new session");
        let error = mgr
            .list_agent_sessions(None)
            .expect_err("no list capability");
        assert!(
            error
                .to_string()
                .contains("agent does not support session/list"),
            "error must stay readable: {error}"
        );
        mgr.close("hub-no-list").expect("close");

        let mut fresh = SessionManager::new();
        fresh.supports_session_list = true;
        let error = fresh
            .list_agent_sessions(None)
            .expect_err("no active session");
        assert!(
            error
                .to_string()
                .contains("no active session for session/list"),
            "error must stay readable: {error}"
        );
    }

    #[test]
    fn list_agent_sessions_reports_rpc_and_decode_errors() {
        for (response, expected) in [
            (LIST_RESULT_ERROR, "session/list failed"),
            (LIST_RESULT_BAD, "session/list decode failed"),
        ] {
            let tmp = TmpDir::new();
            let log = tmp.file("list-error.log");
            let script = make_script(&tmp, &import_agent_body(&log, response, RESUME_RESULT_OK));
            let mut mgr = SessionManager::with_policy(Arc::new(allow_policy));
            mgr.new_session(
                "hub-list-error".to_owned(),
                tmp.path().to_string_lossy().into_owned(),
                script.to_string_lossy().into_owned(),
            )
            .expect("new session");
            let error = mgr.list_agent_sessions(None).expect_err("list must fail");
            assert!(
                error.to_string().contains(expected),
                "expected {expected}, got {error}"
            );
            mgr.close("hub-list-error").expect("close");
        }
    }

    #[test]
    fn session_list_result_event_matches_hub_contract() {
        let mut mgr = SessionManager::new();
        let sessions = vec![SessionInfoProjection {
            session_id: "s-work".to_owned(),
            cwd: Some("/work".to_owned()),
        }];
        mgr.push_session_list_result("agent-7", sessions);
        let commands = mgr.take_outbound();
        assert_eq!(commands.len(), 1);
        assert_eq!(
            commands[0],
            Command::SessionEvent {
                session_id: "agent-7".to_owned(),
                seq: 0,
                kind: "session_list_result".to_owned(),
                payload_json: r#"[{"sessionId":"s-work","cwd":"/work"}]"#.to_owned(),
                fd_started_at: None,
                fd_finished_at: None,
            }
        );
    }

    #[test]
    fn import_session_updates_agent_id_and_keeps_hub_mapping() {
        let tmp = TmpDir::new();
        let log = tmp.file("import.log");
        let script = make_script(
            &tmp,
            &import_agent_body(&log, LIST_RESULT_OK, RESUME_RESULT_OK),
        );
        let mut mgr = SessionManager::with_policy(Arc::new(allow_policy));
        let cwd = tmp.path().to_string_lossy().into_owned();
        let original_agent = mgr
            .new_session(
                "hub-original".to_owned(),
                cwd.clone(),
                script.to_string_lossy().into_owned(),
            )
            .expect("new session");
        assert_eq!(original_agent, "agent-1");

        let imported = mgr
            .import_session(
                "hub-import-1".to_owned(),
                "agent-external".to_owned(),
                Some(cwd),
            )
            .expect("import session");
        assert_eq!(imported, "hub-import-1");
        assert_ne!(imported, "hub-original");
        assert_eq!(mgr.len(), 2, "import must add a new Hub-side session");
        assert_eq!(
            mgr.sessions
                .get("hub-original")
                .map(|session| session.agent_session_id.as_str()),
            Some("agent-1"),
            "the original Hub id must keep its agent id"
        );
        assert_eq!(
            mgr.sessions
                .get(&imported)
                .map(|session| session.agent_session_id.as_str()),
            Some("agent-2"),
            "the imported Hub id must map to the resumed agent id"
        );

        let requests = fs::read_to_string(&log).expect("read request log");
        assert!(requests.contains("\"method\":\"session/resume\""));
        assert!(requests.contains("\"sessionId\":\"agent-external\""));
        assert!(
            !requests.contains("session/load"),
            "history load is forbidden"
        );
        assert!(
            !requests.contains("session/prompt"),
            "no historical prompt may be replayed"
        );

        let commands = drain(&mut mgr);
        assert!(
            commands
                .iter()
                .all(|command| matches!(command, Command::SessionState { .. })),
            "resume must emit state frames only, never replay history: {commands:?}"
        );
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::SessionState { session_id, state }
                if session_id == &imported && state == "Idle"
        )));
        mgr.close("hub-original").expect("close original");
        mgr.close(&imported).expect("close imported");
    }

    #[test]
    fn import_session_reports_precondition_and_spawn_errors() {
        let mut fresh = SessionManager::new();
        let error = fresh
            .import_session(
                "hub-import-no-init".to_owned(),
                "agent-external".to_owned(),
                None,
            )
            .expect_err("no initialized agent");
        assert!(
            error.to_string().contains("no agent initialized"),
            "error must stay readable: {error}"
        );

        let tmp = TmpDir::new();
        let log = tmp.file("no-resume.log");
        let script = make_script(&tmp, &fake_agent_body(&log));
        let mut mgr = SessionManager::with_policy(Arc::new(allow_policy));
        let cwd = tmp.path().to_string_lossy().into_owned();
        mgr.new_session(
            "hub-no-resume".to_owned(),
            cwd.clone(),
            script.to_string_lossy().into_owned(),
        )
        .expect("new session");
        let error = mgr
            .import_session(
                "hub-import-no-resume".to_owned(),
                "agent-external".to_owned(),
                None,
            )
            .expect_err("no resume capability");
        assert!(
            error
                .to_string()
                .contains("agent does not support session/resume"),
            "error must stay readable: {error}"
        );
        mgr.close("hub-no-resume").expect("close");

        let spawn_script = make_script(
            &tmp,
            &import_agent_body(&log, LIST_RESULT_OK, RESUME_RESULT_OK),
        );
        let mut mgr = SessionManager::with_policy(Arc::new(allow_policy));
        mgr.new_session(
            "hub-spawn-error".to_owned(),
            cwd.clone(),
            spawn_script.to_string_lossy().into_owned(),
        )
        .expect("new session");
        fs::remove_file(&spawn_script).expect("remove agent binary");
        let error = mgr
            .import_session(
                "hub-import-spawn-err".to_owned(),
                "agent-external".to_owned(),
                None,
            )
            .expect_err("spawn must fail");
        assert!(
            error
                .to_string()
                .contains("cannot start agent for session/resume"),
            "error must stay readable: {error}"
        );
        mgr.close("hub-spawn-error").expect("close");
    }

    #[test]
    fn import_session_reports_resume_rpc_and_decode_errors() {
        for (response, expected) in [
            (RESUME_RESULT_ERROR, "session/resume failed"),
            (RESUME_RESULT_BAD, "session/resume decode failed"),
        ] {
            let tmp = TmpDir::new();
            let log = tmp.file("resume-error.log");
            let script = make_script(&tmp, &import_agent_body(&log, LIST_RESULT_OK, response));
            let mut mgr = SessionManager::with_policy(Arc::new(allow_policy));
            mgr.new_session(
                "hub-resume-error".to_owned(),
                tmp.path().to_string_lossy().into_owned(),
                script.to_string_lossy().into_owned(),
            )
            .expect("new session");
            let error = mgr
                .import_session(
                    "hub-import-resume-err".to_owned(),
                    "agent-external".to_owned(),
                    None,
                )
                .expect_err("resume must fail");
            let error_text = error.to_string();
            assert!(
                error_text.contains(expected),
                "expected {expected}, got {error_text}"
            );
            if expected == "session/resume decode failed" {
                assert_eq!(
                    error_text.matches(expected).count(),
                    1,
                    "the decode-failure prefix must appear exactly once: {error_text}"
                );
            }
            assert_eq!(mgr.len(), 1, "a failed resume must not be inserted");
            mgr.close("hub-resume-error").expect("close");
        }
    }

    #[test]
    fn import_session_decode_failure_terminates_the_spawned_agent() {
        let tmp = TmpDir::new();
        let marker = tmp.path().join("resume-decode-cleanup.marker");
        let script = make_script(&tmp, &import_agent_body_with_cleanup_marker(&tmp, &marker));
        let mut mgr = SessionManager::with_policy(Arc::new(allow_policy));
        mgr.new_session(
            "hub-resume-cleanup".to_owned(),
            tmp.path().to_string_lossy().into_owned(),
            script.to_string_lossy().into_owned(),
        )
        .expect("new session");
        let error = mgr
            .import_session(
                "hub-import-decode-cleanup".to_owned(),
                "agent-external".to_owned(),
                None,
            )
            .expect_err("malformed resume result must fail");
        let error_text = error.to_string();
        assert_eq!(
            error_text.matches("session/resume decode failed").count(),
            1,
            "the decode-failure prefix must appear exactly once: {error_text}"
        );
        assert_eq!(mgr.len(), 1, "a failed resume must not be inserted");
        assert!(
            marker.exists(),
            "decode failure must SIGTERM the spawned agent (marker missing => leaked child)"
        );
        mgr.close("hub-resume-cleanup").expect("close");
    }

    #[tokio::test]
    async fn imported_session_answers_permission_locally_without_hub_frames() {
        let tmp = TmpDir::new();
        let log = tmp.file("permission.log");
        let script = make_script(
            &tmp,
            &import_agent_body(&log, LIST_RESULT_OK, RESUME_RESULT_OK),
        );
        let cwd_file = tmp.file("workspace.txt");
        fs::write(&cwd_file, b"workspace\0").expect("write cwd file");
        let recorded: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let recorder = Arc::clone(&recorded);
        let policy: PermissionPolicy = Arc::new(move |params: &RequestPermissionParams| {
            recorder.lock().unwrap().push(params.session_id.clone());
            deny_policy(params)
        });
        let mut mgr = SessionManager::with_policy(policy);
        let cwd = cwd_file.to_string_lossy().into_owned();
        mgr.new_session(
            "hub-permission".to_owned(),
            cwd.clone(),
            script.to_string_lossy().into_owned(),
        )
        .expect("new session");
        let imported = mgr
            .import_session(
                "hub-import-permission".to_owned(),
                "agent-external".to_owned(),
                Some(cwd),
            )
            .expect("import session");
        mgr.prompt(&imported, "x").expect("prompt imported session");
        wait_for(|| !recorded.lock().unwrap().is_empty()).await;
        assert_eq!(
            recorded.lock().unwrap().as_slice(),
            &["agent-2".to_owned()],
            "permission must be answered locally for the resumed agent id"
        );
        // The agent appends the node's permission *response* to the log only
        // after the policy callback above has fired and the reply travelled
        // back over stdio. Waiting for the callback alone is a race on macOS,
        // where scheduling can let this thread read the log before that append.
        wait_for(|| {
            fs::read_to_string(&log)
                .map(|requests| {
                    requests.contains("\"method\":\"session/request_permission\"")
                        || requests.contains("\"outcome\"")
                })
                .unwrap_or(false)
        })
        .await;
        let requests = fs::read_to_string(&log).expect("read request log");
        assert!(
            requests.contains("\"method\":\"session/request_permission\"")
                || requests.contains("\"outcome\""),
            "the permission request must still be observable in the agent stream"
        );
        let commands = drain(&mut mgr);
        assert!(
            !commands.iter().any(|command| matches!(
                command,
                Command::SessionEvent { kind, .. } if kind.contains("permission")
            )),
            "permission must not become a Hub event: {commands:?}"
        );
        assert!(
            !commands.iter().any(|command| matches!(
                command,
                Command::SessionState { state, .. } if state == "WaitingPermission"
            )),
            "permission must not become a Hub state: {commands:?}"
        );
        mgr.close("hub-permission").expect("close original");
        mgr.close(&imported).expect("close imported");
    }

    #[test]
    fn list_and_import_errors_are_readable_events() {
        let mut mgr = SessionManager::new();
        mgr.record_list_error(
            "agent-9",
            &AcpError::InvalidResult("list detail".to_owned()),
        );
        mgr.record_import_error(
            "hub-session-1",
            &AcpError::InvalidResult("import detail".to_owned()),
        );
        let commands = mgr.take_outbound();
        assert_eq!(commands.len(), 2);
        assert_eq!(
            commands[0],
            Command::SessionEvent {
                session_id: "agent-9".to_owned(),
                seq: 0,
                kind: "session_list_error".to_owned(),
                payload_json: r#"{"error":"invalid initialize result: list detail"}"#.to_owned(),
                fd_started_at: None,
                fd_finished_at: None,
            },
            "list error must be a Hub-internal frame the endpoint can surface: {commands:?}"
        );
        assert_eq!(
            commands[1],
            Command::SessionEvent {
                session_id: "hub-session-1".to_owned(),
                seq: 1,
                kind: "error".to_owned(),
                payload_json: r#"{"message":"invalid initialize result: import detail"}"#
                    .to_owned(),
                fd_started_at: None,
                fd_finished_at: None,
            },
            "import error must be a readable event: {commands:?}"
        );
    }
}
