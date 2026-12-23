use super::*;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

static SCRIPT_ID: AtomicUsize = AtomicUsize::new(0);

/// The Hub writes these payloads as `json!` while the node reads them, so
/// the field names are the shared contract and must stay unchanged.
#[test]
fn session_command_reads_the_hub_wire_payload() {
    let json = r#"{"session_id":"s1","title":"t","agent":"amp"}"#;
    let command: SessionCommand = serde_json::from_str(json).unwrap();
    assert_eq!(command.session_id, "s1");
    assert_eq!(command.title, "t");
    assert_eq!(command.agent, "amp");
    let value = serde_json::to_value(&command).unwrap();
    assert_eq!(
        value,
        serde_json::json!({"session_id":"s1","title":"t","agent":"amp"})
    );
    // Missing fields mean "no session/title/agent", never a parse error.
    let empty: SessionCommand = serde_json::from_str("{}").unwrap();
    assert!(empty.session_id.is_empty() && empty.title.is_empty() && empty.agent.is_empty());
}

#[test]
fn parse_hub_url_removes_trailing_slash() {
    assert_eq!(parse_hub_url("http://hub:8080/"), "http://hub:8080");
}

#[test]
fn request_target_is_the_path_and_query() {
    assert_eq!(
        request_target("http://hub:8080/api/nodes/join?retry=1"),
        "/api/nodes/join?retry=1"
    );
    assert_eq!(request_target("http://hub:8080"), "/");
}

#[test]
fn merged_sessions_keeps_scans_and_appends_live_rows() {
    let summary = |id: &str, agent: &str| SessionSummary {
        id: id.to_string(),
        title: id.to_string(),
        cwd: "/tmp".to_string(),
        fd_node: None,
        fd_agent: Some(agent.to_string()),
        fd_status: None,
    };
    // A report replaces the Hub's whole list, so a live row the scan already
    // returned must not be duplicated, while one the scan cannot see (a
    // session just started) must be appended or the Hub drops it. The same
    // id under another agent is a different row.
    let scanned = vec![summary("s1", "amp")];
    let live = vec![
        summary("s1", "amp"),
        summary("s1", "other"),
        summary("s2", "amp"),
    ];
    let merged = merged_sessions(&scanned, &live);
    let rows: Vec<(&str, Option<&str>)> = merged
        .iter()
        .map(|row| (row.id.as_str(), row.fd_agent.as_deref()))
        .collect();
    assert_eq!(
        rows,
        vec![
            ("s1", Some("amp")),
            ("s1", Some("other")),
            ("s2", Some("amp"))
        ]
    );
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

    let root = merge_registry(Vec::new(), &["/".to_string()]);
    assert_eq!(root[0].id, "/");
}

