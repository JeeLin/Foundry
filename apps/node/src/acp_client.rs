use acp::{AcpEvent, AgentProbe, RegistryEntry, SessionSummary};
use protocol::{
    McpServerSettings, DEFAULT_INITIALIZE_TIMEOUT_MS, INITIALIZE, PROBE_FAILED, PROBE_NOT_FOUND,
    PROBE_READY, PROTOCOL_VERSION, SESSION_LIST, SESSION_NEW, SESSION_PROMPT, SESSION_RESUME,
    SESSION_SET_CONFIG_OPTION, SESSION_SET_MODEL,
};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

static REQUEST_ID: AtomicU64 = AtomicU64::new(1);

/// How many agent output lines may wait for the request loop. A bounded queue
/// keeps a chatty agent from growing node memory without limit; a full queue
/// blocks the reader thread, which in turn backpressures the agent's stdout.
const OUTPUT_QUEUE_LINES: usize = 256;

/// How long Drop waits for the reader thread before giving up on it. A child
/// process spawned by the agent can inherit its stdout pipe and keep it open
/// long after the agent itself exited, so the join must not be unbounded.
const READER_JOIN_TIMEOUT: Duration = Duration::from_secs(1);

/// Deadline for one ACP request after the handshake. The handshake has its own
/// protocol-level timeout, but a wedged agent must not hang the node either.
const ACP_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

/// A prompt streams for as long as the agent works, so it gets a longer
/// deadline than a control request.
const PROMPT_TIMEOUT: Duration = Duration::from_secs(600);

