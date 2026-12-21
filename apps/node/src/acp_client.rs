use acp::{AgentProbe, RegistryEntry, SessionSummary};
use protocol::{DEFAULT_INITIALIZE_TIMEOUT_MS, INITIALIZE, SESSION_LIST, SESSION_RESUME};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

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

pub struct AcpProcess {
    child: Child,
}

impl AcpProcess {
    pub fn start(bin: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let child = Command::new(bin)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Self { child })
    }

    pub fn initialize(&mut self) -> Result<RpcResponse, Box<dyn std::error::Error>> {
        let request = RpcRequest::new(
            INITIALIZE,
            Some(serde_json::json!({ "protocolVersion": 1 })),
        );
        let value = self.request(
            &request,
            Duration::from_millis(DEFAULT_INITIALIZE_TIMEOUT_MS),
        )?;
        Ok(serde_json::from_value(value)?)
    }

    pub fn session_list(&mut self) -> Result<Vec<SessionSummary>, Box<dyn std::error::Error>> {
        let response =
            self.request(&RpcRequest::new(SESSION_LIST, None), Duration::from_secs(5))?;
        let rpc: RpcResponse = serde_json::from_value(response)?;
        let sessions = rpc
            .result
            .and_then(|value| value.get("sessions").cloned())
            .unwrap_or(serde_json::Value::Null);
        if sessions.is_null() {
            return Ok(Vec::new());
        }
        Ok(serde_json::from_value(sessions)?)
    }

    pub fn session_resume(
        &mut self,
        session_id: &str,
    ) -> Result<RpcResponse, Box<dyn std::error::Error>> {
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
        let stdin = self
            .child
            .stdin
            .as_mut()
            .ok_or("agent stdin is unavailable")?;
        stdin.write_all(serde_json::to_string(request)?.as_bytes())?;
        stdin.write_all(b"\n")?;
        stdin.flush()?;
        let stdout = self
            .child
            .stdout
            .take()
            .ok_or("agent stdout is unavailable")?;
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut response = String::new();
            let result = reader.read_line(&mut response).map(|_| response);
            if sender.send(result).is_err() {}
        });
        let response = receiver.recv_timeout(timeout)?;
        let response = response?;
        if response.trim().is_empty() {
            return Err("agent returned no response".into());
        }
        Ok(serde_json::from_str(&response)?)
    }
}

impl Drop for AcpProcess {
    fn drop(&mut self) {
        match self.child.kill() {
            Ok(()) | Err(_) => {}
        }
        match self.child.wait() {
            Ok(_) | Err(_) => {}
        }
    }
}

pub fn probe_binary(bin: &Path, entry: &RegistryEntry, node: &str) -> AgentProbe {
    if !bin.is_file() {
        return AgentProbe {
            id: entry.id.clone(),
            name: entry.name.clone(),
            status: "没找到".to_string(),
            fd_node: node.to_string(),
            fd_reason: Some("binary not found".to_string()),
        };
    }
    let mut process = match AcpProcess::start(bin) {
        Ok(process) => process,
        Err(error) => {
            return AgentProbe {
                id: entry.id.clone(),
                name: entry.name.clone(),
                status: "起不来".to_string(),
                fd_node: node.to_string(),
                fd_reason: Some(error.to_string()),
            }
        }
    };
    match process.initialize() {
        Ok(response) if response.error.is_none() => AgentProbe {
            id: entry.id.clone(),
            name: entry.name.clone(),
            status: "能用".to_string(),
            fd_node: node.to_string(),
            fd_reason: None,
        },
        Ok(response) => AgentProbe {
            id: entry.id.clone(),
            name: entry.name.clone(),
            status: "起不来".to_string(),
            fd_node: node.to_string(),
            fd_reason: response.error.map(|error| error.message),
        },
        Err(error) => AgentProbe {
            id: entry.id.clone(),
            name: entry.name.clone(),
            status: "起不来".to_string(),
            fd_node: node.to_string(),
            fd_reason: Some(error.to_string()),
        },
    }
}

