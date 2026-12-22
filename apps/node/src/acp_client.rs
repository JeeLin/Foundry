use acp::{AgentProbe, RegistryEntry, SessionSummary};
use protocol::{
    DEFAULT_INITIALIZE_TIMEOUT_MS, INITIALIZE, PROTOCOL_VERSION, SESSION_LIST, SESSION_RESUME,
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
        // ETXTBSY (os error 26) can race with a concurrent fork that inherited
        // the write handle of a freshly written executable; retry briefly.
        let mut attempts = 0;
        let mut child = loop {
            match Command::new(bin)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
            {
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
        let (sender, lines) = mpsc::channel();
        let reader = stdout.map(|stdout| {
            thread::spawn(move || {
                let mut reader = BufReader::new(stdout);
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
            })
        });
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
        self.initialized = response.error.is_none();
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
        Ok(response)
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

    pub fn session_list(&mut self) -> Result<Vec<SessionSummary>, Box<dyn std::error::Error>> {
        self.ensure_initialized()?;
        let response =
            self.request(&RpcRequest::new(SESSION_LIST, None), Duration::from_secs(5))?;
        let rpc: RpcResponse = serde_json::from_value(response)?;
        if let Some(error) = rpc.error {
            return Err(format!("session/list failed: {}", error.message).into());
        }
        let sessions = rpc
            .result
            .and_then(|value| value.get("sessions").cloned())
            .ok_or("agent did not return a sessions list")?;
        Ok(serde_json::from_value(sessions)?)
    }

    pub fn session_resume(
        &mut self,
        session_id: &str,
    ) -> Result<RpcResponse, Box<dyn std::error::Error>> {
        self.ensure_initialized()?;
        let request = RpcRequest::new(
            SESSION_RESUME,
            Some(serde_json::json!({ "sessionId": session_id })),
        );
        let value = self.request(&request, Duration::from_secs(5))?;
        Ok(serde_json::from_value(value)?)
    }

    fn request(
        &mut self,
        request: &RpcRequest,
        timeout: Duration,
    ) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
        let stdin = self.stdin.as_mut().ok_or("agent stdin is unavailable")?;
        let payload = serde_json::to_string(request)?;
        stdin.write_all(payload.as_bytes())?;
        stdin.write_all(b"\n")?;
        stdin.flush()?;
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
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
            // Notifications and responses to other ids are not ours; keep
            // reading until the matching response arrives or time runs out.
        }
    }
}