fn output_queue() -> (mpsc::SyncSender<String>, mpsc::Receiver<String>) {
    mpsc::sync_channel(OUTPUT_QUEUE_LINES)
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct RpcRequest {
    pub jsonrpc: String,
    pub id: u64,
    pub method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Value>,
}

impl RpcRequest {
    pub fn new(method: &str, params: Option<serde_json::Value>) -> Self {
        Self {
            jsonrpc: "2.0".to_string(),
            id: REQUEST_ID.fetch_add(1, Ordering::Relaxed),
            method: method.to_string(),
            params,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct RpcResponse {
    pub jsonrpc: String,
    pub id: u64,
    #[serde(default)]
    pub result: Option<serde_json::Value>,
    #[serde(default)]
    pub error: Option<RpcError>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

/// Forwards agent output lines to the request loop. A read error is sent as a
/// `!`-prefixed line so the waiting request can surface it; the loop stops once
/// the receiver is gone or the stream ends.
fn pump(mut reader: impl BufRead, sender: mpsc::SyncSender<String>) {
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => return,
            Ok(_) => {
                if sender.send(line).is_err() {
                    return;
                }
            }
            Err(error) => {
                if sender.send(format!("!{error}")).is_err() {
                    return;
                }
                return;
            }
        }
    }
}

/// One ACP agent process with a persistent stdout reader. Keeping the reader
/// alive for the whole process is what allows more than one request per agent:
/// taking `ChildStdout` per request loses it after the first call.
pub struct AcpProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: mpsc::Receiver<String>,
    reader: Option<thread::JoinHandle<()>>,
    initialized: bool,
}

impl AcpProcess {
    pub fn start(bin: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        Self::start_with_env(
            bin,
            &[],
            &[],
            bin.parent().unwrap_or_else(|| Path::new(".")),
        )
    }

    /// Starts the agent with extra environment variables. Session-start
    /// provider credentials and skill paths are delivered this way, so they
    /// reach the agent without ever being persisted on the node.
    pub fn start_with_env(
        bin: &Path,
        args: &[String],
        env: &[(String, String)],
        cwd: &Path,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        // ETXTBSY (os error 26) can race with a concurrent fork that inherited
        // the write handle of a freshly written executable; retry briefly.
        let mut attempts = 0;
        let mut child = loop {
            let mut command = Command::new(bin);
            command
                .args(args)
                .current_dir(cwd)
                .envs(
                    env.iter()
                        .map(|(key, value)| (key.as_str(), value.as_str())),
                )
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            match command.spawn() {
                Ok(child) => break child,
                Err(error) if attempts < 20 && error.raw_os_error() == Some(26) => {
                    attempts += 1;
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => return Err(error.into()),
            }
        };
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let (sender, lines) = output_queue();
        let reader =
            stdout.map(|stdout| thread::spawn(move || pump(BufReader::new(stdout), sender)));
        Ok(Self {
            child,
            stdin,
            lines,
            reader,
            initialized: false,
        })
    }

    pub fn initialize(&mut self) -> Result<RpcResponse, Box<dyn std::error::Error>> {
        let request = RpcRequest::new(
            INITIALIZE,
            Some(serde_json::json!({
                "protocolVersion": PROTOCOL_VERSION,
                "clientCapabilities": {},
            })),
        );
        let value = self.request(
            &request,
            Duration::from_millis(DEFAULT_INITIALIZE_TIMEOUT_MS),
        )?;
        let response: RpcResponse = serde_json::from_value(value)?;
        if response.error.is_some() {
            return Ok(response);
        }
        let version = response
            .result
            .as_ref()
            .and_then(|result| result.get("protocolVersion"))
            .and_then(serde_json::Value::as_u64)
            .ok_or("agent did not report a protocol version")?;
        if version != PROTOCOL_VERSION {
            return Err(format!("unsupported ACP protocol version {version}").into());
        }
        // Only a handshake that passed the version check counts as done, so a
        // rejected version is retried instead of being skipped later.
        self.initialized = true;
        Ok(response)
    }

    /// Whether the agent process already exited. The owner uses this to drop
    /// dead sessions instead of keeping their process handles forever.
    pub fn has_exited(&mut self) -> bool {
        // An error means the child can no longer be waited on (it was reaped
        // elsewhere), so it is gone as well; only Ok(None) means still running.
        !matches!(self.child.try_wait(), Ok(None))
    }

    fn ensure_initialized(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        if self.initialized {
            return Ok(());
        }
        let response = self.initialize()?;
        match response.error {
            Some(error) => Err(format!("initialize failed: {}", error.message).into()),
            None => Ok(()),
        }
    }

    pub fn session_list(
        &mut self,
        cwd: &str,
    ) -> Result<Vec<SessionSummary>, Box<dyn std::error::Error>> {
        self.ensure_initialized()?;
        // Agents reject a bare session/list: the ACP schema gives `cwd` no
        // default, so it must always be sent.
        let rpc = self.call(SESSION_LIST, Some(serde_json::json!({ "cwd": cwd })))?;
        if let Some(error) = rpc.error {
            return Err(format!("session/list failed: {}", error.message).into());
        }
        let sessions = rpc
            .result
            .and_then(|value| value.get("sessions").cloned())
            .ok_or("agent did not return a sessions list")?;
        let Some(rows) = sessions.as_array() else {
            return Err("agent returned a sessions field that is not a list".into());
        };
        // One malformed entry must not cost the whole list: keep the rows that
        // parse and report the rest by index.
        let mut parsed = Vec::new();
        let mut skipped = Vec::new();
        for (index, row) in rows.iter().enumerate() {
            match serde_json::from_value::<SessionSummary>(row.clone()) {
                Ok(session) => parsed.push(session),
                Err(error) => skipped.push(format!("#{index}: {error}")),
            }
        }
        if !skipped.is_empty() {
            tracing::warn!(skipped = skipped.join("; "), "skipped malformed sessions");
        }
        Ok(parsed)
    }

    pub fn session_new(
        &mut self,
        cwd: &str,
        mcp_servers: &[McpServerSettings],
        meta: Option<&serde_json::Value>,
    ) -> Result<RpcResponse, Box<dyn std::error::Error>> {
        self.ensure_initialized()?;
        let mut params = serde_json::Map::new();
        params.insert("cwd".to_string(), serde_json::json!(cwd));
        params.insert(
            "mcpServers".to_string(),
            serde_json::json!(mcp_servers
                .iter()
                .map(|server| serde_json::json!({
                    "name": server.name,
                    "command": server.command,
                    "args": server.args,
                }))
                .collect::<Vec<_>>()),
        );
        if let Some(meta) = meta {
            params.insert("_meta".to_string(), meta.clone());
        }
        self.call(SESSION_NEW, Some(serde_json::Value::Object(params)))
    }

    pub fn session_resume(
        &mut self,
        session_id: &str,
        cwd: &str,
        meta: Option<&serde_json::Value>,
    ) -> Result<RpcResponse, Box<dyn std::error::Error>> {
        self.ensure_initialized()?;
        let mut params = serde_json::Map::new();
        params.insert("sessionId".to_string(), serde_json::json!(session_id));
        params.insert("cwd".to_string(), serde_json::json!(cwd));
        if let Some(meta) = meta {
            params.insert("_meta".to_string(), meta.clone());
        }
        self.call(SESSION_RESUME, Some(serde_json::Value::Object(params)))
    }

    pub fn session_set_model(
        &mut self,
        session_id: &str,
        model_id: &str,
    ) -> Result<RpcResponse, Box<dyn std::error::Error>> {
        self.ensure_initialized()?;
        let params = serde_json::json!({ "sessionId": session_id, "modelId": model_id });
        self.call(SESSION_SET_MODEL, Some(params))
    }

    pub fn session_set_config_option(
        &mut self,
        session_id: &str,
        config_id: &str,
        value: &str,
    ) -> Result<RpcResponse, Box<dyn std::error::Error>> {
        self.ensure_initialized()?;
        let params = serde_json::json!({
            "sessionId": session_id,
            "configId": config_id,
            "value": value,
        });
        self.call(SESSION_SET_CONFIG_OPTION, Some(params))
    }

    /// One request/response round trip, parsed into its RPC envelope. A
    /// transport failure is an `Err`; an agent-level error stays in the
    /// envelope so each caller can decide how to report it.
    fn call(
        &mut self,
        method: &str,
        params: Option<serde_json::Value>,
    ) -> Result<RpcResponse, Box<dyn std::error::Error>> {
        let value = self.request(&RpcRequest::new(method, params), ACP_REQUEST_TIMEOUT)?;
        Ok(serde_json::from_value(value)?)
    }

    fn request(
        &mut self,
        request: &RpcRequest,
        timeout: Duration,
    ) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        self.request_streaming(request, timeout, &mut |_| {})
    }

    /// Sends one request and feeds every `session/update` notification the
    /// agent emits before the matching response into `on_event`.
    pub fn request_streaming(
        &mut self,
        request: &RpcRequest,
        timeout: Duration,
        on_event: &mut dyn FnMut(AcpEvent),
    ) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        self.request_streaming_with(request, timeout, on_event, &mut |_, _| None, &mut |_| {})
    }

    /// Answers an agent-initiated `session/request_permission` call when
    /// `value` is one. Returns true when the line was consumed.
    fn handle_agent_request(
        &mut self,
        value: &serde_json::Value,
        on_request: &mut dyn FnMut(u64, &serde_json::Value) -> Option<serde_json::Value>,
    ) -> Result<bool, Box<dyn std::error::Error>> {
        let id = value.get("id").and_then(serde_json::Value::as_u64);
        let method = value
            .get("method")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        if method != "session/request_permission" {
            return Ok(false);
        }
        let params = value.get("params").cloned().unwrap_or_default();
        if let Some(reply) = on_request(id.unwrap_or(0), &params) {
            let mut payload = reply.as_object().cloned().unwrap_or_default();
            payload.insert(
                "jsonrpc".to_string(),
                serde_json::Value::String("2.0".to_string()),
            );
            payload.insert("id".to_string(), serde_json::Value::from(id.unwrap_or(0)));
            let encoded = serde_json::to_string(&serde_json::Value::Object(payload))?;
            let stdin = self.stdin.as_mut().ok_or("agent stdin is unavailable")?;
            stdin.write_all(encoded.as_bytes())?;
            stdin.write_all(b"\n")?;
            stdin.flush()?;
        }
        Ok(true)
    }

    fn request_streaming_with(
        &mut self,
        request: &RpcRequest,
        timeout: Duration,
        on_event: &mut dyn FnMut(AcpEvent),
        on_request: &mut dyn FnMut(u64, &serde_json::Value) -> Option<serde_json::Value>,
        on_plan: &mut dyn FnMut(&serde_json::Value),
    ) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        let stdin = self.stdin.as_mut().ok_or("agent stdin is unavailable")?;
        let payload = serde_json::to_string(request)?;
        stdin.write_all(payload.as_bytes())?;
        stdin.write_all(b"\n")?;
        stdin.flush()?;
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            // recv_timeout(0) is try_recv: an agent that keeps emitting
            // unmatched lines would otherwise never let the deadline fire.
            if remaining.is_zero() {
                return Err("agent response timed out".into());
            }
            let line = match self.lines.recv_timeout(remaining) {
                Ok(line) => line,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return Err("agent response timed out".into());
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("agent closed its output".into());
                }
            };
            if let Some(error) = line.strip_prefix('!') {
                return Err(format!("agent output error: {error}").into());
            }
            if line.trim().is_empty() {
                continue;
            }
            let value: serde_json::Value = serde_json::from_str(&line)?;
            let id = value.get("id").and_then(serde_json::Value::as_u64);
            if id == Some(request.id) {
                return Ok(value);
            }
            if self.handle_agent_request(&value, on_request)? {
                continue;
            }
            if id.is_none()
                && value.get("method").and_then(serde_json::Value::as_str) == Some("session/update")
            {
                // ACP wraps the update inside params.update alongside sessionId.
                let update = value
                    .get("params")
                    .and_then(|params| params.get("update"))
                    .or_else(|| value.get("params"));
                if let Some(update) = update {
                    on_plan(update);
                    if let Some(event) = acp::project_update(update) {
                        on_event(event);
                    }
                }
            }
            // Notifications and responses to other ids are not ours; keep
            // reading until the matching response arrives or time runs out.
        }
    }

    /// Sends `session/prompt` and streams each projected update through the
    /// callback. Returns the RPC envelope once the agent reports completion.
    #[cfg(test)]
    pub fn session_prompt(
        &mut self,
        session_id: &str,
        prompt: &str,
        on_event: &mut dyn FnMut(AcpEvent),
        on_request: &mut dyn FnMut(u64, &serde_json::Value) -> Option<serde_json::Value>,
    ) -> Result<RpcResponse, Box<dyn std::error::Error>> {
        self.session_prompt_with_plan(session_id, prompt, on_event, on_request, &mut |_| {})
    }

    /// Sends `session/prompt` and also forwards every raw ACP session update
    /// to `on_plan` so the caller can report plan snapshots while the turn is
    /// still running.
    #[cfg(test)]
    pub fn session_prompt_with_plan(
        &mut self,
        session_id: &str,
        prompt: &str,
        on_event: &mut dyn FnMut(AcpEvent),
        on_request: &mut dyn FnMut(u64, &serde_json::Value) -> Option<serde_json::Value>,
        on_plan: &mut dyn FnMut(&serde_json::Value),
    ) -> Result<RpcResponse, Box<dyn std::error::Error>> {
        self.session_prompt_with_plan_and_content(
            session_id,
            vec![serde_json::json!({ "type": "text", "text": prompt })],
            on_event,
            on_request,
            on_plan,
        )
    }

    /// Same as [`session_prompt_with_plan`], with a pre-built ACP prompt content
    /// block array so text and uploaded attachments travel in one prompt turn.
    pub fn session_prompt_with_plan_and_content(
        &mut self,
        session_id: &str,
        prompt: Vec<serde_json::Value>,
        on_event: &mut dyn FnMut(AcpEvent),
        on_request: &mut dyn FnMut(u64, &serde_json::Value) -> Option<serde_json::Value>,
        on_plan: &mut dyn FnMut(&serde_json::Value),
    ) -> Result<RpcResponse, Box<dyn std::error::Error>> {
        self.ensure_initialized()?;
        let params = serde_json::json!({
            "sessionId": session_id,
            "prompt": prompt,
        });
        let request = RpcRequest::new(SESSION_PROMPT, Some(params));
        let value =
            self.request_streaming_with(&request, PROMPT_TIMEOUT, on_event, on_request, on_plan)?;
        Ok(serde_json::from_value(value)?)
    }
}