#[test]
fn key_file_is_created_private_and_reloaded() {
    let dir = std::env::temp_dir().join(format!("foundry-node-key-{}", std::process::id()));
    let cleared = std::fs::remove_dir_all(&dir).is_ok();
    assert!(
        cleared || !dir.exists(),
        "stale key dir could not be cleared"
    );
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
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            identity_key_path(&dir),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        load_or_create_key(&dir).unwrap();
        assert_eq!(mode_of(&identity_key_path(&dir)), 0o600);
    }
    std::fs::write(identity_key_path(&dir), b"not-hex").unwrap();
    assert!(load_or_create_key(&dir).is_err());
    std::fs::write(identity_key_path(&dir), b"aabb").unwrap();
    assert!(load_or_create_key(&dir).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn key_creation_replaces_a_leftover_staging_file() {
    let dir = temp_dir("key-leftover");
    let staging = identity_key_path(&dir).with_extension(format!("tmp-{}", std::process::id()));
    std::fs::write(&staging, b"leftover").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    let key = load_or_create_key(&dir).unwrap();
    let reloaded = load_or_create_key(&dir).unwrap();
    assert_eq!(key.fingerprint(), reloaded.fingerprint());
    assert!(!staging.exists(), "the leftover staging file was kept");
    assert_eq!(mode_of(&identity_key_path(&dir)), 0o600);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Runs the whole check in a child with a zero file-size limit: the write
/// fails before the parent inspects the leftover file's mode.
#[cfg(unix)]
#[test]
fn key_staging_is_owner_only_when_the_write_fails() {
    let limited_dir = std::env::var_os("FD_KEY_STAGING_LIMIT_DIR").map(PathBuf::from);
    let limited = limited_dir.is_some();
    let dir = limited_dir.unwrap_or_else(|| temp_dir("key-staging-limit"));
    let mut child = None;
    if !limited {
        child = Some(spawn_limited_test(
            "tests::key_staging_is_owner_only_when_the_write_fails",
            ("FD_KEY_STAGING_LIMIT_DIR", &dir),
        ));
    }
    let waited = child.map(|mut child| (child.wait().unwrap(), child.id()));
    let result = load_or_create_key(&dir);
    raise_file_size_limit();
    assert_eq!(result.is_err(), limited, "unexpected key write result");
    if let Some((status, pid)) = waited {
        assert!(status.success(), "the limited child failed: {status:?}");
        let staging = identity_key_path(&dir).with_extension(format!("tmp-{pid}"));
        assert_eq!(
            mode_of(&staging),
            0o600,
            "the staging key was readable by others"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn write_private_tightens_the_mode_before_writing() {
    use std::os::unix::fs::PermissionsExt;
    let limited_path = std::env::var_os("FD_WRITE_PRIVATE_LIMIT_FILE").map(PathBuf::from);
    let limited = limited_path.is_some();
    let child_path = limited_path.unwrap_or_else(|| temp_dir("write-private").join("secret.json"));
    let own_dir = temp_dir("write-private-own");
    let mut child = None;
    if !limited {
        // A stale config with loose permissions and old content.
        std::fs::write(&child_path, b"stale").unwrap();
        std::fs::set_permissions(&child_path, std::fs::Permissions::from_mode(0o644)).unwrap();
        child = Some(spawn_limited_test(
            "tests::write_private_tightens_the_mode_before_writing",
            ("FD_WRITE_PRIVATE_LIMIT_FILE", &child_path),
        ));
    }
    let waited = child.map(|mut child| child.wait().unwrap());
    // In the child this write runs under the zero limit on the stale file;
    // the parent writes a healthy file so both outcomes run.
    let target = if limited {
        child_path.clone()
    } else {
        own_dir.join("secret.json")
    };
    let result = write_private(&target, b"new secret contents");
    raise_file_size_limit();
    assert_eq!(result.is_err(), limited, "unexpected write result");
    std::fs::remove_dir_all(own_dir).unwrap();
    if let Some(status) = waited {
        assert!(status.success(), "the limited child failed: {status:?}");
        assert_eq!(
            mode_of(&child_path),
            0o600,
            "the old permissions survived a failed write"
        );
        std::fs::remove_dir_all(child_path.parent().unwrap()).unwrap();
    }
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
async fn heartbeat_loop_retries_after_hub_errors() {
    let (hub, calls) = stub_hub(|_, _body| StubReply::error(500, "hub down")).await;
    let (scan, _scan_receiver) = tokio::sync::mpsc::channel(1);
    let task = tokio::spawn(run_heartbeat_loop(
        reqwest::Client::new(),
        hub,
        HeartbeatRequest {
            node_name: "n".to_string(),
            last_scan_epoch: 0,
        },
        KeyPair::from_bytes([1u8; 32]),
        scan,
        Duration::from_millis(10),
    ));
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while calls.lock().unwrap().len() < 3 && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(
        calls.lock().unwrap().len() >= 3,
        "the heartbeat did not retry after hub errors"
    );
    assert!(
        !task.is_finished(),
        "one hub error ended the heartbeat loop"
    );
    task.abort();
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
    // An empty data dir cannot be made absolute, so it is rejected instead of
    // being passed to agents as their cwd.
    std::env::set_var("FDNODE_DATA_DIR", "");
    assert!(Config::from_env().is_err());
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
        "FDHUB_URL",
        "FDNODE_NAME",
        "FDNODE_DATA_DIR",
        "FDRESUME_SESSION",
        "FDRESUME_BIN",
    ] {
        std::env::remove_var(key);
    }
    let config = Config::from_env().unwrap();
    assert_eq!(config.hub, "http://127.0.0.1:8080");
    assert_eq!(config.name, "fdnode");
    // The default data dir is made absolute: agents receive it as their cwd
    // and reject a relative path.
    assert_eq!(
        config.base,
        std::path::absolute("data/node").unwrap(),
        "the default data dir must be absolute"
    );
    assert!(config.resume_session.is_none());
    assert!(config.resume_bin.is_none());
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

struct StubReply {
    status: u16,
    body: String,
    truncated: bool,
}

impl StubReply {
    fn ok(body: impl Into<String>) -> Self {
        Self {
            status: 200,
            body: body.into(),
            truncated: false,
        }
    }

    fn error(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            body: body.into(),
            truncated: false,
        }
    }

    fn truncated() -> Self {
        Self {
            status: 500,
            body: "partial".to_string(),
            truncated: true,
        }
    }
}

type StubHandler = dyn Fn(&str, &[u8]) -> StubReply + Send + Sync;

/// Minimal HTTP hub: one request per connection, `connection: close`, and
/// a path-driven reply, so node network code can run without a real hub.
async fn stub_hub(
    handler: impl Fn(&str, &[u8]) -> StubReply + Send + Sync + 'static,
) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hub = format!("http://{}", listener.local_addr().unwrap());
    let calls = Arc::new(Mutex::new(Vec::new()));
    let handler: Arc<StubHandler> = Arc::new(handler);
    let listener_calls = calls.clone();
    tokio::spawn(async move {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            let handler = handler.clone();
            let calls = listener_calls.clone();
            tokio::spawn(async move { serve_http(socket, &*handler, &calls).await });
        }
    });
    (hub, calls)
}

async fn serve_http(
    mut socket: tokio::net::TcpStream,
    handler: &StubHandler,
    calls: &Mutex<Vec<String>>,
) {
    use tokio::io::AsyncWriteExt;
    let mut buffer = Vec::new();
    if !read_until(&mut socket, &mut buffer, |data| {
        data.windows(4).any(|window| window == b"\r\n\r\n")
    })
    .await
    {
        return;
    }
    let head_end = buffer
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap()
        + 4;
    let head = String::from_utf8_lossy(&buffer[..head_end]).to_string();
    let mut request_line = head.lines().next().unwrap_or_default().split_whitespace();
    let method = request_line.next().unwrap_or_default().to_string();
    let path = request_line.next().unwrap_or_default().to_string();
    let length = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    read_until(&mut socket, &mut buffer, |data| {
        data.len() >= head_end + length
    })
    .await;
    calls.lock().unwrap().push(format!("{method} {path}"));
    let body_end = (head_end + length).min(buffer.len());
    let reply = handler(&path, &buffer[head_end..body_end]);
    let body = reply.body.as_bytes();
    let length = if reply.truncated {
        body.len() + 8
    } else {
        body.len()
    };
    let head = format!(
        "HTTP/1.1 {} X\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n",
        reply.status
    );
    socket.write_all(head.as_bytes()).await.unwrap();
    socket.write_all(body).await.unwrap();
    socket.shutdown().await.unwrap();
}

async fn read_until(
    socket: &mut tokio::net::TcpStream,
    buffer: &mut Vec<u8>,
    done: impl Fn(&[u8]) -> bool,
) -> bool {
    use tokio::io::AsyncReadExt;
    let mut chunk = [0u8; 4096];
    while !done(buffer) {
        let read = socket.read(&mut chunk).await.unwrap_or(0);
        if read == 0 {
            return false;
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
    true
}

/// Unauthenticated GET used by tests to read stub replies and to prove a
/// plain request fails the same way the signed ones do.
async fn fetch_json<T: serde::de::DeserializeOwned>(
    client: &reqwest::Client,
    url: &str,
) -> Result<T, Box<dyn std::error::Error>> {
    let response = client.get(url).send().await?;
    let text = checked_body(response, &format!("GET {url}")).await?;
    Ok(serde_json::from_str(&text)?)
}

fn temp_dir(name: &str) -> PathBuf {
    let id = SCRIPT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("foundry-node-{name}-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn node_script(body: &str) -> PathBuf {
    let path = temp_dir("script").join("agent.sh");
    std::fs::write(&path, body).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

/// ACP agent that answers `initialize` and `session/resume`, and replies to
/// `session/list` with `list_result`.
fn agent_script(list_result: &str) -> PathBuf {
    node_script(&format!(
        r#"#!/bin/sh
while read line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"protocolVersion\":1}}}}" ;;
    *'"session/list"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{list_result}}}" ;;
    *'"session/new"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"sessionId\":\"new-s1\"}}}}" ;;
    *'"session/resume"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"sessionId\":\"s1\"}}}}" ;;
  esac
done
"#
    ))
}

/// Agent that answers `session/new` with an empty result object.
fn agent_without_a_session_id() -> PathBuf {
    node_script(
        r#"#!/bin/sh
while read line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/new"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{}}" ;;
  esac
done
"#,
    )
}

fn agent_with_resume_error() -> PathBuf {
    node_script(
        r#"#!/bin/sh
while read line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/resume"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-1,\"message\":\"cannot resume\"}}" ;;
  esac
done
"#,
    )
}

fn registry_entry_json(id: &str, distribution: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "name": id,
        "version": "1",
        "description": "",
        "repository": "",
        "license": "",
        "icon": "",
        "distribution": distribution,
        "authMethods": [],
    })
}

fn test_config(hub: &str, base: PathBuf) -> Config {
    Config {
        hub: hub.to_string(),
        token: "join".to_string(),
        name: "node-a".to_string(),
        base,
        resume_session: None,
        resume_bin: None,
        heartbeat_interval: Duration::from_millis(20),
    }
}

/// Re-runs one test of this binary in a child process whose file-size
/// limit is zero, so the next file write fails. SIGXFSZ is ignored so the
/// failed write is an ordinary error and the child can finish normally.
#[cfg(unix)]
fn spawn_limited_test(name: &str, env: (&str, &Path)) -> std::process::Child {
    let exe = std::env::current_exe().unwrap();
    std::process::Command::new("sh")
        .arg("-c")
        // Only the soft limit, so the child can lift it again before it
        // writes its coverage profile.
        .arg(format!(
            "trap '' XFSZ; ulimit -S -f 0; exec \"$0\" --exact {name}"
        ))
        .arg(exe)
        .env(env.0, env.1)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap()
}

/// Undoes the child's zero file-size limit so it can write its coverage
/// profile. A no-op in the parent, whose limit is already at the maximum.
#[cfg(unix)]
fn raise_file_size_limit() {
    let mut current = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    if unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut current) } == 0
        && current.rlim_cur < current.rlim_max
    {
        let raised = libc::rlimit {
            rlim_cur: current.rlim_max,
            rlim_max: current.rlim_max,
        };
        assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &raised) }, 0);
    }
}