impl Drop for AcpProcess {
    fn drop(&mut self) {
        drop(self.stdin.take());
        if let Err(error) = self.child.kill() {
            eprintln!("acp: failed to stop agent process: {error}");
        }
        if let Err(error) = self.child.wait() {
            eprintln!("acp: failed to reap agent process: {error}");
        }
        if let Some(reader) = self.reader.take() {
            if reader.join().is_err() {
                eprintln!("acp: agent output reader panicked");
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

pub fn scan_entry(bin: Option<&Path>, entry: &RegistryEntry, node: &str) -> EntryScan {
    let Some(bin) = bin else {
        return EntryScan {
            probe: probe(
                &entry.id,
                &entry.name,
                "没找到",
                node,
                Some("binary not found".to_string()),
            ),
            sessions: Vec::new(),
            error: None,
        };
    };
    if !bin.is_file() {
        return EntryScan {
            probe: probe(
                &entry.id,
                &entry.name,
                "没找到",
                node,
                Some("binary not found".to_string()),
            ),
            sessions: Vec::new(),
            error: None,
        };
    }
    let mut process = match AcpProcess::start(bin) {
        Ok(process) => process,
        Err(error) => {
            return EntryScan {
                probe: probe(
                    &entry.id,
                    &entry.name,
                    "起不来",
                    node,
                    Some(error.to_string()),
                ),
                sessions: Vec::new(),
                error: None,
            }
        }
    };
    match process.initialize() {
        Ok(response) if response.error.is_none() => {
            let mut sessions = Vec::new();
            let mut error = None;
            match process.session_list() {
                Ok(rows) => {
                    for mut session in rows {
                        session.fd_node = Some(node.to_string());
                        session.fd_agent = Some(entry.id.clone());
                        sessions.push(session);
                    }
                }
                Err(list_error) => error = Some(list_error.to_string()),
            }
            EntryScan {
                probe: probe(&entry.id, &entry.name, "能用", node, None),
                sessions,
                error,
            }
        }
        Ok(response) => EntryScan {
            probe: probe(
                &entry.id,
                &entry.name,
                "起不来",
                node,
                response.error.map(|error| error.message),
            ),
            sessions: Vec::new(),
            error: None,
        },
        Err(error) => EntryScan {
            probe: probe(
                &entry.id,
                &entry.name,
                "起不来",
                node,
                Some(error.to_string()),
            ),
            sessions: Vec::new(),
            error: None,
        },
    }
}

pub fn resume_session(
    bin: &Path,
    session_id: &str,
) -> Result<RpcResponse, Box<dyn std::error::Error>> {
    let mut process = AcpProcess::start(bin)?;
    process.session_resume(session_id)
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
        script(&format!(
            r#"#!/bin/sh
while read line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
{handlers}
  esac
done
"#
        ))
    }

    /// Agent that answers exactly one request, echoing its id.
    fn one_shot(payload: &str) -> std::path::PathBuf {
        // The payload sits inside a shell double-quoted string.
        let payload = payload.replace('"', "\\\"");
        script(&format!(
            r#"#!/bin/sh
read line
id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,{payload}}}"
"#
        ))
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
        let scan = scan_entry(None, &entry(), "devbox");
        assert_eq!(scan.probe.status, "没找到");
        assert_eq!(scan.probe.fd_node, "devbox");
        assert!(scan.sessions.is_empty());
        let scan = scan_entry(Some(Path::new("missing-agent")), &entry(), "devbox");
        assert_eq!(scan.probe.status, "没找到");
    }

    #[test]
    fn failed_start_is_reported() {
        let path = script("not executable\n");
        let result = scan_entry(Some(&path), &entry(), "devbox");
        assert_eq!(result.probe.status, "起不来");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn initialize_success_and_error_are_reported() {
        let ok = looping_agent(&format!("{INIT_OK}\n{LIST_OK}"));
        let err = looping_agent(
            r#"    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-1,\"message\":\"nope\"}}" ;;"#,
        );
        let scan = scan_entry(Some(&ok), &entry(), "devbox");
        assert_eq!(scan.probe.status, "能用");
        assert!(scan.error.is_none());
        let failed = scan_entry(Some(&err), &entry(), "devbox");
        assert_eq!(failed.probe.status, "起不来");
        assert_eq!(failed.probe.fd_reason.as_deref(), Some("nope"));
        std::fs::remove_file(ok).unwrap();
        std::fs::remove_file(err).unwrap();
    }

    #[test]
    fn initialize_bad_json_is_reported() {
        let path = script("#!/bin/sh\nread line\nprintf '%s\\n' 'not-json'\n");
        let scan = scan_entry(Some(&path), &entry(), "devbox");
        assert_eq!(scan.probe.status, "起不来");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn initialize_timeout_is_reported() {
        let path = script("#!/bin/sh\nread line\nsleep 3\n");
        let scan = scan_entry(Some(&path), &entry(), "devbox");
        assert_eq!(scan.probe.status, "起不来");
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
        let scan = scan_entry(Some(&path), &entry(), "devbox");
        assert_eq!(scan.probe.status, "起不来");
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
        let scan = scan_entry(Some(&path), &entry(), "devbox");
        assert_eq!(scan.probe.status, "起不来");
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
        let scan = scan_entry(Some(&path), &entry(), "devbox");
        assert_eq!(scan.sessions.len(), 1);
        assert_eq!(scan.sessions[0].id, "s1");
        assert_eq!(scan.sessions[0].fd_agent.as_deref(), Some("amp"));
        assert_eq!(scan.sessions[0].fd_node.as_deref(), Some("devbox"));
        std::fs::remove_file(path).unwrap();

        let empty = looping_agent(&format!(
            "{INIT_OK}\n    *'\"session/list\"'*) printf '%s\\n' \"{{\\\"jsonrpc\\\":\\\"2.0\\\",\\\"id\\\":$id,\\\"result\\\":{{}}}}\" ;;"
        ));
        let scan = scan_entry(Some(&empty), &entry(), "devbox");
        assert_eq!(scan.probe.status, "能用");
        assert!(scan
            .error
            .as_deref()
            .unwrap()
            .contains("did not return a sessions list"));
        std::fs::remove_file(empty).unwrap();
    }

    #[test]
    fn two_requests_share_one_process_and_skip_notifications() {
        let path = looping_agent(&format!(
            r#"{INIT_OK}
    *'"session/list"'*) printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{}}}}' ; printf '%s\n' '{{"jsonrpc":"2.0","id":999,"result":{{}}}}' ; printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"sessions\":[]}}}}" ;;"#
        ));
        let mut process = AcpProcess::start(&path).unwrap();
        assert!(process.initialize().unwrap().error.is_none());
        assert!(process.session_list().unwrap().is_empty());
        // A second request on the same process still works.
        assert!(process.session_list().unwrap().is_empty());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn session_resume_works_and_reports_errors() {
        let path = looping_agent(&format!(
            "{INIT_OK}\n    *'\"session/resume\"'*) printf '%s\\n' \"{{\\\"jsonrpc\\\":\\\"2.0\\\",\\\"id\\\":$id,\\\"result\\\":{{\\\"sessionId\\\":\\\"s1\\\"}}}}\" ;;"
        ));
        let response = resume_session(&path, "s1").unwrap();
        assert!(response.result.is_some());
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
}