/// PIDs whose `ppid` chain (under `proc_root`) leads to `root_pid`.
/// Linux agents like `opencode acp` spawn helper servers that call `setsid`,
/// so killing only the direct child would orphan the grandchild forever.
#[cfg(target_os = "linux")]
fn descendant_pids(proc_root: &Path, root_pid: u32) -> Vec<u32> {
    let mut pairs = Vec::new();
    let Ok(entries) = std::fs::read_dir(proc_root) else {
        return Vec::new();
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|text| text.parse::<u32>().ok()) else {
            continue;
        };
        if pid == root_pid {
            continue;
        }
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        // The comm field is parenthesised and may contain spaces or `)`;
        // fields after the last `)` start with `state ppid`.
        let Some(rest) = stat.rsplit_once(')').map(|(_, tail)| tail.trim()) else {
            continue;
        };
        let mut fields = rest.split_whitespace();
        fields.next();
        if let Some(ppid) = fields.next().and_then(|value| value.parse::<u32>().ok()) {
            pairs.push((pid, ppid));
        }
    }
    let mut found = Vec::new();
    let mut frontier = vec![root_pid];
    while !frontier.is_empty() {
        let mut next = Vec::new();
        for (pid, ppid) in &pairs {
            if frontier.contains(ppid) && !found.contains(pid) && !next.contains(pid) {
                found.push(*pid);
                next.push(*pid);
            }
        }
        frontier = next;
    }
    found
}

#[cfg(target_os = "linux")]
fn kill_descendants(root_pid: u32) {
    let descendants = descendant_pids(Path::new("/proc"), root_pid);
    for pid in descendants.iter().rev() {
        // SAFETY: `pid` came from /proc and was a child of our own child;
        // an already-exited pid simply yields ESRCH which is ignored.
        unsafe { libc::kill(*pid as libc::pid_t, libc::SIGKILL) };
    }
}

impl Drop for AcpProcess {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        kill_descendants(self.child.id());
        drop(self.stdin.take());
        if let Err(error) = self.child.kill() {
            tracing::error!(%error, "acp: failed to stop agent process");
        }
        if let Err(error) = self.child.wait() {
            tracing::error!(%error, "acp: failed to reap agent process");
        }
        if let Some(reader) = self.reader.take() {
            let deadline = Instant::now() + READER_JOIN_TIMEOUT;
            while !reader.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(10));
            }
            if !reader.is_finished() {
                // The reader is still blocked on a pipe held open by a
                // grandchild; detaching the thread is better than hanging exit.
                tracing::warn!("acp: agent output reader did not stop in time");
            } else if reader.join().is_err() {
                tracing::error!("acp: agent output reader panicked");
            }
        }
    }
}