#[cfg(unix)]
fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[tokio::test]
async fn agent_bin_resolves_auto_and_reports_missing_binaries() {
    let key = KeyPair::from_bytes([1u8; 32]);
    let agent = node_script("#!/bin/sh\n");
    let (hub, _calls) = stub_hub({
        let agent = agent.to_string_lossy().to_string();
        move |path, _body| match path {
            "/api/nodes/registry/bins" => StubReply::ok("[]"),
            "/api/nodes/registry" => StubReply::ok(
                serde_json::json!([
                    registry_entry_json("amp", &agent),
                    registry_entry_json("nobin", ""),
                ])
                .to_string(),
            ),
            other => StubReply::error(404, format!("unexpected {other}")),
        }
    })
    .await;
    let client = reqwest::Client::new();
    assert_eq!(
        agent_bin(&client, &hub, "自动选择", &key).await.unwrap(),
        agent
    );
    assert_eq!(agent_bin(&client, &hub, "amp", &key).await.unwrap(), agent);
    let error = agent_bin(&client, &hub, "nobin", &key).await.unwrap_err();
    assert!(error.to_string().contains("has no binary"));
    let unknown = fetch_json::<serde_json::Value>(&client, &format!("{hub}/nope")).await;
    assert!(unknown.is_err());
}

