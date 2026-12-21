mod acp_client;

use acp::{AgentProbe, RegistryEntry, SessionResume, SessionSummary};
use identity::KeyPair;
use protocol::{INITIALIZE, SESSION_LIST, SESSION_RESUME};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct JoinRequest {
    pub token: String,
    pub node_name: String,
    pub fingerprint: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct HeartbeatRequest {
    pub node_name: String,
    pub fingerprint: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AgentReportRequest {
    pub node_name: String,
    pub fingerprint: String,
    pub agents: Vec<AgentProbe>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SessionReportRequest {
    pub node_name: String,
    pub fingerprint: String,
    pub sessions: Vec<SessionSummary>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SessionReport {
    pub sessions: Vec<SessionSummary>,
    pub resume: Option<SessionResume>,
}

pub fn identity_key_path(base: &Path) -> PathBuf {
    base.join("node.key")
}

pub fn load_or_create_key(base: &Path) -> Result<KeyPair, Box<dyn std::error::Error>> {
    let path = identity_key_path(base);
    if path.is_file() {
        let bytes = std::fs::read(&path)?;
        let private = hex::decode(bytes)?;
        if private.len() != 32 {
            return Err("invalid private key length".into());
        }
        let mut key_bytes = [0u8; 32];
        key_bytes.copy_from_slice(&private);
        return Ok(KeyPair::from_bytes(key_bytes));
    }
    let key = KeyPair::generate();
    std::fs::create_dir_all(base)?;
    std::fs::write(&path, key.private_hex().as_bytes())?;
    Ok(key)
}

async fn post_json<T: serde::Serialize>(
    url: &str,
    body: &T,
) -> Result<(), Box<dyn std::error::Error>> {
    let client = reqwest::Client::new();
    let response = client.post(url).json(body).send().await?;
    if !response.status().is_success() {
        return Err(format!("join failed: {}", response.status()).into());
    }
    Ok(())
}

pub fn parse_hub_url(hub: &str) -> String {
    hub.trim_end_matches('/').to_string()
}

pub fn registry_entries() -> Vec<RegistryEntry> {
    Vec::new()
}

pub fn protocol_methods() -> [&'static str; 3] {
    [INITIALIZE, SESSION_LIST, SESSION_RESUME]
}

pub fn probe_agent(entry: &RegistryEntry, node: &str) -> AgentProbe {
    AgentProbe {
        id: entry.id.clone(),
        name: entry.name.clone(),
        status: "没找到".to_string(),
        fd_node: node.to_string(),
        fd_reason: Some("registry metadata only".to_string()),
    }
}

pub fn session_report() -> SessionReport {
    SessionReport {
        sessions: Vec::new(),
        resume: None,
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let hub = std::env::var("FDHUB_URL").unwrap_or_else(|_| "http://127.0.0.1:8080".to_string());
    let token = std::env::var("FDJOIN_TOKEN").unwrap_or_default();
    let name = std::env::var("FDNODE_NAME").unwrap_or_else(|_| "fdnode".to_string());
    let base =
        PathBuf::from(std::env::var("FDNODE_DATA_DIR").unwrap_or_else(|_| "data/node".to_string()));
    let key = load_or_create_key(&base)?;
    let hub = parse_hub_url(&hub);
    if token.is_empty() {
        return Err("FDJOIN_TOKEN is required".into());
    }
    let request = JoinRequest {
        token,
        node_name: name.clone(),
        fingerprint: key.fingerprint(),
    };
    post_json(&format!("{hub}/api/nodes/join"), &request).await?;
    let heartbeat = HeartbeatRequest {
        node_name: name,
        fingerprint: key.fingerprint(),
    };
    post_json(&format!("{hub}/api/nodes/heartbeat"), &heartbeat).await?;
    let entries = registry_entries();
    let sessions = acp_client::collect_sessions(&entries, &heartbeat.node_name);
    if let Ok(session_id) = std::env::var("FDRESUME_SESSION") {
        if let Ok(bin) = std::env::var("FDRESUME_BIN") {
            let _resume = acp_client::resume_session(Path::new(&bin), &session_id)?;
        }
    }
    let probes: Vec<AgentProbe> = entries
        .iter()
        .map(|entry| {
            acp_client::probe_binary(Path::new(&entry.distribution), entry, &heartbeat.node_name)
        })
        .collect();
    let report = AgentReportRequest {
        node_name: heartbeat.node_name.clone(),
        fingerprint: heartbeat.fingerprint.clone(),
        agents: probes,
    };
    post_json(&format!("{hub}/api/nodes/agents"), &report).await?;
    let sessions = SessionReportRequest {
        node_name: heartbeat.node_name,
        fingerprint: heartbeat.fingerprint,
        sessions,
    };
    post_json(&format!("{hub}/api/nodes/sessions"), &sessions).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_hub_url_removes_trailing_slash() {
        assert_eq!(parse_hub_url("http://hub:8080/"), "http://hub:8080");
    }

    #[test]
    fn protocol_methods_are_exposed() {
        assert_eq!(
            protocol_methods(),
            ["initialize", "session/list", "session/resume"]
        );
    }

    #[test]
    fn join_request_uses_expected_fields() {
        let request = JoinRequest {
            token: "t".into(),
            node_name: "n".into(),
            fingerprint: "dev-fingerprint".into(),
        };
        let value = serde_json::to_value(request).unwrap();
        assert_eq!(value["node_name"], "n");
        assert_eq!(value["fingerprint"], "dev-fingerprint");
    }
}