/// Result of probing one registry entry: the ACP initialize verdict plus any
/// sessions the agent listed and any error worth showing to the user.
pub struct EntryScan {
    pub probe: AgentProbe,
    pub sessions: Vec<SessionSummary>,
    pub error: Option<String>,
}

fn probe(id: &str, name: &str, status: &str, node: &str, reason: Option<String>) -> AgentProbe {
    AgentProbe {
        id: id.to_string(),
        name: name.to_string(),
        status: status.to_string(),
        fd_node: node.to_string(),
        fd_reason: reason,
    }
}

/// EntryScan for an entry that cannot run: no binary path, or a path that is
/// not a file. Both cases show the same not-found verdict to the user.
fn not_found(entry: &RegistryEntry, node: &str) -> EntryScan {
    EntryScan {
        probe: probe(
            &entry.id,
            &entry.name,
            PROBE_NOT_FOUND,
            node,
            Some("未找到可执行文件（普通 CLI 需 ACP 包装器，或手动填 bin）".to_string()),
        ),
        sessions: Vec::new(),
        error: None,
    }
}

/// EntryScan for an entry that exists but cannot be used: the process failed
/// to start, the handshake failed, or the agent rejected the handshake.
fn failed(entry: &RegistryEntry, node: &str, reason: Option<String>) -> EntryScan {
    EntryScan {
        probe: probe(&entry.id, &entry.name, PROBE_FAILED, node, reason),
        sessions: Vec::new(),
        error: None,
    }
}

/// The Hub's session list shows "when the node last saw this session alive".
/// Agents are not asked for a timestamp, so the node stamps its own clock.
pub fn now_unix_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or_default()
}