pub fn collect_sessions(bins: &[RegistryEntry], node: &str) -> Vec<SessionSummary> {
    let mut sessions = Vec::new();
    for entry in bins {
        let path = Path::new(&entry.distribution);
        if let Ok(mut process) = AcpProcess::start(path) {
            if let Ok(rows) = process.session_list() {
                for mut session in rows {
                    session.fd_node = Some(node.to_string());
                    session.fd_agent = Some(entry.id.clone());
                    sessions.push(session);
                }
            }
        }
    }
    sessions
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

    fn script(name: &str, body: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(name);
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

    #[test]
    fn rpc_request_uses_acp_method_names() {
        let request = RpcRequest::new(SESSION_LIST, None);
        assert_eq!(request.method, "session/list");
        assert_eq!(request.jsonrpc, "2.0");
    }

    #[test]
    fn missing_binary_is_not_found() {
        let probe = probe_binary(Path::new("missing-agent"), &entry(), "devbox");
        assert_eq!(probe.status, "没找到");
        assert_eq!(probe.fd_node, "devbox");
    }

    #[test]
    fn failed_start_is_reported() {
        let path = script("foundry-acp-not-executable", "not executable\n");
        let mut probe = entry();
        probe.distribution = path.to_string_lossy().to_string();
        let result = probe_binary(&path, &probe, "devbox");
        assert_eq!(result.status, "起不来");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn initialize_success_and_error_are_reported() {
        let ok = script(
            "foundry-acp-initialize.sh",
            "#!/bin/sh\nread line\nprintf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":1}}'\n",
        );
        let err = script(
            "foundry-acp-error.sh",
            "#!/bin/sh\nread line\nprintf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{\"code\":-1,\"message\":\"nope\"}}'\n",
        );
        assert_eq!(probe_binary(&ok, &entry(), "devbox").status, "能用");
        let failed = probe_binary(&err, &entry(), "devbox");
        assert_eq!(failed.status, "起不来");
        assert_eq!(failed.fd_reason.as_deref(), Some("nope"));
        std::fs::remove_file(ok).unwrap();
        std::fs::remove_file(err).unwrap();
    }

    #[test]
    fn initialize_bad_json_is_reported() {
        let path = script(
            "foundry-acp-bad-json.sh",
            "#!/bin/sh\nread line\nprintf '%s\\n' 'not-json'\n",
        );
        let probe = probe_binary(&path, &entry(), "devbox");
        assert_eq!(probe.status, "起不来");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn initialize_timeout_is_reported() {
        let path = script("foundry-acp-slow.sh", "#!/bin/sh\nread line\nsleep 3\n");
        let probe = probe_binary(&path, &entry(), "devbox");
        assert_eq!(probe.status, "起不来");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn session_list_parses_sessions_and_empty_result() {
        let path = script(
            "foundry-acp-session-list.sh",
            "#!/bin/sh\nread line\nprintf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"sessions\":[{\"id\":\"s1\",\"title\":\"t\",\"cwd\":\"/tmp\"}]}}'\n",
        );
        let empty = script(
            "foundry-acp-session-empty.sh",
            "#!/bin/sh\nread line\nprintf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}'\n",
        );
        let mut process = AcpProcess::start(&path).unwrap();
        let sessions = process.session_list().unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].id, "s1");
        let mut process = AcpProcess::start(&empty).unwrap();
        assert!(process.session_list().unwrap().is_empty());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(empty).unwrap();
    }

    #[test]
    fn session_resume_and_collect_sessions_work() {
        let path = script(
            "foundry-acp-resume.sh",
            "#!/bin/sh\nread line\nprintf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"sessionId\":\"s1\"}}'\n",
        );
        let response = resume_session(&path, "s1").unwrap();
        assert!(response.result.is_some());
        let list_path = script(
            "foundry-acp-list.sh",
            "#!/bin/sh\nread line\nprintf '%s\\n' '{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"sessions\":[{\"id\":\"s1\",\"title\":\"t\",\"cwd\":\"/tmp\"}]}}'\n",
        );
        let mut list_entry = entry();
        list_entry.distribution = list_path.to_string_lossy().to_string();
        let sessions = collect_sessions(&[list_entry], "devbox");
        assert_eq!(sessions[0].fd_node.as_deref(), Some("devbox"));
        let mut missing = self::entry();
        missing.distribution = "missing".to_string();
        assert!(collect_sessions(&[missing], "devbox").is_empty());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(list_path).unwrap();
    }

    #[test]
    fn request_reports_missing_streams_and_empty_response() {
        let path = script(
            "foundry-acp-empty.sh",
            "#!/bin/sh\nread line\nprintf '\\n'\n",
        );
        let mut process = AcpProcess::start(&path).unwrap();
        process.child.stdout.take();
        assert!(process.session_list().is_err());
        let mut process = AcpProcess::start(&path).unwrap();
        process.child.stdin.take();
        assert!(process.session_list().is_err());
        let mut process = AcpProcess::start(&path).unwrap();
        assert!(process.session_list().is_err());
        std::fs::remove_file(path).unwrap();
    }
}
