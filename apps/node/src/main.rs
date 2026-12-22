mod acp_client;

use acp::{AgentProbe, RegistryEntry, SessionSummary};
use identity::KeyPair;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const NODE_KEY_HEADER: &str = "x-foundry-node-key";
pub const NODE_SIGNATURE_HEADER: &str = "x-foundry-node-signature";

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
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct AgentReportRequest {
    pub node_name: String,
    pub agents: Vec<AgentProbe>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SessionReportRequest {
    pub node_name: String,
    pub sessions: Vec<SessionSummary>,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub hub: String,
    pub token: String,
    pub name: String,
    pub base: PathBuf,
    pub resume_session: Option<String>,
    pub resume_bin: Option<PathBuf>,
    pub heartbeat_interval: Duration,
}

impl Config {
    pub fn from_env() -> Result<Self, Box<dyn std::error::Error>> {
        let hub = parse_hub_url(
            &std::env::var("FDHUB_URL").unwrap_or_else(|_| "http://127.0.0.1:8080".to_string()),
        );
        let token = std::env::var("FDJOIN_TOKEN").unwrap_or_default();
        if token.is_empty() {
            return Err("FDJOIN_TOKEN is required".into());
        }
        let name = std::env::var("FDNODE_NAME").unwrap_or_else(|_| "fdnode".to_string());
        let base = PathBuf::from(
            std::env::var("FDNODE_DATA_DIR").unwrap_or_else(|_| "data/node".to_string()),
        );
        Ok(Self {
            hub,
            token,
            name,
            base,
            resume_session: std::env::var("FDRESUME_SESSION").ok(),
            resume_bin: std::env::var("FDRESUME_BIN").ok().map(PathBuf::from),
            heartbeat_interval: heartbeat_interval(),
        })
    }
}

pub fn identity_key_path(base: &Path) -> PathBuf {
    base.join("node.key")
}

pub fn load_or_create_key(base: &Path) -> Result<KeyPair, Box<dyn std::error::Error>> {
    let path = identity_key_path(base);
    if path.is_file() {
        let bytes = std::fs::read(&path)?;
        let private = hex::decode(bytes)?;
        let key_bytes: [u8; 32] = private
            .try_into()
            .map_err(|_| "invalid private key length")?;
        return Ok(KeyPair::from_bytes(key_bytes));
    }
    let key = KeyPair::generate();
    std::fs::create_dir_all(base)?;
    // Write to a sibling file with owner-only permissions, then rename, so a
    // partially written or world-readable key never exists at the final path.
    let staging = path.with_extension(format!("tmp-{}", std::process::id()));
    std::fs::write(&staging, key.private_hex().as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&staging, &path)?;
    Ok(key)
}

async fn body_or_placeholder(response: reqwest::Response) -> String {
    match response.text().await {
        Ok(text) => text,
        Err(error) => format!("<unreadable body: {error}>"),
    }
}

pub async fn post_signed<T: serde::Serialize>(
    client: &reqwest::Client,
    url: &str,
    body: &T,
    key: &KeyPair,
) -> Result<(), Box<dyn std::error::Error>> {
    let bytes = serde_json::to_vec(body)?;
    let response = client
        .post(url)
        .header("content-type", "application/json")
        .header(NODE_KEY_HEADER, key.public_hex())
        .header(NODE_SIGNATURE_HEADER, key.sign(&bytes))
        .body(bytes)
        .send()
        .await?;
    if !response.status().is_success() {
        let status = response.status();
        let detail = body_or_placeholder(response).await;
        return Err(format!("POST {url} failed: {status} {detail}").into());
    }
    Ok(())
}

pub async fn post_signed_json<T: serde::Serialize, R: serde::de::DeserializeOwned>(
    client: &reqwest::Client,
    url: &str,
    body: &T,
    key: &KeyPair,
) -> Result<R, Box<dyn std::error::Error>> {
    let bytes = serde_json::to_vec(body)?;
    let response = client
        .post(url)
        .header("content-type", "application/json")
        .header(NODE_KEY_HEADER, key.public_hex())
        .header(NODE_SIGNATURE_HEADER, key.sign(&bytes))
        .body(bytes)
        .send()
        .await?;
    let status = response.status();
    let text = body_or_placeholder(response).await;
    if !status.is_success() {
        return Err(format!("POST {url} failed: {status} {text}").into());
    }
    Ok(serde_json::from_str(&text)?)
}

pub fn parse_hub_url(hub: &str) -> String {
    hub.trim_end_matches('/').to_string()
}

pub async fn fetch_json<T: serde::de::DeserializeOwned>(
    client: &reqwest::Client,
    url: &str,
) -> Result<T, Box<dyn std::error::Error>> {
    let response = client.get(url).send().await?;
    let status = response.status();
    let text = body_or_placeholder(response).await;
    if !status.is_success() {
        return Err(format!("GET {url} failed: {status} {text}").into());
    }
    Ok(serde_json::from_str(&text)?)
}

/// Manual bins are exposed as registry entries too, but an entry that already
/// exists in the registry keeps its id: duplicate ids would make the same agent
/// appear twice and break binary lookup.
pub fn merge_registry(
    mut entries: Vec<RegistryEntry>,
    manual_bins: &[String],
) -> Vec<RegistryEntry> {
    for bin in manual_bins {
        let id = Path::new(bin)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(bin.as_str());
        if entries.iter().any(|entry| entry.id == id) {
            continue;
        }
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
    entries
}

pub async fn registry_entries(
    client: &reqwest::Client,
    hub: &str,
    manual_bins: &[String],
) -> Result<Vec<RegistryEntry>, Box<dyn std::error::Error>> {
    let entries = fetch_json::<Vec<RegistryEntry>>(client, &format!("{hub}/api/registry")).await?;
    Ok(merge_registry(entries, manual_bins))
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
    client: reqwest::Client,
    hub: String,
    mut request: HeartbeatRequest,
    key: KeyPair,
    mut cancel: tokio::sync::watch::Receiver<bool>,
    scan: tokio::sync::mpsc::Sender<u64>,
    interval_duration: Duration,
) -> Result<(), String> {
    if *cancel.borrow() {
        return Ok(());
    }
    let mut interval = tokio::time::interval(interval_duration);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // `interval` ticks immediately; the first heartbeat was already sent by
    // the caller, so wait one period before the next one.
    interval.tick().await;
    loop {
        tokio::select! {
            changed = cancel.changed() => {
                if changed.is_err() || *cancel.borrow() {
                    return Ok(());
                }
            }
            _ = interval.tick() => {
                let url = format!("{hub}/api/nodes/heartbeat");
                let response: HeartbeatResponse = post_signed_json(&client, &url, &request, &key)
                    .await
                    .map_err(|error| error.to_string())?;
                if response.scan_epoch > request.last_scan_epoch {
                    request.last_scan_epoch = response.scan_epoch;
                    if scan.send(response.scan_epoch).await.is_err() {
                        return Ok(());
                    }
                }
            }
        }
    }
}

pub struct ScanReport {
    pub probes: Vec<AgentProbe>,
    pub sessions: Vec<SessionSummary>,
    pub errors: Vec<String>,
}

pub async fn scan_and_report(
    client: &reqwest::Client,
    hub: &str,
    node: &str,
    key: &KeyPair,
) -> Result<ScanReport, Box<dyn std::error::Error>> {
    let manual_bins: Vec<String> = fetch_json(client, &format!("{hub}/api/registry/bins")).await?;
    let entries = registry_entries(client, hub, &manual_bins).await?;
    let mut report = ScanReport {
        probes: Vec::new(),
        sessions: Vec::new(),
        errors: Vec::new(),
    };
    for entry in &entries {
        let bin = bin_for_entry(entry, &manual_bins);
        let scan = acp_client::scan_entry(bin.map(Path::new), entry, node);
        report.probes.push(scan.probe);
        report.sessions.extend(scan.sessions);
        if let Some(error) = scan.error {
            report.errors.push(format!("{}: {error}", entry.id));
        }
    }
    post_signed(
        client,
        &format!("{hub}/api/nodes/agents"),
        &AgentReportRequest {
            node_name: node.to_string(),
            agents: report.probes.clone(),
        },
        key,
    )
    .await?;
    post_signed(
        client,
        &format!("{hub}/api/nodes/sessions"),
        &SessionReportRequest {
            node_name: node.to_string(),
            sessions: report.sessions.clone(),
        },
        key,
    )
    .await?;
    Ok(report)
}

fn log_scan_errors(report: &ScanReport) {
    for error in &report.errors {
        eprintln!("scan: {error}");
    }
}

pub async fn run(
    config: Config,
    shutdown: impl std::future::Future<Output = ()>,
) -> Result<(), Box<dyn std::error::Error>> {
    let key = load_or_create_key(&config.base)?;
    let client = reqwest::Client::new();
    post_signed(
        &client,
        &format!("{}/api/nodes/join", config.hub),
        &JoinRequest {
            token: config.token.clone(),
            node_name: config.name.clone(),
        },
        &key,
    )
    .await?;
    if let (Some(session_id), Some(bin)) = (&config.resume_session, &config.resume_bin) {
        let response = acp_client::resume_session(bin, session_id)?;
        if let Some(error) = response.error {
            return Err(format!("session/resume failed: {}", error.message).into());
        }
    }
    log_scan_errors(&scan_and_report(&client, &config.hub, &config.name, &key).await?);

    let (cancel_sender, cancel) = tokio::sync::watch::channel(false);
    let (scan_sender, mut scan_receiver) = tokio::sync::mpsc::channel::<u64>(4);
    let mut heartbeat = tokio::spawn(run_heartbeat_loop(
        client.clone(),
        config.hub.clone(),
        HeartbeatRequest {
            node_name: config.name.clone(),
            last_scan_epoch: 0,
        },
        key.clone(),
        cancel,
        scan_sender,
        config.heartbeat_interval,
    ));

    tokio::pin!(shutdown);
    let result: Result<(), Box<dyn std::error::Error>> = loop {
        tokio::select! {
            () = &mut shutdown => break Ok(()),
            Some(_epoch) = scan_receiver.recv() => {
                match scan_and_report(&client, &config.hub, &config.name, &key).await {
                    Ok(report) => log_scan_errors(&report),
                    Err(error) => break Err(error),
                }
            }
            joined = &mut heartbeat => {
                break match joined {
                    Ok(Ok(())) => Ok(()),
                    Ok(Err(error)) => Err(error.into()),
                    Err(error) => Err(error.into()),
                };
            }
        }
    };

    cancel_sender.send_replace(true);
    if !heartbeat.is_finished() {
        match heartbeat.await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => return Err(error.into()),
            Err(error) => return Err(error.into()),
        }
    }
    result
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::from_env()?;
    run(config, async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            eprintln!("failed to listen for shutdown signal: {error}");
        }
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_hub_url_removes_trailing_slash() {
        assert_eq!(parse_hub_url("http://hub:8080/"), "http://hub:8080");
    }

    #[test]
    fn merge_registry_adds_manual_bins_without_duplicate_ids() {
        let entry = RegistryEntry {
            id: "amp".to_string(),
            name: "Amp".to_string(),
            version: "1".to_string(),
            description: String::new(),
            repository: String::new(),
            license: String::new(),
            icon: String::new(),
            distribution: "binary".to_string(),
            auth_methods: Vec::new(),
        };
        let merged = merge_registry(
            vec![entry],
            &[
                "/usr/local/bin/amp".to_string(),
                "/usr/local/bin/other".to_string(),
            ],
        );
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].id, "amp");
        assert_eq!(merged[1].id, "other");
        assert_eq!(merged[1].distribution, "/usr/local/bin/other");
    }

    #[test]
    fn key_file_is_created_private_and_reloaded() {
        let dir = std::env::temp_dir().join(format!("foundry-node-key-{}", std::process::id()));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).unwrap();
        }
        let key = load_or_create_key(&dir).unwrap();
        let reloaded = load_or_create_key(&dir).unwrap();
        assert_eq!(key.fingerprint(), reloaded.fingerprint());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(identity_key_path(&dir))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        std::fs::write(identity_key_path(&dir), b"not-hex").unwrap();
        assert!(load_or_create_key(&dir).is_err());
        std::fs::write(identity_key_path(&dir), b"aabb").unwrap();
        assert!(load_or_create_key(&dir).is_err());
        std::fs::remove_dir_all(dir).unwrap();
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
        let (scan, _scan_receiver) = tokio::sync::mpsc::channel(1);
        let task = tokio::spawn(run_heartbeat_loop(
            reqwest::Client::new(),
            "http://127.0.0.1:1".to_string(),
            HeartbeatRequest {
                node_name: "n".to_string(),
                last_scan_epoch: 0,
            },
            KeyPair::from_bytes([1u8; 32]),
            receiver,
            scan,
            Duration::from_millis(10),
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
        };
        let value = serde_json::to_value(request).unwrap();
        assert_eq!(value["node_name"], "n");
        assert_eq!(value["token"], "t");
    }

    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn config_requires_a_token_and_reads_overrides() {
        let _guard = ENV_LOCK.lock().unwrap();
        std::env::remove_var("FDJOIN_TOKEN");
        assert!(Config::from_env().is_err());
        std::env::set_var("FDJOIN_TOKEN", "join-token");
        std::env::set_var("FDHUB_URL", "http://hub:8080/");
        std::env::set_var("FDNODE_NAME", "devbox");
        std::env::set_var("FDNODE_DATA_DIR", "/tmp/fdnode-data");
        std::env::set_var("FDRESUME_SESSION", "s1");
        std::env::set_var("FDRESUME_BIN", "/bin/agent");
        let config = Config::from_env().unwrap();
        assert_eq!(config.hub, "http://hub:8080");
        assert_eq!(config.token, "join-token");
        assert_eq!(config.name, "devbox");
        assert_eq!(config.base, PathBuf::from("/tmp/fdnode-data"));
        assert_eq!(config.resume_session.as_deref(), Some("s1"));
        assert_eq!(config.resume_bin, Some(PathBuf::from("/bin/agent")));
        for key in [
            "FDJOIN_TOKEN",
            "FDHUB_URL",
            "FDNODE_NAME",
            "FDNODE_DATA_DIR",
            "FDRESUME_SESSION",
            "FDRESUME_BIN",
        ] {
            std::env::remove_var(key);
        }
    }
}