pub fn scan_entry(
    bin: Option<&Path>,
    args: &[String],
    entry: &RegistryEntry,
    node: &str,
    cwd: &str,
) -> EntryScan {
    let Some(bin) = bin.filter(|bin| bin.is_file()) else {
        return not_found(entry, node);
    };
    let mut process = match AcpProcess::start_with_env(bin, args, &[], Path::new(cwd)) {
        Ok(process) => process,
        Err(error) => return failed(entry, node, Some(error.to_string())),
    };
    match process.initialize() {
        Ok(response) if response.error.is_none() => {
            let mut sessions = Vec::new();
            let mut error = None;
            match process.session_list(cwd) {
                Ok(rows) => {
                    for mut session in rows {
                        session.fd_node = Some(node.to_string());
                        session.fd_agent = Some(entry.id.clone());
                        // This scan is the moment the node saw the session, so
                        // it is the freshest activity the Hub can show.
                        session.fd_updated_at = Some(now_unix_seconds());
                        sessions.push(session);
                    }
                }
                Err(list_error) => error = Some(list_error.to_string()),
            }
            EntryScan {
                probe: probe(&entry.id, &entry.name, PROBE_READY, node, None),
                sessions,
                error,
            }
        }
        Ok(response) => failed(entry, node, response.error.map(|error| error.message)),
        Err(error) => failed(entry, node, Some(error.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::atomic::AtomicUsize;

    static SCRIPT_ID: AtomicUsize = AtomicUsize::new(0);

    fn entry() -> RegistryEntry {
        RegistryEntry {
            id: "amp".to_string(),
            name: "Amp".to_string(),
            version: "0.13.0".to_string(),
            description: "ACP agent".to_string(),
            repository: "https://example.invalid/amp".to_string(),
            license: "Apache-2.0".to_string(),
            icon: "A".to_string(),
            distribution: "binary".to_string(),
            auth_methods: Vec::new(),
            fd_bin: String::new(),
            fd_args: Vec::new(),
        }
    }

    fn script(body: &str) -> std::path::PathBuf {
        let id = SCRIPT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("foundry-acp-{}-{id}.sh", std::process::id()));
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(body.as_bytes()).unwrap();
        drop(file);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    }

    /// Agent loop that echoes the request id in every response.
    fn looping_agent(handlers: &str) -> std::path::PathBuf {
        let body = format!(
            r#"#!/bin/sh
while read line; do
__READ_ID__
  case "$line" in
{handlers}
  esac
done
"#
        );
        script(&crate::test_support::with_read_id(&body))
    }

    /// Agent that answers exactly one request, echoing its id.
    fn one_shot(payload: &str) -> std::path::PathBuf {
        // The payload sits inside a shell double-quoted string.
        let payload = payload.replace('"', "\\\"");
        let body = format!(
            r#"#!/bin/sh
read line
__READ_ID__
printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,{payload}}}"
"#
        );
        script(&crate::test_support::with_read_id(&body))
    }

    const INIT_OK: &str = r#"    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;"#;
    const LIST_OK: &str = r#"    *'"session/list"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessions\":[]}}" ;;"#;

    #[test]
    fn rpc_request_uses_acp_method_names() {
        let request = RpcRequest::new(SESSION_LIST, None);
        assert_eq!(request.method, "session/list");
        assert_eq!(request.jsonrpc, "2.0");
    }

    #[test]
    fn missing_binary_is_not_found() {
        let scan = scan_entry(None, &[], &entry(), "devbox", "/tmp");
        assert_eq!(scan.probe.status, PROBE_NOT_FOUND);
        assert_eq!(scan.probe.fd_node, "devbox");
        assert!(scan.sessions.is_empty());
        let scan = scan_entry(
            Some(Path::new("missing-agent")),
            &[],
            &entry(),
            "devbox",
            "/tmp",
        );
        assert_eq!(scan.probe.status, PROBE_NOT_FOUND);
    }

    #[test]
    fn failed_start_is_reported() {
        let path = script("not executable\n");
        let result = scan_entry(Some(&path), &[], &entry(), "devbox", "/tmp");
        assert_eq!(result.probe.status, PROBE_FAILED);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn initialize_success_and_error_are_reported() {
        let ok = looping_agent(&format!("{INIT_OK}\n{LIST_OK}"));
        let err = looping_agent(
            r#"    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-1,\"message\":\"nope\"}}" ;;"#,
        );
        let scan = scan_entry(Some(&ok), &[], &entry(), "devbox", "/tmp");
        assert_eq!(scan.probe.status, PROBE_READY);
        assert!(scan.error.is_none());
        let failed = scan_entry(Some(&err), &[], &entry(), "devbox", "/tmp");
        assert_eq!(failed.probe.status, PROBE_FAILED);
        assert_eq!(failed.probe.fd_reason.as_deref(), Some("nope"));
        std::fs::remove_file(ok).unwrap();
        std::fs::remove_file(err).unwrap();
    }

    #[test]
    fn initialize_bad_json_is_reported() {
        let path = script("#!/bin/sh\nread line\nprintf '%s\\n' 'not-json'\n");
        let scan = scan_entry(Some(&path), &[], &entry(), "devbox", "/tmp");
        assert_eq!(scan.probe.status, PROBE_FAILED);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn request_timeout_is_a_hard_deadline_while_output_keeps_coming() {
        // The agent never stops emitting unmatched lines. Without the
        // deadline check the request would wait forever, so a five-second
        // wait for the result tells the two behaviors apart.
        // Huge lines keep the queue non-empty: parsing one takes longer than
        // producing the next, so the old code never saw an empty queue and
        // never reached its Timeout branch.
        let path = script(
            "#!/bin/sh\n\
             line=$(head -c 1048576 /dev/zero | tr '\\0' 'a')\n\
             while :; do printf '{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"text\":\"%s\"}}\\n' \"$line\"; done\n",
        );
        let mut process = AcpProcess::start(&path).unwrap();
        let (sender, receiver) = mpsc::channel();
        let started = Instant::now();
        std::thread::spawn(move || {
            let result = process
                .request(
                    &RpcRequest::new(SESSION_LIST, None),
                    Duration::from_millis(100),
                )
                .map_err(|error| error.to_string());
            sender.send(result).ok();
        });
        let error = receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("the request must honor its deadline while output keeps coming")
            .unwrap_err();
        assert!(error.contains("timed out"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(2));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn initialize_timeout_is_reported() {
        let path = script("#!/bin/sh\nread line\nsleep 3\n");
        let scan = scan_entry(Some(&path), &[], &entry(), "devbox", "/tmp");
        assert_eq!(scan.probe.status, PROBE_FAILED);
        assert!(scan
            .probe
            .fd_reason
            .as_deref()
            .unwrap()
            .contains("timed out"));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn unsupported_protocol_version_is_rejected() {
        let path = one_shot(r#""result":{"protocolVersion":99}"#);
        let scan = scan_entry(Some(&path), &[], &entry(), "devbox", "/tmp");
        assert_eq!(scan.probe.status, PROBE_FAILED);
        assert!(scan
            .probe
            .fd_reason
            .as_deref()
            .unwrap()
            .contains("unsupported ACP protocol version"));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn missing_protocol_version_is_rejected() {
        let path = one_shot(r#""result":{}"#);
        let scan = scan_entry(Some(&path), &[], &entry(), "devbox", "/tmp");
        assert_eq!(scan.probe.status, PROBE_FAILED);
        assert!(scan
            .probe
            .fd_reason
            .as_deref()
            .unwrap()
            .contains("did not report a protocol version"));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn session_list_parses_sessions_and_requires_the_field() {
        let path = looping_agent(&format!(
            "{INIT_OK}\n    *'\"session/list\"'*) printf '%s\\n' \"{{\\\"jsonrpc\\\":\\\"2.0\\\",\\\"id\\\":$id,\\\"result\\\":{{\\\"sessions\\\":[{{\\\"id\\\":\\\"s1\\\",\\\"title\\\":\\\"t\\\",\\\"cwd\\\":\\\"/tmp\\\"}}]}}}}\" ;;"
        ));
        let scan = scan_entry(Some(&path), &[], &entry(), "devbox", "/tmp");
        assert_eq!(scan.sessions.len(), 1);
        assert_eq!(scan.sessions[0].id, "s1");
        assert_eq!(scan.sessions[0].fd_agent.as_deref(), Some("amp"));
        assert_eq!(scan.sessions[0].fd_node.as_deref(), Some("devbox"));
        std::fs::remove_file(path).unwrap();

        let empty = looping_agent(&format!(
            "{INIT_OK}\n    *'\"session/list\"'*) printf '%s\\n' \"{{\\\"jsonrpc\\\":\\\"2.0\\\",\\\"id\\\":$id,\\\"result\\\":{{}}}}\" ;;"
        ));
        let scan = scan_entry(Some(&empty), &[], &entry(), "devbox", "/tmp");
        assert_eq!(scan.probe.status, PROBE_READY);
        assert!(scan
            .error
            .as_deref()
            .unwrap()
            .contains("did not return a sessions list"));
        std::fs::remove_file(empty).unwrap();
    }

    #[test]
    fn session_list_accepts_acp_session_ids_and_skips_malformed_rows() {
        let path = looping_agent(&format!(
            "{INIT_OK}\n{}",
            r#"    *'"session/list"'*) printf '%s\n' '{"jsonrpc":"2.0","id":'"$id"',"result":{"sessions":[{"sessionId":"ses_1","cwd":"/tmp","title":"t"},{"title":"no id"}]}}' ;;"#
        ));
        let mut process = AcpProcess::start(&path).unwrap();
        // ACP names the id `sessionId`; one bad row is skipped, not fatal.
        let sessions = process.session_list("/tmp").unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].id, "ses_1");
        std::fs::remove_file(path).unwrap();

        let path = looping_agent(&format!(
            "{INIT_OK}\n{}",
            r#"    *'"session/list"'*) printf '%s\n' '{"jsonrpc":"2.0","id":'"$id"',"result":{"sessions":{}}}' ;;"#
        ));
        let mut process = AcpProcess::start(&path).unwrap();
        let error = process.session_list("/tmp").unwrap_err();
        assert!(error.to_string().contains("not a list"));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn two_requests_share_one_process_and_skip_notifications() {
        let path = looping_agent(&format!(
            r#"{INIT_OK}
    *'"session/list"'*) printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{}}}}' ; printf '%s\n' '{{"jsonrpc":"2.0","id":999,"result":{{}}}}' ; printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"sessions\":[]}}}}" ;;"#
        ));
        let mut process = AcpProcess::start(&path).unwrap();
        assert!(process.initialize().unwrap().error.is_none());
        assert!(process.session_list("/tmp").unwrap().is_empty());
        // A second request on the same process still works.
        assert!(process.session_list("/tmp").unwrap().is_empty());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn session_set_model_and_config_option_use_acp_methods() {
        let log = std::env::temp_dir().join(format!(
            "fdnode-session-set-model-{}.log",
            std::process::id()
        ));
        let log_text = log.display().to_string();
        let path = looping_agent(&format!(
            "{INIT_OK}\n    *'\"session/set_model\"'*) printf '%s\\n' \"$line\" >> \"{log_text}\"; printf '%s\\n' \"{{\\\"jsonrpc\\\":\\\"2.0\\\",\\\"id\\\":$id,\\\"result\\\":{{}}}}\" ;;\n    *'\"session/set_config_option\"'*) printf '%s\\n' \"$line\" >> \"{log_text}\"; printf '%s\\n' \"{{\\\"jsonrpc\\\":\\\"2.0\\\",\\\"id\\\":$id,\\\"result\\\":{{}}}}\" ;;"
        ));
        let mut process = AcpProcess::start(&path).unwrap();
        assert!(process
            .session_set_model("s1", "m2")
            .unwrap()
            .error
            .is_none());
        assert!(process
            .session_set_config_option("s1", "model", "m3")
            .unwrap()
            .error
            .is_none());
        let requests = std::fs::read_to_string(&log).unwrap();
        assert!(requests.contains("\"session/set_model\""), "{requests}");
        assert!(requests.contains("\"modelId\":\"m2\""), "{requests}");
        assert!(
            requests.contains("\"session/set_config_option\""),
            "{requests}"
        );
        assert!(requests.contains("\"configId\":\"model\""), "{requests}");
        assert!(requests.contains("\"value\":\"m3\""), "{requests}");
        std::fs::remove_file(log).unwrap();
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn session_resume_works_and_reports_errors() {
        let path = looping_agent(&format!(
            "{INIT_OK}\n    *'\"session/resume\"'*) printf '%s\\n' \"{{\\\"jsonrpc\\\":\\\"2.0\\\",\\\"id\\\":$id,\\\"result\\\":{{\\\"sessionId\\\":\\\"s1\\\"}}}}\" ;;"
        ));
        let mut process = AcpProcess::start(&path).unwrap();
        let response = process.session_resume("s1", "/tmp", None).unwrap();
        assert!(response.result.is_some());
        std::fs::remove_file(path).unwrap();
    }

    /// Endless agent output: counts every line handed to the pump.
    struct CountingReader {
        remaining: usize,
        reads: std::sync::Arc<AtomicUsize>,
    }

    impl std::io::Read for CountingReader {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            if self.remaining == 0 {
                return Ok(0);
            }
            self.remaining -= 1;
            self.reads.fetch_add(1, Ordering::SeqCst);
            buffer[..2].copy_from_slice(b"x\n");
            Ok(2)
        }
    }

    #[test]
    fn pump_blocks_on_a_full_output_queue_instead_of_growing() {
        let total = OUTPUT_QUEUE_LINES * 4;
        let reads = std::sync::Arc::new(AtomicUsize::new(0));
        let reader = CountingReader {
            remaining: total,
            reads: reads.clone(),
        };
        let (sender, receiver) = output_queue();
        let pump_thread = thread::spawn(move || pump(std::io::BufReader::new(reader), sender));
        // A bounded queue makes the pump stall while holding one queue's
        // worth of lines; an unbounded one would swallow the whole source.
        let deadline = Instant::now() + Duration::from_secs(1);
        while reads.load(Ordering::SeqCst) < total && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(reads.load(Ordering::SeqCst), OUTPUT_QUEUE_LINES + 1);
        assert!(!pump_thread.is_finished());
        // Making room lets the waiting line through.
        for _ in 0..OUTPUT_QUEUE_LINES {
            receiver.recv().unwrap();
        }
        assert_eq!(receiver.recv().unwrap(), "x\n");
        // Drain the rest so the source runs out and the pump sees end of file.
        while receiver.recv().is_ok() {}
        pump_thread.join().unwrap();
    }

    #[test]
    fn drop_does_not_wait_for_a_pipe_held_by_a_grandchild() {
        // The background sleep inherits the agent's stdout pipe and outlives
        // it; the printed line proves the grandchild is running.
        let path = script("#!/bin/sh\nsleep 10 &\necho started\nexit 0\n");
        let mut process = AcpProcess::start(&path).unwrap();
        let line = process
            .lines
            .recv_timeout(Duration::from_secs(5))
            .expect("the agent never started its grandchild");
        assert_eq!(line.trim(), "started");
        // Let the agent shell exit first so the background sleep is reparented
        // away from the direct child. Otherwise `kill_descendants` may kill it
        // and the reader exits before the timeout, making this branch flaky.
        assert!(process.child.wait().unwrap().success());
        let started = Instant::now();
        drop(process);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "drop waited {:?} for the reader",
            started.elapsed()
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn rejected_protocol_version_does_not_count_as_initialized() {
        static COUNTER_ID: AtomicUsize = AtomicUsize::new(0);
        let counter = std::env::temp_dir().join(format!(
            "foundry-acp-init-count-{}-{}",
            std::process::id(),
            COUNTER_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let path = looping_agent(&format!(
            r#"    *'"initialize"'*)
      count=$(cat "{counter}" 2>/dev/null || echo 0)
      count=$((count + 1))
      echo "$count" > "{counter}"
      if [ "$count" -eq 1 ]; then
        printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"protocolVersion\":99}}}}"
      else
        printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"protocolVersion\":1}}}}"
      fi ;;
    *'"session/list"'*)
      count=$(cat "{counter}" 2>/dev/null || echo 0)
      if [ "$count" -ge 2 ]; then
        printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"sessions\":[]}}}}"
      else
        printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{{\"code\":-1,\"message\":\"handshake skipped\"}}}}"
      fi ;;"#,
            counter = counter.display()
        ));
        let mut process = AcpProcess::start(&path).unwrap();
        let error = process.session_list("/tmp").unwrap_err();
        assert!(error
            .to_string()
            .contains("unsupported ACP protocol version 99"));
        // The rejected handshake must be retried, not skipped.
        assert!(process.session_list("/tmp").unwrap().is_empty());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(counter).unwrap();
    }

    #[test]
    fn pump_forwards_lines_and_stops_at_eof_or_a_gone_receiver() {
        let (sender, receiver) = output_queue();
        pump(std::io::Cursor::new(b"one\ntwo\n"), sender);
        assert_eq!(
            receiver.into_iter().collect::<Vec<_>>(),
            vec!["one\n", "two\n"]
        );

        // A gone receiver must stop the pump after the first line instead of
        // reading the rest of the stream.
        struct CountingSource(usize);
        impl std::io::Read for CountingSource {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                // A pump that keeps reading past a gone receiver underflows
                // this counter and panics, failing the test instead of hanging.
                self.0 -= 1;
                buffer[..2].copy_from_slice(b"x\n");
                Ok(2)
            }
        }
        let (sender, receiver) = output_queue();
        drop(receiver);
        let mut source = CountingSource(3);
        pump(std::io::BufReader::new(&mut source), sender);
        assert_eq!(
            source.0, 2,
            "the pump kept reading after the receiver was gone"
        );
    }

    struct FailingReader;

    impl std::io::Read for FailingReader {
        fn read(&mut self, _buffer: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("broken pipe"))
        }
    }

    #[test]
    fn pump_reports_read_errors() {
        let (sender, receiver) = output_queue();
        pump(std::io::BufReader::new(FailingReader), sender);
        assert_eq!(receiver.try_recv().unwrap(), "!broken pipe");

        let (sender, receiver) = output_queue();
        drop(receiver);
        pump(std::io::BufReader::new(FailingReader), sender);
    }

    #[test]
    fn session_list_reports_initialize_errors() {
        let refusing = looping_agent(
            r#"    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-1,\"message\":\"nope\"}}" ;;"#,
        );
        let mut process = AcpProcess::start(&refusing).unwrap();
        let error = process.session_list("/tmp").unwrap_err();
        assert!(error.to_string().contains("initialize failed: nope"));
        std::fs::remove_file(refusing).unwrap();
    }

    #[test]
    fn session_new_sends_configured_mcp_servers() {
        let log =
            std::env::temp_dir().join(format!("fdnode-session-new-{}.log", std::process::id()));
        let log_text = log.display().to_string();
        let path = looping_agent(&format!(
            "{INIT_OK}\n    *'\"session/new\"'*) printf '%s\\n' \"$line\" > \"{log_text}\"; printf '%s\\n' \"{{\\\"jsonrpc\\\":\\\"2.0\\\",\\\"id\\\":$id,\\\"result\\\":{{\\\"sessionId\\\":\\\"s1\\\"}}}}\" ;;"
        ));
        let mut process = AcpProcess::start(&path).unwrap();
        let servers = vec![McpServerSettings {
            name: "staging-mysql".to_string(),
            command: "npx".to_string(),
            args: vec!["-y".to_string(), "mysql-mcp".to_string()],
        }];
        let response = process.session_new("/tmp", &servers, None).unwrap();
        assert_eq!(response.result.unwrap()["sessionId"], "s1");
        let request = std::fs::read_to_string(&log).unwrap();
        assert!(request.contains("\"mcpServers\""));
        assert!(request.contains("staging-mysql"));
        assert!(request.contains("mysql-mcp"));
        std::fs::remove_file(log).unwrap();
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn session_list_reports_rpc_errors() {
        let path = looping_agent(&format!(
            "{INIT_OK}\n    *'\"session/list\"'*) printf '%s\\n' \"{{\\\"jsonrpc\\\":\\\"2.0\\\",\\\"id\\\":$id,\\\"error\\\":{{\\\"code\\\":-1,\\\"message\\\":\\\"no list\\\"}}}}\" ;;"
        ));
        let mut process = AcpProcess::start(&path).unwrap();
        let error = process.session_list("/tmp").unwrap_err();
        assert!(error.to_string().contains("session/list failed: no list"));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn invalid_agent_output_is_reported() {
        let path = script("#!/bin/sh\nread line\nprintf '\\377\\n'\n");
        let mut process = AcpProcess::start(&path).unwrap();
        let error = process.initialize().unwrap_err();
        assert!(error.to_string().contains("agent output error"));
        std::fs::remove_file(path).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn start_retries_while_the_executable_is_busy() {
        let path = script("#!/bin/sh\nexit 0\n");
        // An open writer makes exec fail with ETXTBSY until it is closed.
        let busy = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        assert!(AcpProcess::start(&path).is_err());
        drop(busy);
        assert!(AcpProcess::start(&path).is_ok());
        std::fs::remove_file(path).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn descendant_pids_finds_nested_children_and_skips_malformed_entries() {
        let root = std::env::temp_dir().join(format!("fdnode-proc-test-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        std::fs::create_dir_all(root.join("101")).unwrap();
        std::fs::create_dir_all(root.join("102")).unwrap();
        std::fs::create_dir_all(root.join("103")).unwrap();
        std::fs::create_dir_all(root.join("200")).unwrap();
        std::fs::create_dir_all(root.join("abc")).unwrap();
        std::fs::create_dir_all(root.join("104")).unwrap();
        std::fs::write(root.join("101/stat"), "101 (node worker) S 42 101 101").unwrap();
        std::fs::write(root.join("102/stat"), "102 (child) S 101 102 102").unwrap();
        std::fs::write(root.join("103/stat"), "103 (grandchild) S 102 103 103").unwrap();
        std::fs::write(root.join("200/stat"), "200 (other) S 1 200 200").unwrap();
        std::fs::write(root.join("104/stat"), "malformed-no-paren").unwrap();
        std::fs::create_dir_all(root.join("105")).unwrap();
        std::fs::write(root.join("105/stat"), "105 (bad-ppid) S nope 105").unwrap();
        // 999 does not exist on disk and 42 is the root pid argument.

        let mut pids = descendant_pids(&root, 42);
        pids.sort();
        assert_eq!(pids, vec![101, 102, 103]);
        assert!(descendant_pids(&root, 777).is_empty());
        assert!(descendant_pids(&root.join("missing"), 42).is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn drop_reaps_detached_grandchild_processes() {
        let path = script(
            "#!/bin/sh
sh -c 'sleep 300 >/dev/null 2>&1; :' &
while read line; do :; done
",
        );
        let process = AcpProcess::start(&path).unwrap();
        let root_pid = process.child.id();
        std::thread::sleep(Duration::from_millis(200));
        let kids = descendant_pids(Path::new("/proc"), root_pid);
        assert!(kids.len() >= 2, "detached grandchild process was spawned");
        let grandchild = kids.iter().copied().max().unwrap();
        let stat_path = format!("/proc/{grandchild}/stat");
        let stopped = |path: &str| {
            std::fs::read_to_string(path)
                .map(|text| {
                    text.rsplit_once(')')
                        .and_then(|(_, tail)| tail.trim().chars().next())
                        .is_none_or(|state| state == 'Z')
                })
                .unwrap_or(true)
        };
        assert!(
            !stopped(&stat_path),
            "grandchild should be alive before drop"
        );
        drop(process);
        std::thread::sleep(Duration::from_millis(100));
        assert!(
            stopped(&stat_path),
            "grandchild {grandchild} survived AcpProcess drop"
        );
        std::fs::remove_file(path).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn drop_reports_a_child_reaped_outside_std() {
        let path = script("#!/bin/sh\nexit 0\n");
        let process = AcpProcess::start(&path).unwrap();
        let pid = process.child.id() as libc::pid_t;
        // Reap the shell behind std's back, as an external SIGCHLD handler
        // would, so both the kill and the wait in Drop fail.
        let reaped = unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) };
        assert_eq!(reaped, pid);
        drop(process);
        std::fs::remove_file(path).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn has_exited_is_true_when_the_child_was_reaped_elsewhere() {
        let path = script("#!/bin/sh\nexit 0\n");
        let mut process = AcpProcess::start(&path).unwrap();
        let pid = process.child.id() as libc::pid_t;
        let reaped = unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) };
        assert_eq!(reaped, pid);
        // try_wait now fails with ECHILD: a process that can no longer be
        // waited on is gone, so it must not be kept as a live session.
        assert!(process.has_exited());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn permission_reply_handles_non_object_and_none() {
        for reply in [Some(serde_json::Value::Null), None] {
            let script_body = concat!(
                "#!/usr/bin/env python3\n",
                "import sys, json, select\n",
                "for line in sys.stdin:\n",
                "    msg = json.loads(line)\n",
                "    if msg.get('method') == 'initialize':\n",
                "        print(json.dumps({'jsonrpc':'2.0','id':msg['id'],'result':{'protocolVersion':1}}), flush=True)\n",
                "    elif msg.get('method') == 'session/prompt':\n",
                "        print(json.dumps({'jsonrpc':'2.0','id':91,'method':'session/request_permission','params':{}}), flush=True)\n",
                "        ready, _, _ = select.select([sys.stdin], [], [], 0.5)\n",
                "        if ready: sys.stdin.readline()\n",
                "        print(json.dumps({'jsonrpc':'2.0','id':msg['id'],'result':{'stopReason':'end_turn'}}), flush=True)\n",
            );
            let path = script(script_body);
            let mut p = AcpProcess::start(&path).unwrap();
            let r = reply.clone();
            let response = p
                .session_prompt("s", "x", &mut |_| {}, &mut |_, _| r.clone())
                .unwrap();
            assert!(response.error.is_none(), "{response:?}");
            drop(p);
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn drop_reports_a_panicked_reader_and_handles_a_missing_one() {
        let path = script("#!/bin/sh\nexit 0\n");
        let mut process = AcpProcess::start(&path).unwrap();
        process.reader = Some(thread::spawn(|| panic!("reader panicked")));
        drop(process);

        let path = script("#!/bin/sh\nexit 0\n");
        let mut process = AcpProcess::start(&path).unwrap();
        drop(process.reader.take());
        drop(process);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn request_reports_missing_streams_closed_output_and_empty_response() {
        let path = script("#!/bin/sh\nread line\nexit 0\n");
        let mut process = AcpProcess::start(&path).unwrap();
        process.stdin.take();
        assert!(process.initialize().is_err());
        let mut process = AcpProcess::start(&path).unwrap();
        assert!(process.initialize().is_err());

        let blank = script("#!/bin/sh\nread line\nprintf '\\n'\nexit 0\n");
        let mut process = AcpProcess::start(&blank).unwrap();
        assert!(process.initialize().is_err());

        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(blank).unwrap();
    }

    #[test]
    fn prompt_answers_permission_requests_and_ignores_non_objects() {
        let body = crate::test_support::with_read_id(
            r##"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/prompt"'*)
      printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"hi"}}}'
      printf '%s\n' '{"jsonrpc":"2.0","id":101,"method":"other"}'
      printf '%s\n' '{"jsonrpc":"2.0","id":99,"method":"session/request_permission","params":{"title":"t"}}'
      printf '%s\n' '{"jsonrpc":"2.0","id":100,"method":"session/request_permission","params":{"title":"u"}}'
      read reply1
      case "$reply1" in
        *'"id":99'*selected*|*selected*'"id":99'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"stopReason\":\"end_turn\"}}" ;;
        *) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-1,\"message\":\"bad reply\"}}" ;;
      esac
      ;;
  esac
done
"##,
        );
        let path = script(&body);
        let mut process = AcpProcess::start(&path).unwrap();
        let mut requests = Vec::new();
        let response = process
            .session_prompt("s1", "go", &mut |_| {}, &mut |id, _| {
                requests.push(id);
                if id == 99 {
                    Some(serde_json::json!({"outcome": {"outcome": "selected"}}))
                } else {
                    Some(serde_json::Value::Null)
                }
            })
            .unwrap();
        assert!(response.error.is_none(), "{response:?}");
        assert_eq!(requests, vec![99, 100]);
        drop(process);
        std::fs::remove_file(path).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn prompt_forwards_plan_updates_and_keeps_plain_events() {
        let body = r##"#!/bin/sh
while read line; do
  case "$line" in
    *'"initialize"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id"
      ;;
    *'"session/prompt"'*)
      id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
      printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"plan","entries":[{"content":"分析","status":"in_progress","priority":"high"}]}}}'
      printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ok"}}}}'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id"
      ;;
  esac
done
"##;
        let path = script(body);
        let mut process = AcpProcess::start(&path).unwrap();
        let mut plans = Vec::new();
        let mut events = Vec::new();
        let response = process
            .session_prompt_with_plan(
                "s",
                "x",
                &mut |event| events.push(event),
                &mut |_, _| None,
                &mut |update| plans.push(update.clone()),
            )
            .unwrap();
        assert!(response.error.is_none());
        assert_eq!(plans.len(), 2);
        assert_eq!(plans[0]["entries"][0]["content"], "分析");
        assert_eq!(plans[1]["sessionUpdate"], "agent_message_chunk");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].body, "ok");
        drop(process);
        std::fs::remove_file(path).unwrap();
    }
}
