mod acp_client;

use acp::{AgentProbe, RegistryEntry, SessionSummary};
use identity::KeyPair;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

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

pub async fn fetch_json<T: serde::de::DeserializeOwned>(
    url: &str,
) -> Result<T, Box<dyn std::error::Error>> {
    let client = reqwest::Client::new();
    let response = client.get(url).send().await?;
    if !response.status().is_success() {
        return Err(format!("request failed: {}", response.status()).into());
    }
    Ok(response.json::<T>().await?)
}

pub async fn registry_entries(
    hub: &str,
    manual_bins: &[String],
) -> Result<Vec<RegistryEntry>, Box<dyn std::error::Error>> {
    let mut entries = fetch_json::<Vec<RegistryEntry>>(&format!("{hub}/api/registry")).await?;
    for bin in manual_bins {
        let id = Path::new(bin)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(bin.as_str());
        entries.push(RegistryEntry {
            id: id.to_string(),
            name: id.to_string(),
            version: String::new(),
            description: String::new(),
            repository: String::new(),
            license: String::new(),
            icon: String::new(),
            distribution: bin.clone(),
            auth_methods: Vec::new(),
        });
    }
    Ok(entries)
}

pub fn bin_for_entry<'a>(entry: &'a RegistryEntry, manual_bins: &'a [String]) -> Option<&'a str> {
    if Path::new(&entry.distribution).is_file() {
        return Some(entry.distribution.as_str());
    }
    manual_bins
        .iter()
        .find(|bin| {
            Path::new(bin).file_name().and_then(|name| name.to_str()) == Some(entry.id.as_str())
        })
        .map(|bin| bin.as_str())
}

pub fn heartbeat_interval() -> Duration {
    Duration::from_secs(10)
}

pub async fn run_heartbeat_loop(
    hub: String,
    request: HeartbeatRequest,
    mut cancel: tokio::sync::watch::Receiver<bool>,
) -> Result<(), String> {
    let mut interval = tokio::time::interval(heartbeat_interval());
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    if *cancel.borrow() {
        return Ok(());
    }
    loop {
        tokio::select! {
            changed = cancel.changed() => {
                if changed.is_err() || *cancel.borrow() {
                    return Ok(());
                }
            }
            _ = interval.tick() => {
                post_json(&format!("{hub}/api/nodes/heartbeat"), &request)
                    .await
                    .map_err(|error| error.to_string())?;
            }
        }
    }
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
    let (_cancel_sender, cancel_receiver) = tokio::sync::watch::channel(false);
    let heartbeat_task = tokio::spawn(run_heartbeat_loop(
        hub.clone(),
        heartbeat.clone(),
        cancel_receiver,
    ));
    let manual_bins = fetch_json::<Vec<String>>(&format!("{hub}/api/registry/bins")).await?;
    let entries = registry_entries(&hub, &manual_bins).await?;
    let sessions = acp_client::collect_sessions(&entries, &heartbeat.node_name);
    if let (Ok(session_id), Ok(bin)) = (
        std::env::var("FDRESUME_SESSION"),
        std::env::var("FDRESUME_BIN"),
    ) {
        let resume = acp_client::resume_session(Path::new(&bin), &session_id)?;
        if resume.error.is_some() {
            return Err("session/resume failed".into());
        }
    }
    let probes: Vec<AgentProbe> = entries
        .iter()
        .map(|entry| match bin_for_entry(entry, &manual_bins) {
            Some(bin) => acp_client::probe_binary(Path::new(bin), entry, &heartbeat.node_name),
            None => acp_client::probe_binary(
                Path::new(&entry.distribution),
                entry,
                &heartbeat.node_name,
            ),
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
    heartbeat_task.abort();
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
    fn bin_for_entry_prefers_real_file_and_matches_manual_bins() {
        let dir = std::env::temp_dir().join(format!("foundry-bin-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let direct = dir.join("direct-bin");
        std::fs::write(&direct, b"").unwrap();
        let manual = dir.join("manual-bin");
        std::fs::write(&manual, b"").unwrap();
        let mut entry = RegistryEntry {
            id: "manual-bin".to_string(),
            name: "Manual".to_string(),
            version: String::new(),
            description: String::new(),
            repository: String::new(),
            license: String::new(),
            icon: String::new(),
            distribution: direct.to_string_lossy().to_string(),
            auth_methods: Vec::new(),
        };
        let manual_bins = vec![manual.to_string_lossy().to_string()];
        assert_eq!(
            bin_for_entry(&entry, &manual_bins),
            Some(direct.to_str().unwrap())
        );
        entry.distribution = "missing".to_string();
        assert_eq!(
            bin_for_entry(&entry, &manual_bins),
            Some(manual.to_str().unwrap())
        );
        entry.id = "unknown".to_string();
        assert_eq!(bin_for_entry(&entry, &manual_bins), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn heartbeat_loop_stops_when_cancelled() {
        let (_sender, receiver) = tokio::sync::watch::channel(true);
        let task = tokio::spawn(run_heartbeat_loop(
            "http://127.0.0.1:1".to_string(),
            HeartbeatRequest {
                node_name: "n".to_string(),
                fingerprint: "fp".to_string(),
            },
            receiver,
        ));
        let result = tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap();
        assert!(result.is_ok());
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