#[tokio::test]
async fn run_joins_scans_reports_and_stops_on_shutdown() {
    let agent = agent_script(r#"{"sessions":[]}"#);
    let list_error = agent_script(r#"{}"#);
    let base = temp_dir("run");
    let heartbeats = Arc::new(AtomicU64::new(0));
    let (hub, calls) = stub_hub({
        let agent = agent.to_string_lossy().to_string();
        let list_error = list_error.to_string_lossy().to_string();
        let heartbeats = heartbeats.clone();
        move |path, _body| match path {
            "/api/nodes/join" => StubReply::ok("{}"),
            "/api/nodes/registry/bins" => StubReply::ok(serde_json::json!([agent]).to_string()),
            "/api/nodes/registry" => StubReply::ok(
                serde_json::json!([
                    registry_entry_json("amp", &agent),
                    registry_entry_json("broken", &list_error),
                ])
                .to_string(),
            ),
            "/api/nodes/agents" | "/api/nodes/sessions" => StubReply::ok("{}"),
            "/api/nodes/heartbeat" => {
                let epoch = if heartbeats.fetch_add(1, Ordering::Relaxed) < 2 {
                    1
                } else {
                    2
                };
                StubReply::ok(format!("{{\"ok\":true,\"scan_epoch\":{epoch}}}"))
            }
            other => StubReply::error(404, format!("unexpected {other}")),
        }
    })
    .await;
    let config = Config {
        resume_session: Some("s1".to_string()),
        resume_bin: Some(agent),
        ..test_config(&hub, base)
    };
    let shutdown_calls = calls.clone();
    let shutdown = async move {
        loop {
            let scans = shutdown_calls
                .lock()
                .unwrap()
                .iter()
                .filter(|call| call.as_str() == "POST /api/nodes/agents")
                .count();
            if scans >= 3 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let result = tokio::time::timeout(Duration::from_secs(10), run(config, shutdown))
        .await
        .unwrap();
    assert!(result.is_ok(), "{:?}", result.err());
    let calls = calls.lock().unwrap().clone();
    assert!(calls.iter().any(|call| call == "POST /api/nodes/join"));
    assert!(calls.iter().any(|call| call == "POST /api/nodes/sessions"));
    let unknown =
        fetch_json::<serde_json::Value>(&reqwest::Client::new(), &format!("{hub}/nope")).await;
    assert!(unknown.is_err());
}

#[tokio::test]
async fn heartbeats_continue_while_a_registry_scan_runs() {
    // The agent takes a second to answer the handshake, so the scan that
    // the first heartbeat triggers is long enough to observe.
    let slow_agent = node_script(
        r#"#!/bin/sh
sleep 1
while read line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/list"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessions\":[]}}" ;;
  esac
done
"#,
    );
    let heartbeats = Arc::new(AtomicU64::new(0));
    let heartbeats_during_scan = Arc::new(AtomicU64::new(u64::MAX));
    let (hub, _calls) = stub_hub({
        let slow_agent = slow_agent.to_string_lossy().to_string();
        let heartbeats = heartbeats.clone();
        let heartbeats_during_scan = heartbeats_during_scan.clone();
        let agents = Arc::new(AtomicU64::new(0));
        move |path, _body| match path {
            "/api/nodes/join" => StubReply::ok("{}"),
            "/api/nodes/registry/bins" => StubReply::ok("[]"),
            "/api/nodes/registry" => StubReply::ok(
                serde_json::json!([registry_entry_json("slow", &slow_agent)]).to_string(),
            ),
            "/api/nodes/agents" => {
                if agents.fetch_add(1, Ordering::Relaxed) == 1 {
                    // Second report: the heartbeat-triggered scan is done.
                    heartbeats_during_scan
                        .store(heartbeats.load(Ordering::Relaxed), Ordering::Relaxed);
                }
                StubReply::ok("{}")
            }
            "/api/nodes/sessions" => StubReply::ok("{}"),
            "/api/nodes/heartbeat" => {
                heartbeats.fetch_add(1, Ordering::Relaxed);
                StubReply::ok("{\"ok\":true,\"scan_epoch\":1}")
            }
            other => StubReply::error(404, format!("unexpected {other}")),
        }
    })
    .await;
    let observed = heartbeats_during_scan.clone();
    let shutdown = async move {
        while observed.load(Ordering::Relaxed) == u64::MAX {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let result = tokio::time::timeout(
        Duration::from_secs(10),
        run(test_config(&hub, temp_dir("scan-offload")), shutdown),
    )
    .await
    .unwrap();
    assert!(result.is_ok(), "{:?}", result.err());
    let during = heartbeats_during_scan.load(Ordering::Relaxed);
    assert!(
        during >= 3,
        "only {during} heartbeats ran while the scan blocked the loop"
    );
    let unknown =
        fetch_json::<serde_json::Value>(&reqwest::Client::new(), &format!("{hub}/nope")).await;
    assert!(unknown.is_err());
}

#[tokio::test]
async fn heartbeat_loop_reports_in_without_waiting_a_period() {
    // The node must show up as online right after joining; waiting a full
    // interval before the first heartbeat leaves it invisible meanwhile.
    let (hub, calls) = stub_hub(|_, _body| StubReply::ok("{\"ok\":true,\"scan_epoch\":0}")).await;
    let (scan, _scan_receiver) = tokio::sync::mpsc::channel(1);
    let task = tokio::spawn(run_heartbeat_loop(
        reqwest::Client::new(),
        hub,
        HeartbeatRequest {
            node_name: "n".to_string(),
            last_scan_epoch: 0,
        },
        KeyPair::from_bytes([1u8; 32]),
        scan,
        Duration::from_secs(30),
    ));
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while calls.lock().unwrap().is_empty() && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(
        !calls.lock().unwrap().is_empty(),
        "the first heartbeat waited for a whole interval"
    );
    task.abort();
}

/// The kernel closes the agent's pipe before the child becomes waitable,
/// so exit checks poll instead of trusting a single try_wait.
async fn wait_until_exited(process: &mut acp_client::AcpProcess, attempts: usize) -> bool {
    for _ in 0..attempts {
        if process.has_exited() {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    process.has_exited()
}

#[tokio::test]
async fn exited_agent_sessions_are_reaped() {
    let exited = node_script("#!/bin/sh\nexit 0\n");
    let alive = node_script("#!/bin/sh\nsleep 30\n");
    let mut sessions = vec![live_session(&exited, "s1"), live_session(&alive, "s2")];
    // The request fails only once the agent's output closes, which means
    // the process has exited.
    assert!(sessions[0].process.session_list("/tmp").is_err());
    assert!(
        wait_until_exited(&mut sessions[0].process, 100).await,
        "the agent should have exited"
    );
    assert!(
        !wait_until_exited(&mut sessions[1].process, 2).await,
        "the live agent should be kept"
    );
    reap_sessions(&mut sessions);
    assert_eq!(sessions.len(), 1, "the exited agent was kept");
    assert_eq!(sessions[0].summary.id, "s2");
    assert!(!sessions[0].process.has_exited());
}

fn live_session(script: &std::path::Path, id: &str) -> LiveSession {
    LiveSession {
        summary: SessionSummary {
            id: id.to_string(),
            title: id.to_string(),
            cwd: "/tmp".to_string(),
            fd_node: None,
            fd_agent: None,
            fd_status: None,
        },
        process: acp_client::AcpProcess::start(script).unwrap(),
    }
}

#[tokio::test]
async fn run_executes_hub_commands() {
    let agent = agent_script(r#"{\"sessions\":[]}"#);
    let base = temp_dir("commands");
    std::fs::create_dir_all(&base).unwrap();
    std::fs::write(base.join("agent-config.json"), b"{}").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            base.join("agent-config.json"),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
    }
    let heartbeats = Arc::new(AtomicU64::new(0));
    // The command results the node posts back: the only place where the
    // ok flag and detail text of each executed command are visible.
    let results = Arc::new(Mutex::new(Vec::new()));
    // The session reports sent after a session command: the Hub's list is
    // replaced by each report, so it must already contain the started row.
    let session_reports = Arc::new(Mutex::new(Vec::new()));
    let (hub, calls) = stub_hub({
        let agent = agent.to_string_lossy().to_string();
        let heartbeats = heartbeats.clone();
        let results = results.clone();
        let session_reports = session_reports.clone();
        move |path, body| match path {
            "/api/nodes/join" => StubReply::ok("{}"),
            "/api/nodes/registry/bins" => StubReply::ok(serde_json::json!([agent]).to_string()),
            "/api/nodes/registry" => StubReply::ok(
                serde_json::json!([registry_entry_json("amp", &agent)]).to_string(),
            ),
            "/api/nodes/commands" => {
                let posted: serde_json::Value = serde_json::from_slice(body).unwrap();
                for result in posted["results"].as_array().unwrap() {
                    results.lock().unwrap().push(result.clone());
                }
                StubReply::ok("{}")
            }
            "/api/nodes/sessions" => {
                let posted: serde_json::Value = serde_json::from_slice(body).unwrap();
                session_reports.lock().unwrap().push(posted);
                StubReply::ok("{}")
            }
            "/api/nodes/agents" => StubReply::ok("{}"),
            "/api/nodes/heartbeat" => {
                let first = heartbeats.fetch_add(1, Ordering::Relaxed) == 0;
                let commands = if first {
                    serde_json::json!([
                        { "id": 1, "kind": "配置同步", "payload": serde_json::json!({"environment":"主环境","config_version":2,"config":{}}).to_string() },
                        { "id": 2, "kind": "启动会话", "payload": serde_json::json!({"session_id":"s1","title":"新会话","agent":"amp"}).to_string() },
                        { "id": 3, "kind": "恢复会话", "payload": serde_json::json!({"session_id":"s1","agent":"amp"}).to_string() },
                        { "id": 4, "kind": "未知命令", "payload": "{}" },
                    ])
                } else {
                    serde_json::json!([])
                };
                StubReply::ok(
                    serde_json::json!({"ok": true, "scan_epoch": 0, "commands": commands})
                        .to_string(),
                )
            }
            other => StubReply::error(404, format!("unexpected {other}")),
        }
    })
    .await;
    let config = test_config(&hub, base.clone());
    let shutdown_calls = calls.clone();
    let shutdown_heartbeats = heartbeats.clone();
    let shutdown = async move {
        loop {
            let posted = shutdown_calls
                .lock()
                .unwrap()
                .iter()
                .filter(|call| call.as_str() == "POST /api/nodes/commands")
                .count();
            // The second heartbeat is the empty-command reply, so waiting
            // for it also proves a quiet heartbeat is harmless.
            if posted >= 4 && shutdown_heartbeats.load(Ordering::Relaxed) >= 2 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let result = tokio::time::timeout(Duration::from_secs(10), run(config, shutdown))
        .await
        .unwrap();
    assert!(result.is_ok(), "{:?}", result.err());
    let delivered: serde_json::Value =
        serde_json::from_slice(&std::fs::read(base.join("agent-config.json")).unwrap()).unwrap();
    assert_eq!(delivered["environment"], "主环境");
    assert_eq!(delivered["config_version"], 2);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(base.join("agent-config.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
    let results = results.lock().unwrap().clone();
    assert_eq!(results.len(), 4, "one result per command: {results:?}");
    assert_eq!(results[0]["id"], 1);
    assert_eq!(results[0]["ok"], true);
    assert!(results[0]["detail"].as_str().unwrap().contains("已写入"));
    assert_eq!(results[1]["id"], 2);
    assert_eq!(results[1]["ok"], true, "{}", results[1]);
    assert!(results[1]["detail"]
        .as_str()
        .unwrap()
        .contains("新会话 已启动：new-s1"));
    assert_eq!(results[2]["id"], 3);
    assert_eq!(results[2]["ok"], true, "{}", results[2]);
    assert!(results[2]["detail"].as_str().unwrap().contains("s1 已恢复"));
    assert_eq!(results[3]["id"], 4);
    assert_eq!(results[3]["ok"], false);
    assert!(results[3]["detail"]
        .as_str()
        .unwrap()
        .contains("unknown command"));
    let unknown =
        fetch_json::<serde_json::Value>(&reqwest::Client::new(), &format!("{hub}/nope")).await;
    assert!(unknown.is_err());
    // Each report replaces the Hub's whole list: the initial scan reports
    // nothing, and every session command reports the rows it just started
    // so they stay visible until the next scan.
    let reports = session_reports.lock().unwrap().clone();
    let rows = |report: &serde_json::Value| -> Vec<String> {
        report["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                format!(
                    "{}:{}",
                    row["id"].as_str().unwrap(),
                    row["fd_agent"].as_str().unwrap()
                )
            })
            .collect()
    };
    assert_eq!(rows(&reports[0]), Vec::<String>::new());
    assert_eq!(rows(&reports[1]), vec!["new-s1:amp"]);
    assert_eq!(rows(&reports[2]), vec!["new-s1:amp", "s1:amp"]);
    std::fs::remove_dir_all(base).unwrap();
}

#[tokio::test]
async fn session_commands_report_agent_and_payload_errors() {
    let key = KeyPair::from_bytes([1u8; 32]);
    let broken = node_script(
        r#"#!/bin/sh
while read line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/new"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-1,\"message\":\"cannot create\"}}" ;;
    *'"session/resume"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-1,\"message\":\"cannot resume\"}}" ;;
  esac
done
"#,
    );
    let empty = agent_without_a_session_id();
    let (hub, _calls) = stub_hub({
        let broken = broken.to_string_lossy().to_string();
        let empty = empty.to_string_lossy().to_string();
        move |path, _body| match path {
            "/api/nodes/registry/bins" => StubReply::ok("[]"),
            "/api/nodes/registry" => StubReply::ok(
                serde_json::json!([
                    registry_entry_json("bad", &broken),
                    registry_entry_json("empty", &empty),
                ])
                .to_string(),
            ),
            other => StubReply::error(404, format!("unexpected {other}")),
        }
    })
    .await;
    let config = test_config(&hub, temp_dir("session-errors"));
    let client = reqwest::Client::new();
    let mut sessions = Vec::new();
    let start = NodeCommand {
        id: 1,
        kind: "启动会话".to_string(),
        payload: serde_json::json!({ "title": "t", "agent": "bad" }).to_string(),
    };
    let (ok, detail) = execute_command(&start, &config, &client, &key, &mut sessions).await;
    assert!(!ok);
    assert!(detail.contains("session/new failed: cannot create"));
    let resume = NodeCommand {
        id: 2,
        kind: "恢复会话".to_string(),
        payload: serde_json::json!({ "session_id": "s1", "agent": "bad" }).to_string(),
    };
    let (ok, detail) = execute_command(&resume, &config, &client, &key, &mut sessions).await;
    assert!(!ok);
    assert!(detail.contains("session/resume failed: cannot resume"));
    let missing = NodeCommand {
        id: 3,
        kind: "启动会话".to_string(),
        payload: serde_json::json!({ "agent": "missing" }).to_string(),
    };
    let (ok, detail) = execute_command(&missing, &config, &client, &key, &mut sessions).await;
    assert!(!ok);
    assert!(detail.contains("agent missing not found"));
    let bad_payload = NodeCommand {
        id: 4,
        kind: "配置同步".to_string(),
        payload: "not-json".to_string(),
    };
    let (ok, detail) = execute_command(&bad_payload, &config, &client, &key, &mut sessions).await;
    assert!(!ok);
    assert!(!detail.is_empty());
    // A reply without a session id is not a started session.
    let empty = NodeCommand {
        id: 5,
        kind: "启动会话".to_string(),
        payload: serde_json::json!({ "title": "t", "agent": "empty" }).to_string(),
    };
    let (ok, detail) = execute_command(&empty, &config, &client, &key, &mut sessions).await;
    assert!(!ok);
    assert!(detail.contains("session/new did not return a sessionId"));
    assert!(sessions.is_empty());
    let unknown =
        fetch_json::<serde_json::Value>(&reqwest::Client::new(), &format!("{hub}/nope")).await;
    assert!(unknown.is_err());
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn run_reports_resume_errors() {
    let (hub, _calls) = stub_hub(|_, _| StubReply::ok("{}")).await;
    let config = Config {
        resume_session: Some("s1".to_string()),
        resume_bin: Some(agent_with_resume_error()),
        ..test_config(&hub, temp_dir("resume"))
    };
    let error = run(config, std::future::pending::<()>()).await.unwrap_err();
    assert!(error
        .to_string()
        .contains("session/resume failed: cannot resume"));
}

#[tokio::test]
async fn startup_resume_keeps_the_agent_process_alive() {
    let (hub, calls) = stub_hub(|path, _body| match path {
        "/api/nodes/join" => StubReply::ok("{}"),
        "/api/nodes/registry/bins" => StubReply::ok("[]"),
        "/api/nodes/registry" => StubReply::ok("[]"),
        "/api/nodes/agents" | "/api/nodes/sessions" => StubReply::ok("{}"),
        "/api/nodes/heartbeat" => {
            StubReply::ok("{\"ok\":true,\"scan_epoch\":0,\"commands\":[]}".to_string())
        }
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let base = temp_dir("resume-kept");
    let marker = base.join("agent.pid");
    let agent = node_script(&format!(
        r#"#!/bin/sh
echo $$ > "{marker}"
while read line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"protocolVersion\":1}}}}" ;;
    *'"session/resume"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"sessionId\":\"s1\"}}}}" ;;
  esac
done
"#,
        marker = marker.display()
    ));
    let config = Config {
        resume_session: Some("s1".to_string()),
        resume_bin: Some(agent),
        ..test_config(&hub, base.clone())
    };
    let shutdown = async move {
        loop {
            let pid = std::fs::read_to_string(&marker).unwrap_or_default();
            let pid = pid.trim().to_string();
            let heartbeats = calls
                .lock()
                .unwrap()
                .iter()
                .filter(|call| call.as_str() == "POST /api/nodes/heartbeat")
                .count();
            // Wait for a heartbeat so the quiet-command reply is exercised
            // while the resumed process must still be alive.
            if !pid.is_empty() && heartbeats >= 1 {
                #[cfg(unix)]
                {
                    // Dropping the process handle at startup would kill it.
                    let alive = std::process::Command::new("kill")
                        .args(["-0", &pid])
                        .status()
                        .map(|status| status.success())
                        .unwrap_or(false);
                    assert!(alive, "the resumed agent process was stopped");
                }
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let result = tokio::time::timeout(Duration::from_secs(10), run(config, shutdown))
        .await
        .unwrap();
    assert!(result.is_ok(), "{:?}", result.err());
    let unknown =
        fetch_json::<serde_json::Value>(&reqwest::Client::new(), &format!("{hub}/nope")).await;
    assert!(unknown.is_err());
    std::fs::remove_dir_all(base).unwrap();
}

#[tokio::test]
async fn hub_client_times_out_on_a_silent_hub() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hub = format!("http://{}", listener.local_addr().unwrap());
    let client = hub_client(
        Duration::from_millis(50),
        Duration::from_millis(50),
        Duration::from_millis(200),
    )
    .unwrap();
    let started = std::time::Instant::now();
    let url = format!("{hub}/api/registry");
    // The accepted connection is held open and never answered, so only the
    // client timeouts can end the request.
    let (result, accepted) = tokio::join!(
        tokio::time::timeout(
            Duration::from_secs(5),
            fetch_json::<serde_json::Value>(&client, &url),
        ),
        listener.accept(),
    );
    let (held, _) = accepted.unwrap();
    assert!(result.is_ok(), "the request never returned");
    assert!(result.unwrap().is_err(), "a silent hub must fail");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "the request took {:?}",
        started.elapsed()
    );
    drop(held);
}

#[tokio::test]
async fn signed_post_reports_unparsable_replies() {
    let (hub, _calls) = stub_hub(|_, _| StubReply::ok("not-json")).await;
    let key = KeyPair::from_bytes([1u8; 32]);
    let error = post_signed_json::<_, serde_json::Value>(
        &reqwest::Client::new(),
        &format!("{hub}/api/nodes/heartbeat"),
        &serde_json::json!({}),
        &key,
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("expected"), "{error}");
}

#[tokio::test]
async fn run_propagates_hub_failures() {
    let base = temp_dir("errors");

    let (hub, _calls) = stub_hub(|_, _| StubReply::error(500, "join refused")).await;
    let error = run(
        test_config(&hub, base.clone()),
        std::future::pending::<()>(),
    )
    .await
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("POST {hub}/api/nodes/join failed: 500 Internal Server Error join refused")
    );

    let (hub, _calls) = stub_hub(|_, _| StubReply::truncated()).await;
    let error = run(
        test_config(&hub, base.clone()),
        std::future::pending::<()>(),
    )
    .await
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("POST {hub}/api/nodes/join failed: 500 Internal Server Error <unreadable body: error decoding response body>")
    );

    let (hub, _calls) = stub_hub(|path, _body| match path {
        "/api/nodes/join" => StubReply::ok("{}"),
        _ => StubReply::error(500, "registry down"),
    })
    .await;
    let error = run(
        test_config(&hub, base.clone()),
        std::future::pending::<()>(),
    )
    .await
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        "GET /api/nodes/registry/bins failed: 500 Internal Server Error registry down"
    );

    let (hub, _calls) = stub_hub(|path, _body| match path {
        "/api/nodes/join" => StubReply::ok("{}"),
        _ => StubReply::ok("not-json"),
    })
    .await;
    let error = run(
        test_config(&hub, base.clone()),
        std::future::pending::<()>(),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("expected"));

    // A failing heartbeat must not end the node: agents keep running here
    // while the Hub is unreachable.
    let (hub, _calls) = stub_hub(|path, _body| match path {
        "/api/nodes/join" => StubReply::ok("{}"),
        "/api/nodes/registry/bins" => StubReply::ok("[]"),
        "/api/nodes/registry" => StubReply::ok("[]"),
        "/api/nodes/agents" | "/api/nodes/sessions" => StubReply::ok("{}"),
        _ => StubReply::error(500, "heartbeat down"),
    })
    .await;
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        run(test_config(&hub, base.clone()), async {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }),
    )
    .await
    .unwrap();
    assert!(
        result.is_ok(),
        "one heartbeat failure ended the node: {:?}",
        result.err()
    );

    let scans = Arc::new(AtomicU64::new(0));
    let (hub, _calls) = stub_hub({
        let scans = scans.clone();
        move |path, _body| match path {
            "/api/nodes/join" => StubReply::ok("{}"),
            "/api/nodes/registry/bins" => StubReply::ok("[]"),
            "/api/nodes/registry" => StubReply::ok("[]"),
            "/api/nodes/agents" => {
                if scans.fetch_add(1, Ordering::Relaxed) == 0 {
                    StubReply::ok("{}")
                } else {
                    StubReply::error(500, "scan down")
                }
            }
            "/api/nodes/sessions" => StubReply::ok("{}"),
            _ => StubReply::ok("{\"ok\":true,\"scan_epoch\":1}"),
        }
    })
    .await;
    let error = run(
        test_config(&hub, base.clone()),
        std::future::pending::<()>(),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("scan down"), "{error}");

    std::fs::remove_dir_all(base).unwrap();
}

#[tokio::test]
async fn heartbeat_loop_ignores_unchanged_epochs_and_stops_without_a_scan_receiver() {
    let (hub, calls) = stub_hub(|_, _body| StubReply::ok("{\"ok\":true,\"scan_epoch\":0}")).await;
    let (scan, mut scan_receiver) = tokio::sync::mpsc::channel(1);
    let task = tokio::spawn(run_heartbeat_loop(
        reqwest::Client::new(),
        hub,
        HeartbeatRequest {
            node_name: "n".to_string(),
            last_scan_epoch: 0,
        },
        KeyPair::from_bytes([1u8; 32]),
        scan,
        Duration::from_millis(10),
    ));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(calls.lock().unwrap().len() >= 2);
    // The Hub kept reporting epoch 0, which was already seen: no scan may be
    // queued. A loop that forwards every reply would fill the channel with
    // one Scan event and then block on the next send.
    assert!(
        scan_receiver.try_recv().is_err(),
        "an unchanged epoch was forwarded as a scan"
    );
    assert!(!task.is_finished());
    task.abort();

    let (hub, _calls) = stub_hub(|_, _body| StubReply::ok("{\"ok\":true,\"scan_epoch\":5}")).await;
    let (scan, scan_receiver) = tokio::sync::mpsc::channel(1);
    drop(scan_receiver);
    // A closed event channel ends the loop instead of spinning forever.
    run_heartbeat_loop(
        reqwest::Client::new(),
        hub,
        HeartbeatRequest {
            node_name: "n".to_string(),
            last_scan_epoch: 0,
        },
        KeyPair::from_bytes([1u8; 32]),
        scan,
        Duration::from_millis(10),
    )
    .await;

    let (hub, _calls) = stub_hub(|_, _| {
        StubReply::ok(
            "{\"ok\":true,\"scan_epoch\":0,\"commands\":[{\"id\":1,\"kind\":\"配置同步\",\"payload\":\"{}\"}]}",
        )
    })
    .await;
    let (events, event_receiver) = tokio::sync::mpsc::channel(1);
    drop(event_receiver);
    run_heartbeat_loop(
        reqwest::Client::new(),
        hub,
        HeartbeatRequest {
            node_name: "n".to_string(),
            last_scan_epoch: 0,
        },
        KeyPair::from_bytes([1u8; 32]),
        events,
        Duration::from_millis(10),
    )
    .await;
}

#[tokio::test]
async fn stub_hub_survives_a_client_that_disconnects_mid_request() {
    let (hub, _calls) = stub_hub(|_, _body| StubReply::ok("{}")).await;
    let mut socket = tokio::net::TcpStream::connect(hub.trim_start_matches("http://"))
        .await
        .unwrap();
    use tokio::io::AsyncWriteExt;
    socket
        .write_all(b"GET /partial HTTP/1.1\r\n")
        .await
        .unwrap();
    socket.shutdown().await.unwrap();
    let reply: serde_json::Value = fetch_json(&reqwest::Client::new(), &format!("{hub}/after"))
        .await
        .unwrap();
    assert_eq!(reply, serde_json::json!({}));
}
