use super::*;
use crate::test_support::with_read_id;
use base64::Engine;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

static SCRIPT_ID: AtomicUsize = AtomicUsize::new(0);

#[test]
fn version_flag_is_recognized() {
    assert!(wants_version(["--version"]));
    assert!(wants_version(["-V"]));
    assert!(!wants_version(["--help"]));
    assert!(!wants_version(Vec::<String>::new()));
    let text = version_text();
    assert!(text.starts_with("fdnode "));
    assert!(text.contains(env!("CARGO_PKG_VERSION")));
    assert!(text.contains("commit: "));
    assert!(text.contains("target: "));
    assert!(text.contains("built: "));
}

#[tokio::test]
async fn blocking_worker_panics_are_reported_as_errors() {
    let error = session::run_blocking(|| -> Result<(), String> { panic!("worker boom") })
        .await
        .unwrap_err();
    assert!(error.contains("工作区准备任务失败"), "{error}");
}

#[test]
fn build_epoch_is_rendered_or_passed_through() {
    assert_eq!(format_build_epoch("0"), "1970-01-01T00:00:00+00:00");
    assert_eq!(format_build_epoch("not-a-number"), "not-a-number");
}

#[test]
fn hostname_decoding_handles_success_failure_and_missing_nul() {
    assert_eq!(decode_hostname(0, b"devbox\0ignored"), "devbox");
    assert_eq!(decode_hostname(0, b"devbox"), "devbox");
    assert_eq!(decode_hostname(-1, b"devbox"), "unknown");
    assert!(!local_hostname().is_empty());
}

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
        serde_json::json!({"session_id":"s1","title":"t","agent":"amp","fd_bypass":false})
    );
    // Missing fields mean "no session/title/agent", never a parse error.
    let empty: SessionCommand = serde_json::from_str("{}").unwrap();
    assert!(empty.session_id.is_empty() && empty.title.is_empty() && empty.agent.is_empty());
}

#[test]
fn session_env_never_exposes_the_git_token() {
    let config = test_config("http://hub", temp_dir("env-token"));
    let mut request: SessionCommand = serde_json::from_str(r#"{"session_id":"s1"}"#).unwrap();
    request.fd_git_token = "super-secret".to_string();
    request.fd_model = "qwen3".to_string();
    let env = session_env(&request, &config.base).unwrap();
    assert!(env.iter().all(|(key, _value)| key != "FD_GIT_TOKEN"));
    assert!(!env.iter().any(|(_, value)| value.contains("super-secret")));
    std::fs::remove_dir_all(config.base).unwrap();
}

#[test]
fn parse_hub_url_removes_trailing_slash() {
    assert_eq!(parse_hub_url("http://hub:8080/"), "http://hub:8080");
}

#[test]
fn session_work_dir_honours_absolute_relative_default_and_file_errors() {
    let config = test_config("http://hub", temp_dir("workdir"));
    let mut request: SessionCommand =
        serde_json::from_str(r#"{"session_id":"1234567890xyz"}"#).unwrap();
    let default_dir = workspace::prepare_workspace(&request, &config, &workspace::ProcessGitExec)
        .unwrap()
        .cwd;
    assert_eq!(
        default_dir,
        config.work_dir.join("default").join("1234567890xyz")
    );

    let absolute = config.work_dir.join("abs-workdir").join("nested");
    request.fd_work_dir = absolute.to_string_lossy().to_string();
    assert_eq!(
        workspace::prepare_workspace(&request, &config, &workspace::ProcessGitExec)
            .unwrap()
            .cwd,
        absolute
    );

    request.fd_work_dir = temp_dir("outside-workdir")
        .join("escape")
        .to_string_lossy()
        .to_string();
    assert!(
        workspace::prepare_workspace(&request, &config, &workspace::ProcessGitExec)
            .unwrap_err()
            .contains("不在节点工作根目录")
    );

    request.fd_work_dir = "relative/sub".to_string();
    assert_eq!(
        workspace::prepare_workspace(&request, &config, &workspace::ProcessGitExec)
            .unwrap()
            .cwd,
        config.work_dir.join("relative/sub")
    );

    let blocked = config.work_dir.join("blocked");
    std::fs::write(&blocked, "not a directory").unwrap();
    request.fd_work_dir = "blocked".to_string();
    assert!(
        workspace::prepare_workspace(&request, &config, &workspace::ProcessGitExec)
            .unwrap_err()
            .contains("不是目录")
    );
    request.fd_work_dir = "blocked/child".to_string();
    assert!(
        workspace::prepare_workspace(&request, &config, &workspace::ProcessGitExec)
            .unwrap_err()
            .contains("无法创建工作目录")
    );
    request.fd_work_dir = String::new();
    request.fd_git_url = "https://example.invalid/a/b.git".to_string();
    assert_eq!(
        workspace::resolve_work_dir(&request, &config).unwrap(),
        config.work_dir.join("default").join("1234567890xyz")
    );
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn resume_without_session_ids_falls_through_to_a_fresh_command() {
    let (hub, _calls) = stub_hub(|path, _body| match path {
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok("[]"),
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let config = test_config(&hub, temp_dir("resume-empty-ids"));
    let client = reqwest::Client::new();
    let mut sessions = Vec::new();
    let key = KeyPair::from_bytes([1u8; 32]);
    let command = NodeCommand {
        id: 1,
        kind: COMMAND_RESUME_SESSION.to_string(),
        payload: serde_json::json!({ "fd_message": "继续" }).to_string(),
    };
    let outcome = execute_command(
        &command,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(!outcome.ok);
    assert!(sessions.is_empty());
    std::fs::remove_dir_all(config.base).unwrap();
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
        fd_updated_at: Some(0),
    };
    // A report replaces the Hub's whole list, so a live row the scan already
    // returned must not be duplicated, while one the scan cannot see (a
    // session just started) must be appended or the Hub drops it.
    let scanned = vec![summary("s1", "amp"), summary("s2", "amp")];
    let mut live = vec![summary("s1", "amp"), summary("s3", "amp")];
    live[0].fd_updated_at = Some(1);
    let merged = merged_sessions(&scanned, &live);
    let rows: Vec<(&str, Option<&str>, Option<i64>)> = merged
        .iter()
        .map(|row| (row.id.as_str(), row.fd_agent.as_deref(), row.fd_updated_at))
        .collect();
    // The live row wins for the id both sides know: it is the newest look.
    assert_eq!(
        rows,
        vec![
            ("s2", Some("amp"), Some(0)),
            ("s1", Some("amp"), Some(1)),
            ("s3", Some("amp"), Some(0))
        ]
    );
}

#[test]
fn merged_sessions_keeps_one_row_for_an_auto_selected_agent() {
    let summary = |id: &str, agent: &str| SessionSummary {
        id: id.to_string(),
        title: id.to_string(),
        cwd: "/tmp".to_string(),
        fd_node: None,
        fd_agent: Some(agent.to_string()),
        fd_updated_at: None,
    };
    // The web sends an empty agent when the user picks "自动选择"; `agent_bin`
    // resolves it to the real agent, so the live row and the scanned row agree
    // on the label and the session is listed once, resumable by that label.
    let scanned = vec![summary("s1", "amp")];
    let live = vec![summary("s1", "amp")];
    let merged = merged_sessions(&scanned, &live);
    let rows: Vec<(&str, Option<&str>)> = merged
        .iter()
        .map(|row| (row.id.as_str(), row.fd_agent.as_deref()))
        .collect();
    assert_eq!(rows, vec![("s1", Some("amp"))]);
}

#[test]
fn dedupe_entries_by_bin_keeps_one_entry_per_real_binary() {
    let bin = std::env::temp_dir().join(format!("foundry-node-dedupe-{}-bin", std::process::id()));
    std::fs::write(&bin, "x").unwrap();
    let shared = bin.to_string_lossy().into_owned();
    let entry = |id: &str, distribution: &str| RegistryEntry {
        id: id.to_string(),
        name: id.to_string(),
        version: "1".to_string(),
        description: String::new(),
        repository: String::new(),
        license: String::new(),
        icon: String::new(),
        distribution: distribution.to_string(),
        auth_methods: Vec::new(),
        fd_bin: String::new(),
        fd_args: Vec::new(),
    };
    let unique = dedupe_entries_by_bin(
        vec![entry("opencode", &shared), entry("opencode-v2", &shared)],
        &[],
    );
    assert_eq!(unique.len(), 1);
    assert_eq!(unique[0].id, "opencode");
    let missing = dedupe_entries_by_bin(
        vec![
            entry("missing-a", "missing-a"),
            entry("missing-b", "missing-b"),
        ],
        &[],
    );
    assert_eq!(missing.len(), 2);
    std::fs::remove_file(&bin).unwrap();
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
        fd_bin: String::new(),
        fd_args: Vec::new(),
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

#[test]
fn launch_for_entry_prefers_real_file_and_matches_manual_bins() {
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
        fd_bin: String::new(),
        fd_args: vec!["acp".to_string()],
    };
    let manual_bins = vec![manual.to_string_lossy().to_string()];
    let launch = launch_for_entry(&entry, &manual_bins).unwrap();
    assert_eq!(launch.bin, direct);
    assert_eq!(launch.args, vec!["acp"]);
    entry.distribution = "missing".to_string();
    let launch = launch_for_entry(&entry, &manual_bins).unwrap();
    assert_eq!(launch.bin, manual);
    entry.id = "unknown".to_string();
    assert!(launch_for_entry(&entry, &manual_bins).is_none());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn launch_for_entry_uses_registry_binary_name_from_path() {
    let entry = RegistryEntry {
        id: "sh".to_string(),
        name: "Shell".to_string(),
        version: String::new(),
        description: String::new(),
        repository: String::new(),
        license: String::new(),
        icon: String::new(),
        distribution: "binary".to_string(),
        auth_methods: Vec::new(),
        fd_bin: "sh".to_string(),
        fd_args: vec!["-c".to_string(), "true".to_string()],
    };
    let launch = launch_for_entry(&entry, &[]).expect("sh should be found on PATH");
    assert!(launch.bin.is_file());
    assert_eq!(launch.args, vec!["-c", "true"]);
    let dir = std::env::temp_dir().join(format!("foundry-path-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("present");
    std::fs::write(&file, b"").unwrap();
    assert_eq!(
        find_in_path_var("present", dir.as_os_str()),
        Some(file.clone())
    );
    assert_eq!(find_in_path_var("absent", dir.as_os_str()), None);
    assert_eq!(
        find_in_scan_dirs_with_extensions(
            "present",
            std::slice::from_ref(&dir),
            &[".cmd", ".exe", ""]
        ),
        Some(file)
    );
    assert_eq!(
        find_in_scan_dirs_with_extensions("present", std::slice::from_ref(&dir), &[".cmd"]),
        None
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn launch_for_entry_runs_npx_and_uvx_packages_through_their_launchers() {
    let dir = std::env::temp_dir().join(format!("foundry-launcher-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["npx", "uvx"] {
        std::fs::write(dir.join(name), b"#!/bin/sh\n").unwrap();
    }
    let mut entry = RegistryEntry {
        id: "auggie".to_string(),
        name: "Auggie".to_string(),
        version: String::new(),
        description: String::new(),
        repository: String::new(),
        license: String::new(),
        icon: String::new(),
        distribution: "npx @augmentcode/auggie@1.3.1".to_string(),
        auth_methods: Vec::new(),
        fd_bin: String::new(),
        fd_args: vec!["--acp".to_string()],
    };
    let dirs = vec![dir.clone()];
    assert_eq!(
        launcher_for(&entry.distribution),
        Some(("npx", "@augmentcode/auggie@1.3.1"))
    );
    let npx = find_in_scan_dirs_with_extensions("npx", &dirs, &[""]).unwrap();
    let mut args = vec!["-y".to_string(), "@augmentcode/auggie@1.3.1".to_string()];
    args.extend(entry.fd_args.clone());
    assert_eq!(
        AgentLaunch {
            bin: npx,
            args,
            key: "npx @augmentcode/auggie@1.3.1".to_string()
        },
        launcher_launch("npx", "@augmentcode/auggie@1.3.1", &entry.fd_args, &dirs).unwrap()
    );
    assert_eq!(launcher_for("npx"), None);
    assert_eq!(launcher_for("uvx "), None);
    assert_eq!(launcher_for("binary"), None);
    assert_eq!(launcher_for("pip some-package"), None);
    assert_eq!(
        launcher_for("uvx fast-agent-acp==0.10.66"),
        Some(("uvx", "fast-agent-acp==0.10.66"))
    );
    // An entry with a local manual bin never falls back to a launcher.
    let manual = vec![dir.join("auggie").to_string_lossy().to_string()];
    assert!(unprobed_launcher(&entry, &manual).is_none());
    assert_eq!(unprobed_launcher(&entry, &[]), Some("npx"));
    assert_eq!(
        scan_launcher_probe(&entry, &[], "devbox", &dirs)
            .unwrap()
            .status,
        protocol::PROBE_READY
    );
    let missing_dir = dir.join("missing");
    let missing =
        scan_launcher_probe(&entry, &[], "devbox", std::slice::from_ref(&missing_dir)).unwrap();
    assert_eq!(missing.status, protocol::PROBE_NOT_FOUND);
    assert!(missing.fd_reason.as_deref().unwrap().contains("未找到 npx"));
    // A local binary entry is not a launcher probe: it must go through the
    // real ACP handshake.
    let local = RegistryEntry {
        distribution: dir.join("local-agent").to_string_lossy().to_string(),
        ..entry.clone()
    };
    assert!(scan_launcher_probe(&local, &[], "devbox", &dirs).is_none());
    entry.distribution = "uvx fast-agent-acp==0.10.66".to_string();
    let uvx = find_in_scan_dirs_with_extensions("uvx", &dirs, &[""]).unwrap();
    assert_eq!(
        launcher_launch("uvx", "fast-agent-acp==0.10.66", &entry.fd_args, &dirs)
            .unwrap()
            .bin,
        uvx
    );
    // The launcher binary is used when the launcher exists; without it the
    // entry resolves to nothing so the probe reports "没找到".
    assert!(launch_for_entry_in(&entry, &[], std::slice::from_ref(&missing_dir)).is_none());
    assert_eq!(
        launch_for_entry_in(&entry, &[], &dirs).unwrap().args,
        vec!["fast-agent-acp==0.10.66", "--acp"]
    );
    // A bare distribution name resolves like a registry binary name.
    std::fs::write(dir.join("bare"), b"#!/bin/sh\n").unwrap();
    let bare = RegistryEntry {
        id: "bare".to_string(),
        distribution: "bare".to_string(),
        fd_bin: String::new(),
        ..entry.clone()
    };
    let launch = launch_for_entry_in(&bare, &[], &dirs).unwrap();
    assert_eq!(launch.bin, dir.join("bare"));
    assert_eq!(launch.key, launch.bin.display().to_string());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn home_and_scan_dirs_cover_windows_locations() {
    assert_eq!(
        home_from_values(None, Some(std::ffi::OsString::from("C:\\Users\\me"))),
        Some(PathBuf::from("C:\\Users\\me"))
    );
    assert_eq!(
        home_from_values(
            Some(std::ffi::OsString::from("")),
            Some(std::ffi::OsString::from("C:\\Users\\me"))
        ),
        Some(PathBuf::from("C:\\Users\\me"))
    );
    assert_eq!(
        home_from_values(Some(std::ffi::OsString::from("")), None),
        None
    );
    let home = std::env::temp_dir().join(format!("foundry-win-scan-{}", std::process::id()));
    let only_path = scan_dirs(Some(std::ffi::OsStr::new("/tmp")), None);
    assert_eq!(only_path, vec![PathBuf::from("/tmp")]);
    let dirs = scan_dirs(None, Some(&home));
    for relative in [
        "AppData/Roaming/npm",
        "AppData/Local/Programs",
        "AppData/Local/Microsoft/WindowsApps",
        "AppData/Local/mise/shims",
    ] {
        assert!(dirs.contains(&home.join(relative)), "missing {relative}");
    }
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
            tags: Vec::new(),
            ..Default::default()
        },
        KeyPair::from_bytes([1u8; 32]),
        scan,
        scan_done(),
        Duration::from_millis(10),
        temp_dir("heartbeat-logs"),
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
    let joined_base = temp_dir("joined-node-tokenless");
    let joined_key = identity_key_path(&joined_base);
    std::fs::write(&joined_key, b"existing-key").unwrap();
    std::env::set_var("FDNODE_DATA_DIR", &joined_base);
    let tokenless = Config::from_env().unwrap();
    assert!(tokenless.token.is_empty());
    std::env::remove_var("FDNODE_DATA_DIR");
    std::fs::remove_dir_all(&joined_base).unwrap();
    std::env::set_var("FDJOIN_TOKEN", "join-token");
    // An empty data dir cannot be made absolute, so it is rejected instead of
    // being passed to agents as their cwd.
    std::env::set_var("FDNODE_DATA_DIR", "");
    assert!(Config::from_env().is_err());
    std::env::remove_var("FDNODE_DATA_DIR");
    std::env::set_var("FDNODE_WORK_DIR", "/nonexistent-fdnode-work-dir-xyz");
    assert!(Config::from_env().is_err());
    std::env::remove_var("FDNODE_WORK_DIR");
    std::env::set_var("FDNODE_WORK_DIR", "");
    assert!(Config::from_env().is_err());
    std::env::remove_var("FDNODE_WORK_DIR");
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
    assert_eq!(config.work_dir, PathBuf::from("/tmp/fdnode-data/work"));
    assert!(config.work_dir.is_dir());
    std::env::set_var("FDNODE_WORK_DIR", "/tmp");
    let work_config = Config::from_env().unwrap();
    assert_eq!(work_config.work_dir, PathBuf::from("/tmp"));
    std::env::remove_var("FDNODE_WORK_DIR");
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
    assert_eq!(config.work_dir, config.base.join("work"));
    assert!(config.work_dir.is_dir());
    assert!(config.resume_session.is_none());
    assert!(config.resume_bin.is_none());
    std::fs::remove_dir_all("/tmp/fdnode-data").unwrap();
    std::fs::remove_dir_all(config.base).unwrap();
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

    fn truncated_ok() -> Self {
        Self {
            status: 200,
            body: "partial".to_string(),
            truncated: true,
        }
    }
}

type StubHandler = dyn Fn(&str, &[u8]) -> StubReply + Send + Sync;

/// Polls until `ready` answers true, so a test shutdown can wait for the
/// exact hub call its assertions depend on.
async fn until(mut ready: impl FnMut() -> bool) {
    loop {
        if ready() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// A shutdown future that resolves once the stub hub has recorded `min` calls
/// equal to `needle`.
fn shutdown_after(
    calls: &Arc<Mutex<Vec<String>>>,
    needle: impl Into<String>,
    min: usize,
) -> impl std::future::Future<Output = ()> + Send + 'static {
    let calls = calls.clone();
    let needle = needle.into();
    async move {
        until(|| {
            calls
                .lock()
                .unwrap()
                .iter()
                .filter(|call| **call == needle)
                .count()
                >= min
        })
        .await
    }
}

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
/// The stub hub serves exactly one request per connection and closes it after
/// the reply, so a request that succeeds proves the node made no extra request.
/// The check is made against a path the stub never handles, so the reply (or
/// its absence) reflects whether a connection was still available.
async fn stub_is_drained(hub: &str) -> bool {
    fetch_json::<serde_json::Value>(&reqwest::Client::new(), &format!("{hub}/nope"))
        .await
        .is_err()
}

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
    std::fs::write(&path, with_read_id(body)).unwrap();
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
    // The caller passes the JSON value itself; it is shell-escaped here so
    // call sites do not have to count escaping levels.
    let list_result = list_result.replace('"', "\\\"");
    node_script(&format!(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"protocolVersion\":1}}}}" ;;
    *'"session/list"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{list_result}}}" ;;
    *'"session/new"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"sessionId\":\"new-s1\"}}}}" ;;
    *'"session/resume"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"sessionId\":\"s1\"}}}}" ;;
    *'"session/prompt"'*)
      printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"你好"}}}}}}'
      printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionUpdate":"tool_call","title":"读取文件","kind":"read","status":"in_progress"}}}}'
      printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update"}}'
      printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionUpdate":"unknown"}}}}'
      printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"stopReason\":\"end_turn\"}}}}"
      ;;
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
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/new"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{}}" ;;
  esac
done
"#,
    )
}

fn agent_with_silent_prompt() -> PathBuf {
    node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/resume"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"s1\"}}" ;;
    *'"session/prompt"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"stopReason\":\"end_turn\"}}" ;;
  esac
done
"#,
    )
}

fn agent_with_prompt_error() -> PathBuf {
    node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/resume"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"s1\"}}" ;;
    *'"session/new"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"new-s1\"}}" ;;
    *'"session/prompt"'*)
      printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"partial"}}}'
      printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-1,\"message\":\"prompt broke\"}}" ;;
  esac
done
"#,
    )
}

fn agent_with_resume_error() -> PathBuf {
    node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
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

/// One full scan-and-report round against a stub hub: the registry has one
/// entry without a binary, so the probe is "没找到", and both reports must be
/// accepted before the round counts as done.
#[tokio::test]
async fn a_scan_round_reports_agents_and_sessions() {
    let (hub, calls) = stub_hub(|path, _| match path {
        "/api/nodes/registry/bins" => StubReply::ok("[]"),
        "/api/nodes/registry" => {
            StubReply::ok(format!("[{}]", registry_entry_json("opencode", "/nope")))
        }
        "/api/nodes/agents" | "/api/nodes/sessions" => StubReply::ok("{}"),
        _ => StubReply::error(404, "unexpected path"),
    })
    .await;
    let report = super::scan_and_report(
        &reqwest::Client::new(),
        &hub,
        "devbox",
        &KeyPair::from_bytes([1u8; 32]),
        "/work",
        &[],
    )
    .await
    .unwrap();
    assert_eq!(report.probes.len(), 1);
    assert_eq!(report.probes[0].status, protocol::PROBE_NOT_FOUND);
    assert!(report.errors.is_empty());
    let calls = calls.lock().unwrap().clone();
    assert_eq!(
        calls,
        vec![
            "GET /api/nodes/registry/bins",
            "GET /api/nodes/registry",
            "POST /api/nodes/agents",
            "POST /api/nodes/sessions",
        ]
    );
}

#[tokio::test]
async fn launcher_entries_are_reported_ready_without_spawning() {
    let dir = std::env::temp_dir().join(format!("foundry-launch-scan-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("npx"), b"#!/bin/sh\n").unwrap();
    let (hub, _calls) = stub_hub(|path, _| match path {
        "/api/nodes/registry/bins" => StubReply::ok("[]"),
        "/api/nodes/registry" => StubReply::ok(format!(
            "[{}]",
            registry_entry_json("auggie", "npx @augmentcode/auggie@1.3.1")
        )),
        "/api/nodes/agents" | "/api/nodes/sessions" => StubReply::ok("{}"),
        _ => StubReply::error(404, "unexpected path"),
    })
    .await;
    let report = super::scan_and_report_in(
        &reqwest::Client::new(),
        &hub,
        "devbox",
        &KeyPair::from_bytes([1u8; 32]),
        "/work",
        &[],
        std::slice::from_ref(&dir),
    )
    .await
    .unwrap();
    assert_eq!(report.probes.len(), 1);
    assert_eq!(report.probes[0].status, protocol::PROBE_READY);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A refused agent report stops the round with the reason attached: the
/// sessions must not be reported as scanned when the node itself was refused.
#[tokio::test]
async fn a_refused_agent_report_names_the_round_it_failed_in() {
    let (hub, _calls) = stub_hub(|path, _| match path {
        "/api/nodes/registry/bins" => StubReply::ok("[]"),
        "/api/nodes/registry" => StubReply::ok("[]"),
        "/api/nodes/agents" => StubReply::error(401, "unauthorized"),
        _ => StubReply::error(404, "unexpected path"),
    })
    .await;
    let error = super::scan_and_report(
        &reqwest::Client::new(),
        &hub,
        "devbox",
        &KeyPair::from_bytes([1u8; 32]),
        "/work",
        &[],
    )
    .await
    .err()
    .map(|error| error.to_string())
    .unwrap_or_default();
    assert!(error.starts_with("agent report failed: "), "{error}");
}

/// A refused session report stops the round after the agents were accepted:
/// the Hub may keep the probes but must not mistake the round for complete.
#[tokio::test]
async fn a_refused_session_report_names_the_round_it_failed_in() {
    let (hub, call_log) = stub_hub(|path, _| match path {
        "/api/nodes/registry/bins" => StubReply::ok("[]"),
        "/api/nodes/registry" => StubReply::ok("[]"),
        "/api/nodes/agents" => StubReply::ok("{}"),
        "/api/nodes/sessions" => StubReply::error(401, "unauthorized"),
        _ => StubReply::error(404, "unexpected path"),
    })
    .await;
    let error = super::scan_and_report(
        &reqwest::Client::new(),
        &hub,
        "devbox",
        &KeyPair::from_bytes([1u8; 32]),
        "/work",
        &[],
    )
    .await
    .err()
    .map(|error| error.to_string())
    .unwrap_or_default();
    assert!(error.starts_with("session report failed: "), "{error}");
    let calls = call_log.lock().unwrap().clone();
    assert_eq!(
        calls.last().map(String::as_str),
        Some("POST /api/nodes/sessions")
    );
}

/// A scan acknowledgement nobody writes: the heartbeat treats it as "no scan
/// answered yet" and keeps its epoch until one arrives.
fn scan_done() -> ScanAck {
    ScanAck::default()
}

fn test_config(hub: &str, base: PathBuf) -> Config {
    Config {
        hub: hub.to_string(),
        token: "join".to_string(),
        name: "node-a".to_string(),
        work_dir: base.clone(),
        bin_path: base.join("fdnode"),
        base,
        resume_session: None,
        resume_bin: None,
        heartbeat_interval: Duration::from_millis(20),
        tags: Vec::new(),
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
            NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
            NODE_REGISTRY_PATH => StubReply::ok(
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
    // The web's auto option sends an empty label; matching its display text
    // here would be a second source of truth.
    assert_eq!(
        agent_bin(&client, &hub, "", &key).await.unwrap(),
        (agent.clone(), Vec::new(), "amp".to_string())
    );
    let labelled = agent_bin(&client, &hub, "自动选择", &key)
        .await
        .unwrap_err();
    assert!(labelled.to_string().contains("not found"));
    assert_eq!(
        agent_bin(&client, &hub, "amp", &key).await.unwrap(),
        (agent, Vec::new(), "amp".to_string())
    );
    let error = agent_bin(&client, &hub, "nobin", &key).await.unwrap_err();
    assert!(error.to_string().contains("has no binary"));
    assert!(stub_is_drained(&hub).await);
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
            NODE_JOIN_PATH => StubReply::ok("{}"),
            NODE_REGISTRY_BINS_PATH => StubReply::ok(serde_json::json!([agent]).to_string()),
            NODE_REGISTRY_PATH => StubReply::ok(
                serde_json::json!([
                    registry_entry_json("amp", &agent),
                    registry_entry_json("broken", &list_error),
                ])
                .to_string(),
            ),
            NODE_AGENTS_PATH | NODE_SESSIONS_PATH => StubReply::ok("{}"),
            NODE_HEARTBEAT_PATH => {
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
    let shutdown = shutdown_after(&calls, "POST /api/nodes/agents", 3);
    let result = tokio::time::timeout(Duration::from_secs(10), run(config, shutdown))
        .await
        .unwrap();
    assert!(result.is_ok(), "{:?}", result.err());
    let calls = calls.lock().unwrap().clone();
    assert!(calls.iter().any(|call| call == "POST /api/nodes/join"));
    assert!(calls.iter().any(|call| call == "POST /api/nodes/sessions"));
    assert!(stub_is_drained(&hub).await);
}

/// A failed registry scan must not end the heartbeat loop: the loop answers
/// with a "not done" outcome and keeps retrying the same epoch.
#[tokio::test]
async fn a_failed_registry_scan_keeps_the_heartbeat_running() {
    let (hub, _calls) = stub_hub(|path, _body| match path {
        NODE_HEARTBEAT_PATH => StubReply::ok("{\"ok\":true,\"scan_epoch\":1}"),
        NODE_REGISTRY_BINS_PATH => StubReply::error(500, "registry down"),
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let (scan, mut scan_receiver) = tokio::sync::mpsc::channel(1);
    let done = ScanAck::default();
    let task = tokio::spawn(run_heartbeat_loop(
        reqwest::Client::new(),
        hub,
        HeartbeatRequest {
            node_name: "n".to_string(),
            last_scan_epoch: 0,
            tags: Vec::new(),
            ..Default::default()
        },
        KeyPair::from_bytes([1u8; 32]),
        scan,
        done.clone(),
        Duration::from_millis(10),
        temp_dir("heartbeat-logs"),
    ));
    let event = tokio::time::timeout(Duration::from_secs(5), scan_receiver.recv())
        .await
        .unwrap();
    assert!(matches!(event, Some(HeartbeatEvent::Scan(1))));
    done.record(ScanOutcome {
        epoch: 1,
        ok: false,
    });
    assert!(!task.is_finished(), "a failed scan stopped the heartbeat");
    task.abort();
}

#[tokio::test]
async fn heartbeat_loop_requests_upgrade_when_hub_version_differs() {
    let (hub, _calls) = stub_hub(|path, _body| match path {
        NODE_HEARTBEAT_PATH => {
            StubReply::ok("{\"ok\":true,\"scan_epoch\":0,\"hub_version\":\"9.9.9\"}")
        }
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let (scan, mut scan_receiver) = tokio::sync::mpsc::channel(4);
    let task = tokio::spawn(run_heartbeat_loop(
        reqwest::Client::new(),
        hub,
        HeartbeatRequest {
            node_name: "n".to_string(),
            last_scan_epoch: 0,
            tags: Vec::new(),
            ..Default::default()
        },
        KeyPair::from_bytes([1u8; 32]),
        scan,
        scan_done(),
        Duration::from_millis(10),
        temp_dir("heartbeat-logs"),
    ));
    let event = tokio::time::timeout(Duration::from_secs(5), scan_receiver.recv())
        .await
        .unwrap();
    assert!(matches!(event, Some(HeartbeatEvent::Upgrade(version)) if version == "9.9.9"));
    assert!(!task.is_finished(), "upgrade request stopped the heartbeat");
    task.abort();
}

#[test]
fn upgrade_version_mapping_covers_supported_and_unknown_targets() {
    assert_eq!(upgrade::map_platform("linux"), Some("linux"));
    assert_eq!(upgrade::map_platform("macos"), Some("darwin"));
    assert_eq!(upgrade::map_platform("windows"), Some("windows"));
    assert_eq!(upgrade::map_platform("plan9"), None);
    assert_eq!(upgrade::map_arch("x86_64"), Some("amd64"));
    assert_eq!(upgrade::map_arch("aarch64"), Some("arm64"));
    assert_eq!(upgrade::map_arch("riscv64"), None);
    assert!(upgrade::target_for("plan9", "x86_64")
        .unwrap_err()
        .to_string()
        .contains("unsupported node OS"));
    assert!(upgrade::target_for("linux", "mips")
        .unwrap_err()
        .to_string()
        .contains("unsupported node architecture"));
    let (platform, arch) = upgrade::target().unwrap();
    assert!(!platform.is_empty() && !arch.is_empty());
    assert_eq!(
        upgrade::binary_url("http://hub", platform, arch),
        format!("http://hub/api/node-binary?platform={platform}&arch={arch}")
    );
    assert_eq!(
        upgrade::checksum_url("http://hub", platform, arch),
        format!("http://hub/api/node-binary.sha256?platform={platform}&arch={arch}")
    );
}

#[test]
fn upgrade_only_moves_to_a_strictly_newer_version() {
    assert!(upgrade::is_newer("0.1.12", "0.1.13"));
    assert!(upgrade::is_newer("0.1.9", "0.1.10"));
    assert!(upgrade::is_newer("v0.1.12", "0.2.0"));
    assert!(!upgrade::is_newer("0.1.13", "0.1.13"));
    assert!(!upgrade::is_newer("0.1.13", "0.1.12"));
    assert!(!upgrade::is_newer("0.2.0", "0.1.99"));
    // Unparseable versions fail closed: is_newer returns false, so an
    // unknown Hub version never triggers a node upgrade.
    assert!(!upgrade::is_newer("dev", "0.1.13"));
    assert!(!upgrade::is_newer("dev", "dev"));
    assert!(!upgrade::is_newer("0.1.13", ""));
}

#[test]
fn upgrade_cleanup_removes_old_backups_and_ignores_missing_files() {
    let dir = temp_dir("upgrade-cleanup");
    let binary = dir.join("fdnode");
    std::fs::write(&binary, b"current").unwrap();
    std::fs::write(binary.with_extension("bak"), b"old").unwrap();
    std::fs::write(binary.with_extension("old"), b"older").unwrap();
    std::fs::write(binary.with_extension("old.exe"), b"windows-old").unwrap();
    upgrade::cleanup_leftovers(&binary);
    assert!(!binary.with_extension("bak").exists());
    assert!(!binary.with_extension("old").exists());
    assert!(!binary.with_extension("old.exe").exists());
    assert!(binary.exists());
    upgrade::cleanup_leftovers(&binary);
    let locked = dir.join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::create_dir(locked.with_extension("bak")).unwrap();
    upgrade::cleanup_leftovers(&locked);
    assert!(locked.with_extension("bak").exists());
    std::fs::remove_dir(locked.with_extension("bak")).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn upgrade_verify_rejects_empty_and_mismatched_checksums() {
    assert!(upgrade::verify_sha256(b"abc", &upgrade::sha256_hex(b"abc")).is_ok());
    assert!(upgrade::verify_sha256(b"abc", &upgrade::sha256_hex(b"abc").to_uppercase()).is_ok());
    assert!(upgrade::verify_sha256(b"abc", "").is_err());
    assert!(upgrade::verify_sha256(b"abc", &upgrade::sha256_hex(b"other")).is_err());
}

#[test]
fn upgrade_replace_binary_writes_and_keeps_executable_permissions() {
    let dir = temp_dir("upgrade-replace");
    let binary = dir.join("fdnode");
    std::fs::write(&binary, b"old").unwrap();
    upgrade::replace_binary(&binary, b"new-binary").unwrap();
    assert_eq!(std::fs::read(&binary).unwrap(), b"new-binary");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&binary).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
    }
    assert!(upgrade::replace_binary(Path::new("/"), b"x").is_err());
    let blocked = dir.join("blocked");
    std::fs::write(&blocked, b"existing").unwrap();
    std::fs::create_dir(blocked.with_extension("bak")).unwrap();
    assert!(upgrade::replace_binary(&blocked, b"new").is_err());
    let fresh = dir.join("fresh");
    upgrade::replace_binary(&fresh, b"new").unwrap();
    assert_eq!(std::fs::read(&fresh).unwrap(), b"new");
    assert!(!fresh.with_extension("bak").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn upgrade_download_reports_hub_errors_and_succeeds() {
    let body = b"fresh-node-binary";
    let checksum = upgrade::sha256_hex(body);
    let (hub, _calls) = stub_hub(move |path, _body| {
        if path.starts_with("/api/node-binary.sha256") {
            StubReply::ok(checksum.clone())
        } else if path.starts_with("/api/node-binary") {
            StubReply::ok(String::from_utf8_lossy(body).into_owned())
        } else {
            StubReply::error(404, "unexpected")
        }
    })
    .await;
    let client = reqwest::Client::new();
    let bytes = upgrade::download_verified(&client, &hub, "linux", "amd64")
        .await
        .unwrap();
    assert_eq!(bytes, body);

    let (broken, _calls) = stub_hub(|path, _body| {
        if path.starts_with("/api/node-binary.sha256") {
            StubReply::error(500, "checksum down")
        } else {
            StubReply::ok("body")
        }
    })
    .await;
    assert!(
        upgrade::download_verified(&client, &broken, "linux", "amd64")
            .await
            .is_err()
    );

    let (broken_binary, _calls) =
        stub_hub(|_path, _body| StubReply::error(500, "binary down")).await;
    assert!(
        upgrade::download_verified(&client, &broken_binary, "linux", "amd64")
            .await
            .is_err()
    );

    // The checksum request itself cannot connect.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    assert!(upgrade::download_verified(&client, &dead, "linux", "amd64")
        .await
        .is_err());

    // A truncated binary body fails while reading the body.
    let (truncated, _calls) = stub_hub(|path, _body| {
        if path.starts_with("/api/node-binary.sha256") {
            StubReply::ok("whatever")
        } else {
            StubReply::truncated_ok()
        }
    })
    .await;
    assert!(
        upgrade::download_verified(&client, &truncated, "linux", "amd64")
            .await
            .is_err()
    );

    // A checksum mismatch is rejected.
    let (mismatch, _calls) = stub_hub(|path, _body| {
        if path.starts_with("/api/node-binary.sha256") {
            StubReply::ok("0000")
        } else {
            StubReply::ok("body")
        }
    })
    .await;
    assert!(
        upgrade::download_verified(&client, &mismatch, "linux", "amd64")
            .await
            .is_err()
    );
}

#[tokio::test]
async fn run_upgrades_the_node_binary_and_requests_restart() {
    let base = temp_dir("self-upgrade");
    let binary = base.join("fdnode");
    std::fs::write(&binary, b"old-binary").unwrap();
    let fresh = b"fresh-node-binary";
    let checksum = upgrade::sha256_hex(fresh);
    let fresh_text = String::from_utf8_lossy(fresh).into_owned();
    let (hub, _calls) = stub_hub(move |path, _body| match path {
        NODE_JOIN_PATH => StubReply::ok("{}"),
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok("[]"),
        NODE_AGENTS_PATH | NODE_SESSIONS_PATH => StubReply::ok("{}"),
        NODE_HEARTBEAT_PATH => {
            StubReply::ok("{\"ok\":true,\"scan_epoch\":0,\"hub_version\":\"9.9.9\"}")
        }
        path if path.starts_with("/api/node-binary.sha256") => StubReply::ok(checksum.clone()),
        path if path.starts_with("/api/node-binary") => StubReply::ok(fresh_text.clone()),
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let config = test_config(&hub, base.clone());
    let never = std::future::pending::<()>();
    let outcome = tokio::time::timeout(Duration::from_secs(10), run(config, never))
        .await
        .unwrap();
    let error = outcome.expect_err("upgrade should end the run for a restart");
    assert!(error.downcast_ref::<RestartRequired>().is_some());
    assert_eq!(std::fs::read(&binary).unwrap(), fresh);
    std::fs::remove_dir_all(&base).unwrap();
}

#[tokio::test]
async fn a_failed_self_upgrade_keeps_the_node_running() {
    let base = temp_dir("self-upgrade-fails");
    let binary = base.join("fdnode");
    std::fs::write(&binary, b"old-binary").unwrap();
    let (hub, calls) = stub_hub(|path, _body| match path {
        NODE_JOIN_PATH => StubReply::ok("{}"),
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok("[]"),
        NODE_AGENTS_PATH | NODE_SESSIONS_PATH => StubReply::ok("{}"),
        NODE_HEARTBEAT_PATH => {
            StubReply::ok("{\"ok\":true,\"scan_epoch\":0,\"hub_version\":\"9.9.9\"}")
        }
        path if path.starts_with("/api/node-binary") => StubReply::error(500, "binary down"),
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let config = test_config(&hub, base.clone());
    let watched = calls.clone();
    let shutdown = async move {
        until(|| {
            watched
                .lock()
                .unwrap()
                .iter()
                .filter(|call| call.starts_with("GET /api/node-binary"))
                .count()
                >= 2
        })
        .await
    };
    let outcome = tokio::time::timeout(Duration::from_secs(10), run(config, shutdown))
        .await
        .unwrap();
    assert!(outcome.is_ok(), "{:?}", outcome.err());
    assert_eq!(std::fs::read(&binary).unwrap(), b"old-binary");
    std::fs::remove_dir_all(&base).unwrap();
}

#[tokio::test]
async fn heartbeat_loop_stops_when_the_upgrade_event_receiver_is_gone() {
    let (hub, _calls) = stub_hub(|path, _body| match path {
        NODE_HEARTBEAT_PATH => {
            StubReply::ok("{\"ok\":true,\"scan_epoch\":0,\"hub_version\":\"9.9.9\"}")
        }
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let (scan, scan_receiver) = tokio::sync::mpsc::channel(1);
    drop(scan_receiver);
    let task = tokio::spawn(run_heartbeat_loop(
        reqwest::Client::new(),
        hub,
        HeartbeatRequest {
            node_name: "n".to_string(),
            last_scan_epoch: 0,
            tags: Vec::new(),
            ..Default::default()
        },
        KeyPair::from_bytes([1u8; 32]),
        scan,
        scan_done(),
        Duration::from_millis(10),
        temp_dir("heartbeat-logs"),
    ));
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
}

#[test]
fn restart_required_error_is_readable() {
    let error = RestartRequired(PathBuf::from("/usr/local/bin/fdnode"));
    assert!(error.to_string().contains("restart required"));
    assert!(error.to_string().contains("/usr/local/bin/fdnode"));
}

/// A registry scan that fails after the node is up must not end the node: the
/// failure is logged, the epoch is not acknowledged, and the run keeps going.
#[tokio::test]
async fn a_scan_that_fails_after_startup_keeps_the_node_running() {
    let base = temp_dir("scan-fails-after-startup");
    // The registry counts the startup scan plus every failing scan, so the
    // shutdown condition depends on the failures themselves, not on how many
    // heartbeats happened to run.
    let registry_hits = Arc::new(AtomicUsize::new(0));
    let counted = registry_hits.clone();
    let heartbeat_epoch = registry_hits.clone();
    let (hub, _calls) = stub_hub(move |path, _body| match path {
        NODE_JOIN_PATH => StubReply::ok("{}"),
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => {
            // The startup scan succeeds, so the node gets up; every later
            // scan finds the registry down.
            if counted.fetch_add(1, Ordering::SeqCst) == 0 {
                StubReply::ok("[]")
            } else {
                StubReply::error(500, "registry down")
            }
        }
        NODE_AGENTS_PATH => StubReply::ok("{}"),
        NODE_SESSIONS_PATH => StubReply::ok("{}"),
        NODE_HEARTBEAT_PATH => StubReply::ok(format!(
            "{{\"ok\":true,\"scan_epoch\":{}}}",
            heartbeat_epoch.load(Ordering::SeqCst)
        )),
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let mut config = test_config(&hub, base);
    config.heartbeat_interval = Duration::from_millis(10);
    let watched = registry_hits.clone();
    let outcome = tokio::time::timeout(
        Duration::from_secs(10),
        run(config, async move {
            // The startup scan plus three failing scans must all leave the
            // node running.
            loop {
                tokio::time::sleep(Duration::from_millis(10)).await;
                if watched.load(Ordering::SeqCst) >= 4 {
                    return;
                }
            }
        }),
    )
    .await
    .expect("a failed scan after startup left the node hanging");
    assert!(outcome.is_ok(), "{:?}", outcome.err());
    assert!(
        registry_hits.load(Ordering::SeqCst) >= 4,
        "the run ended after {} registry scans",
        registry_hits.load(Ordering::SeqCst)
    );
}

/// A shutdown that arrives while a registry scan is still running ends the
/// node right away instead of waiting for the slow agent to answer.
#[tokio::test]
async fn a_shutdown_during_a_scan_does_not_wait_for_the_scan() {
    let base = temp_dir("scan-done-orphan");
    let heartbeats = Arc::new(AtomicU64::new(0));
    // The agent holds the handshake far past the shutdown, so a node that
    // waited for the scan could never finish in time. Only the scan after the
    // startup one sees the slow agent, so the node is up before it starts.
    let slow_agent = node_script(
        r#"#!/bin/sh
sleep 8
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
  esac
done
"#,
    );
    let (hub, _calls) = stub_hub({
        let agent = slow_agent.to_string_lossy().to_string();
        let heartbeats = heartbeats.clone();
        move |path, _body| match path {
            NODE_JOIN_PATH => StubReply::ok("{}"),
            NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
            NODE_REGISTRY_PATH => {
                // The startup scan finds no agent; the heartbeat then asks for
                // a scan the slow agent holds open.
                if heartbeats.load(Ordering::SeqCst) == 0 {
                    StubReply::ok("[]")
                } else {
                    StubReply::ok(format!("[{}]", registry_entry_json("slow", &agent)))
                }
            }
            NODE_AGENTS_PATH | NODE_SESSIONS_PATH => StubReply::ok("{}"),
            NODE_HEARTBEAT_PATH => {
                heartbeats.fetch_add(1, Ordering::SeqCst);
                StubReply::ok("{\"ok\":true,\"scan_epoch\":1}")
            }
            other => StubReply::error(404, format!("unexpected {other}")),
        }
    })
    .await;
    let mut config = test_config(&hub, base);
    config.heartbeat_interval = Duration::from_millis(10);
    // Shut down once the scan is running. Only a node that abandons the scan
    // at once can return in under two seconds.
    let started = std::time::Instant::now();
    let outcome = tokio::time::timeout(
        Duration::from_secs(10),
        run(config, async {
            while heartbeats.load(Ordering::SeqCst) < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }),
    )
    .await
    .expect("a shutdown during a scan waited for the scan to finish");
    assert!(outcome.is_ok(), "{:?}", outcome.err());
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "the shutdown waited {:?} for the scan",
        started.elapsed()
    );
}

/// Events the Hub refuses must not end the node, but the exit status must
/// say a report was left undelivered.
#[tokio::test]
async fn a_failed_event_report_keeps_the_node_running_and_marks_the_exit() {
    let agent = agent_script(r#"{"sessions":[]}"#);
    let base = temp_dir("event-report-fails");
    std::fs::create_dir_all(&base).unwrap();
    let heartbeats = Arc::new(AtomicU64::new(0));
    let (hub, calls) = stub_hub({
        let agent = agent.to_string_lossy().to_string();
        let heartbeats = heartbeats.clone();
        move |path, _body| match path {
            NODE_JOIN_PATH => StubReply::ok("{}"),
            NODE_REGISTRY_BINS_PATH => StubReply::ok(serde_json::json!([agent]).to_string()),
            NODE_REGISTRY_PATH => StubReply::ok(
                serde_json::json!([registry_entry_json("amp", &agent)]).to_string(),
            ),
            NODE_COMMANDS_PATH | NODE_SESSIONS_PATH | NODE_AGENTS_PATH => StubReply::ok("{}"),
            NODE_EVENTS_PATH => StubReply::error(500, "events down"),
            NODE_HEARTBEAT_PATH => {
                let first = heartbeats.fetch_add(1, Ordering::SeqCst) == 0;
                let commands = if first {
                    serde_json::json!([{ "id": 9, "kind": "start_session", "payload": serde_json::json!({"session_id":"s1","title":"新会话","agent":"amp","fd_message":"你好"}).to_string() }])
                } else {
                    serde_json::json!([])
                };
                StubReply::ok(
                    serde_json::json!({ "ok": true, "scan_epoch": 0, "commands": commands })
                        .to_string(),
                )
            }
            other => StubReply::error(404, format!("unexpected {other}")),
        }
    })
    .await;
    let mut config = test_config(&hub, base);
    config.heartbeat_interval = Duration::from_millis(10);
    let shutdown = async move {
        shutdown_after(&calls, format!("POST {NODE_EVENTS_PATH}"), 1).await;
        tokio::time::sleep(Duration::from_millis(60)).await;
    };
    let error = tokio::time::timeout(Duration::from_secs(10), run(config, shutdown))
        .await
        .unwrap()
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("command or session report never reached the Hub"),
        "{error}"
    );
    assert!(heartbeats.load(Ordering::SeqCst) >= 2);
}

#[tokio::test]
async fn a_missing_resume_bin_warns_and_the_node_keeps_running() {
    let base = temp_dir("resume-missing");
    let (hub, calls) = stub_hub(|path, _body| match path {
        NODE_JOIN_PATH => StubReply::ok("{}"),
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok("[]"),
        NODE_AGENTS_PATH => StubReply::ok("{}"),
        NODE_SESSIONS_PATH => StubReply::error(500, "sessions down"),
        NODE_HEARTBEAT_PATH => StubReply::ok("{\"ok\":true,\"scan_epoch\":0}"),
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let config = Config {
        resume_session: Some("s1".to_string()),
        resume_bin: Some(base.join("does-not-exist")),
        ..test_config(&hub, base)
    };
    let shutdown = shutdown_after(&calls, format!("GET {NODE_REGISTRY_PATH}"), 1);
    // A session report the Hub refuses must not stop the node: the next
    // heartbeat asks the Hub for a fresh scan anyway, and the run keeps
    // serving commands. The shutdown proves `run` was still alive.
    let outcome = tokio::time::timeout(Duration::from_secs(10), run(config, shutdown))
        .await
        .unwrap();
    assert!(outcome.is_ok(), "{:?}", outcome.err());
    let calls = calls.lock().unwrap().clone();
    assert!(
        calls
            .iter()
            .filter(|call| call.as_str() == format!("GET {NODE_REGISTRY_PATH}"))
            .count()
            >= 1,
        "the startup scan ran: {calls:?}"
    );
}

/// A command result the Hub never accepts must not end the node, but the
/// exit status must say the command was left undelivered.
#[tokio::test]
async fn a_lost_command_report_keeps_the_node_running_and_marks_the_exit() {
    let base = temp_dir("command-report-fails");
    let heartbeats = Arc::new(AtomicU64::new(0));
    let (hub, calls) = stub_hub({
        let heartbeats = heartbeats.clone();
        move |path, _body| match path {
            NODE_JOIN_PATH => StubReply::ok("{}"),
            NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
            NODE_REGISTRY_PATH => StubReply::ok("[]"),
            NODE_AGENTS_PATH | NODE_SESSIONS_PATH => StubReply::ok("{}"),
            NODE_COMMANDS_PATH => StubReply::error(500, "results down"),
            NODE_HEARTBEAT_PATH => {
                let first = heartbeats.fetch_add(1, Ordering::SeqCst) == 0;
                let commands = if first {
                    serde_json::json!([{ "id": 7, "kind": "未知命令", "payload": "{}" }])
                } else {
                    serde_json::json!([])
                };
                StubReply::ok(
                    serde_json::json!({ "ok": true, "scan_epoch": 0, "commands": commands })
                        .to_string(),
                )
            }
            other => StubReply::error(404, format!("unexpected {other}")),
        }
    })
    .await;
    let mut config = test_config(&hub, base);
    config.heartbeat_interval = Duration::from_millis(10);
    let shutdown = async move {
        // Give the loop a few heartbeats after the failed report.
        shutdown_after(&calls, format!("POST {NODE_COMMANDS_PATH}"), 1).await;
        tokio::time::sleep(Duration::from_millis(60)).await;
    };
    let error = tokio::time::timeout(Duration::from_secs(10), run(config, shutdown))
        .await
        .unwrap()
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("command or session report never reached the Hub"),
        "{error}"
    );
    assert!(
        heartbeats.load(Ordering::SeqCst) >= 3,
        "the node stopped heartbeating after a failed report"
    );
}

/// A session that starts but whose session report the Hub refuses must keep
/// the node alive and still mark the exit status, so the Hub's empty session
/// list stays visible instead of looking like "no sessions".
#[tokio::test]
async fn a_lost_session_report_after_a_start_keeps_the_node_running() {
    let base = temp_dir("session-report-fails");
    let heartbeats = Arc::new(AtomicU64::new(0));
    let reports = Arc::new(AtomicUsize::new(0));
    let session_bodies = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let agent = agent_script("[]");
    let (hub, _calls) = stub_hub({
        let agent = agent.to_string_lossy().to_string();
        let heartbeats = heartbeats.clone();
        let reports = reports.clone();
        let session_bodies = session_bodies.clone();
        move |path, body| match path {
            NODE_JOIN_PATH => StubReply::ok("{}"),
            NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
            NODE_REGISTRY_PATH => StubReply::ok(format!("[{}]", registry_entry_json("amp", &agent))),
            NODE_AGENTS_PATH => StubReply::ok("{}"),
            NODE_SESSIONS_PATH => {
                session_bodies
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(body).into_owned());
                // The startup report lands; the report sent right after the
                // started session is the one the Hub loses.
                if reports.fetch_add(1, Ordering::SeqCst) == 0 {
                    StubReply::ok("{}")
                } else {
                    StubReply::error(500, "sessions down")
                }
            }
            NODE_COMMANDS_PATH => StubReply::ok("{}"),
            NODE_HEARTBEAT_PATH => {
                let first = heartbeats.fetch_add(1, Ordering::SeqCst) == 0;
                let commands = if first {
                    serde_json::json!([{ "id": 5, "kind": "start_session", "payload": "{\"title\":\"t\",\"agent\":\"\"}" }])
                } else {
                    serde_json::json!([])
                };
                StubReply::ok(
                    serde_json::json!({ "ok": true, "scan_epoch": 0, "commands": commands })
                        .to_string(),
                )
            }
            other => StubReply::error(404, format!("unexpected {other}")),
        }
    })
    .await;
    let mut config = test_config(&hub, base);
    config.heartbeat_interval = Duration::from_millis(10);
    let shutdown_reports = reports.clone();
    let shutdown = async move {
        while shutdown_reports.load(Ordering::SeqCst) < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // Give the loop a few heartbeats after the failed report.
        tokio::time::sleep(Duration::from_millis(60)).await;
    };
    let error = tokio::time::timeout(Duration::from_secs(10), run(config, shutdown))
        .await
        .unwrap()
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("command or session report never reached the Hub"),
        "{error}"
    );
    assert!(
        heartbeats.load(Ordering::SeqCst) >= 3,
        "the node stopped heartbeating after a failed session report"
    );
    // The user picked the auto option (blank agent), so the reported row must
    // carry the agent that was actually started or the Hub cannot resume it.
    let bodies = session_bodies.lock().unwrap();
    let last: serde_json::Value = serde_json::from_str(&bodies[1]).unwrap();
    assert_eq!(last["sessions"][0]["id"], "new-s1");
    assert_eq!(last["sessions"][0]["fd_agent"], "amp");
}

/// A Hub that is still starting refuses the first startup report; the node
/// must retry with backoff instead of exiting.
#[tokio::test]
async fn a_startup_report_that_the_hub_refuses_is_retried() {
    let base = temp_dir("startup-retry");
    let reports = Arc::new(AtomicUsize::new(0));
    let (hub, calls) = stub_hub({
        let reports = reports.clone();
        move |path, _body| match path {
            NODE_JOIN_PATH => StubReply::ok("{}"),
            NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
            NODE_REGISTRY_PATH => StubReply::ok("[]"),
            NODE_AGENTS_PATH => {
                if reports.fetch_add(1, Ordering::SeqCst) == 0 {
                    StubReply::error(503, "hub starting")
                } else {
                    StubReply::ok("{}")
                }
            }
            NODE_SESSIONS_PATH => StubReply::ok("{}"),
            NODE_HEARTBEAT_PATH => StubReply::ok("{\"ok\":true,\"scan_epoch\":0}"),
            other => StubReply::error(404, format!("unexpected {other}")),
        }
    })
    .await;
    let mut config = test_config(&hub, base);
    // The backoff starts at one interval, so the retry lands quickly.
    config.heartbeat_interval = Duration::from_millis(10);
    let shutdown = shutdown_after(&calls, format!("POST {NODE_SESSIONS_PATH}"), 1);
    let outcome = tokio::time::timeout(Duration::from_secs(10), run(config, shutdown))
        .await
        .expect("the node gave up after one refused startup report");
    assert!(outcome.is_ok(), "{:?}", outcome.err());
    assert_eq!(
        reports.load(Ordering::SeqCst),
        2,
        "the first report failed and the retry succeeded"
    );
}

#[tokio::test]
async fn heartbeats_continue_while_a_registry_scan_runs() {
    // The agent takes a second to answer the handshake, so the scan that
    // the first heartbeat triggers is long enough to observe.
    let slow_agent = node_script(
        r#"#!/bin/sh
sleep 1
while read line; do
  __READ_ID__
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
            NODE_JOIN_PATH => StubReply::ok("{}"),
            NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
            NODE_REGISTRY_PATH => StubReply::ok(
                serde_json::json!([registry_entry_json("slow", &slow_agent)]).to_string(),
            ),
            NODE_AGENTS_PATH => {
                if agents.fetch_add(1, Ordering::Relaxed) == 1 {
                    // Second report: the heartbeat-triggered scan is done.
                    heartbeats_during_scan
                        .store(heartbeats.load(Ordering::Relaxed), Ordering::Relaxed);
                }
                StubReply::ok("{}")
            }
            NODE_SESSIONS_PATH => StubReply::ok("{}"),
            NODE_HEARTBEAT_PATH => {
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
    assert!(stub_is_drained(&hub).await);
}

#[tokio::test]
async fn heartbeat_loop_reports_in_without_waiting_a_period() {
    // The node must show up as online right after joining; waiting a full
    // interval before the first heartbeat leaves it invisible meanwhile.
    let log_dir = temp_dir("heartbeat-logs");
    let _ = std::fs::remove_dir_all(&log_dir);
    std::fs::create_dir_all(&log_dir).unwrap();
    std::fs::write(log_dir.join("node.2026-12-30.log"), "tail line\n").unwrap();
    let captured = Arc::new(Mutex::new(String::new()));
    let (hub, calls) = stub_hub({
        let captured = captured.clone();
        move |path, body| {
            if path == NODE_HEARTBEAT_PATH {
                *captured.lock().unwrap() = String::from_utf8_lossy(body).to_string();
            }
            StubReply::ok("{\"ok\":true,\"scan_epoch\":0}")
        }
    })
    .await;
    let (scan, _scan_receiver) = tokio::sync::mpsc::channel(1);
    let task = tokio::spawn(run_heartbeat_loop(
        reqwest::Client::new(),
        hub,
        HeartbeatRequest {
            node_name: "n".to_string(),
            last_scan_epoch: 0,
            tags: Vec::new(),
            ..Default::default()
        },
        KeyPair::from_bytes([1u8; 32]),
        scan,
        scan_done(),
        Duration::from_secs(30),
        log_dir.clone(),
    ));
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while calls.lock().unwrap().is_empty() && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(
        !calls.lock().unwrap().is_empty(),
        "the first heartbeat waited for a whole interval"
    );
    assert!(captured.lock().unwrap().contains("tail line"));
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
            fd_updated_at: None,
        },
        process: acp_client::AcpProcess::start(script).unwrap(),
        chat_id: String::new(),
        base_commit: String::new(),
        work_branch: String::new(),
        models: Vec::new(),
        model_option_id: None,
    }
}

#[tokio::test]
async fn run_executes_hub_commands() {
    let agent = agent_script(r#"{"sessions":[]}"#);
    let base = temp_dir("commands");
    std::fs::create_dir_all(&base).unwrap();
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
            NODE_JOIN_PATH => StubReply::ok("{}"),
            NODE_REGISTRY_BINS_PATH => StubReply::ok(serde_json::json!([agent]).to_string()),
            NODE_REGISTRY_PATH => StubReply::ok(
                serde_json::json!([registry_entry_json("amp", &agent)]).to_string(),
            ),
            NODE_COMMANDS_PATH => {
                let posted: serde_json::Value = serde_json::from_slice(body).unwrap();
                for result in posted["results"].as_array().unwrap() {
                    results.lock().unwrap().push(result.clone());
                }
                StubReply::ok("{}")
            }
            NODE_SESSIONS_PATH => {
                let posted: serde_json::Value = serde_json::from_slice(body).unwrap();
                session_reports.lock().unwrap().push(posted);
                StubReply::ok("{}")
            }
            NODE_AGENTS_PATH => StubReply::ok("{}"),
            NODE_EVENTS_PATH => StubReply::ok("{}"),
            NODE_HEARTBEAT_PATH => {
                let first = heartbeats.fetch_add(1, Ordering::Relaxed) == 0;
                let commands = if first {
                    serde_json::json!([
                        { "id": 2, "kind": "start_session", "payload": serde_json::json!({"session_id":"s1","title":"新会话","agent":"amp","fd_message":"你好"}).to_string() },
                        { "id": 3, "kind": "resume_session", "payload": serde_json::json!({"session_id":"s1","agent":"amp"}).to_string() },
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
    let shutdown_heartbeats = heartbeats.clone();
    let shutdown_calls = calls.clone();
    let shutdown = async move {
        // The second heartbeat is the empty-command reply, so waiting
        // for it also proves a quiet heartbeat is harmless.
        shutdown_after(&shutdown_calls, "POST /api/nodes/commands", 3).await;
        until(move || shutdown_heartbeats.load(Ordering::Relaxed) >= 2).await;
    };
    let result = tokio::time::timeout(Duration::from_secs(10), run(config, shutdown))
        .await
        .unwrap();
    assert!(result.is_ok(), "{:?}", result.err());
    let results = results.lock().unwrap().clone();
    assert_eq!(results.len(), 3, "one result per command: {results:?}");
    assert_eq!(results[0]["id"], 2);
    assert_eq!(results[0]["ok"], true, "{}", results[0]);
    assert!(results[0]["detail"]
        .as_str()
        .unwrap()
        .contains("新会话 已启动：new-s1"));
    assert_eq!(results[1]["id"], 3);
    assert_eq!(results[1]["ok"], true, "{}", results[1]);
    assert!(results[1]["detail"].as_str().unwrap().contains("s1 已恢复"));
    assert_eq!(results[2]["id"], 4);
    assert_eq!(results[2]["ok"], false);
    assert!(results[2]["detail"]
        .as_str()
        .unwrap()
        .contains("command failed: unknown command"));
    assert!(stub_is_drained(&hub).await);
    let calls = calls.lock().unwrap().clone();
    let commands_at = calls
        .iter()
        .position(|call| call == "POST /api/nodes/commands")
        .unwrap();
    let events_at = calls
        .iter()
        .position(|call| call == "POST /api/nodes/events")
        .unwrap();
    assert!(
        events_at < commands_at,
        "session events must stream before the command result: {calls:?}"
    );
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
    // The follow-up reuses the live process of chat session `s1` instead of
    // spawning a second agent process.
    assert_eq!(rows(&reports[2]), vec!["new-s1:amp"]);
    std::fs::remove_dir_all(base).unwrap();
}

#[tokio::test]
async fn session_command_reports_workspace_preparation_errors() {
    let config = test_config("http://127.0.0.1:1", temp_dir("workspace-error"));
    let blocked = config.work_dir.join("blocked");
    std::fs::write(&blocked, "x").unwrap();
    let payload = serde_json::json!({
        "session_id": "ws-error",
        "agent": "opencode",
        "fd_message": "hi",
        "fd_work_dir": blocked.to_string_lossy(),
    })
    .to_string();
    let client = reqwest::Client::new();
    let key = KeyPair::from_bytes([1u8; 32]);
    let mut sessions = Vec::new();
    let error = match session::execute_session_command(
        &payload,
        false,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await
    {
        Ok(outcome) => panic!("expected the workspace error, got {}", outcome.detail),
        Err(error) => error.to_string(),
    };
    assert!(error.contains("不是目录"), "{error}");
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn session_commands_report_agent_and_payload_errors() {
    let key = KeyPair::from_bytes([1u8; 32]);
    let broken = node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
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
            NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
            NODE_REGISTRY_PATH => StubReply::ok(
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
        kind: "start_session".to_string(),
        payload: serde_json::json!({ "title": "t", "agent": "bad" }).to_string(),
    };
    let outcome = execute_command(
        &start,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    let (ok, detail) = (outcome.ok, outcome.detail);
    assert!(!ok);
    assert!(
        detail.contains("session command failed: session/new failed: cannot create"),
        "{detail}"
    );
    let resume = NodeCommand {
        id: 2,
        kind: "resume_session".to_string(),
        payload: serde_json::json!({ "session_id": "s1", "agent": "bad" }).to_string(),
    };
    let outcome = execute_command(
        &resume,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    let (ok, detail) = (outcome.ok, outcome.detail);
    assert!(!ok);
    assert!(
        detail.contains("session command failed: session/resume failed: cannot resume"),
        "{detail}"
    );
    let missing = NodeCommand {
        id: 3,
        kind: "start_session".to_string(),
        payload: serde_json::json!({ "agent": "missing" }).to_string(),
    };
    let outcome = execute_command(
        &missing,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    let (ok, detail) = (outcome.ok, outcome.detail);
    assert!(!ok);
    assert!(detail.contains("agent missing not found"));
    let bad_payload = NodeCommand {
        id: 4,
        kind: "start_session".to_string(),
        payload: "not-json".to_string(),
    };
    let outcome = execute_command(
        &bad_payload,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    let (ok, detail) = (outcome.ok, outcome.detail);
    assert!(!ok);
    assert!(!detail.is_empty());
    // A reply without a session id is not a started session.
    let empty = NodeCommand {
        id: 5,
        kind: "start_session".to_string(),
        payload: serde_json::json!({ "title": "t", "agent": "empty" }).to_string(),
    };
    let outcome = execute_command(
        &empty,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    let (ok, detail) = (outcome.ok, outcome.detail);
    assert!(!ok);
    assert!(detail.contains("session/new did not return a sessionId"));
    assert!(sessions.is_empty());
    assert!(stub_is_drained(&hub).await);
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn run_skips_a_resume_that_the_agent_refuses() {
    let (hub, calls) = stub_hub(|path, _body| match path {
        NODE_JOIN_PATH => StubReply::ok("{}"),
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok("[]"),
        NODE_AGENTS_PATH | NODE_SESSIONS_PATH => StubReply::ok("{}"),
        NODE_HEARTBEAT_PATH => StubReply::ok("{\"ok\":true,\"scan_epoch\":1}"),
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let config = Config {
        resume_session: Some("s1".to_string()),
        resume_bin: Some(agent_with_resume_error()),
        ..test_config(&hub, temp_dir("resume"))
    };
    let shutdown = shutdown_after(&calls, format!("GET {NODE_REGISTRY_PATH}"), 1);
    // The refused resume is warned about and skipped: the node still joins
    // and serves its heartbeat loop.
    let result = tokio::time::timeout(Duration::from_secs(10), run(config, shutdown))
        .await
        .unwrap();
    assert!(result.is_ok(), "{:?}", result.err());
}

#[tokio::test]
async fn startup_resume_keeps_the_agent_process_alive() {
    let (hub, calls) = stub_hub(|path, _body| match path {
        NODE_JOIN_PATH => StubReply::ok("{}"),
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok("[]"),
        NODE_AGENTS_PATH | NODE_SESSIONS_PATH => StubReply::ok("{}"),
        NODE_HEARTBEAT_PATH => {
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
  __READ_ID__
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
    assert!(stub_is_drained(&hub).await);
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

    // A Hub that keeps refusing startup reports is retried, so the node only
    // ends when the shutdown arrives; the run still reports cleanly.
    let (hub, _calls) = stub_hub(|_, _| StubReply::error(500, "join refused")).await;
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        run(
            test_config(&hub, base.clone()),
            tokio::time::sleep(Duration::from_millis(100)),
        ),
    )
    .await
    .expect("a refused join ended the node instead of retrying");
    assert!(result.is_ok(), "{:?}", result.err());

    // An unreadable reply is a failure like any other: it is retried too.
    let (hub, _calls) = stub_hub(|_, _| StubReply::truncated()).await;
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        run(
            test_config(&hub, base.clone()),
            tokio::time::sleep(Duration::from_millis(100)),
        ),
    )
    .await
    .expect("a truncated join reply ended the node instead of retrying");
    assert!(result.is_ok(), "{:?}", result.err());

    // A failing heartbeat must not end the node: agents keep running here
    // while the Hub is unreachable.
    let (hub, _calls) = stub_hub(|path, _body| match path {
        NODE_JOIN_PATH => StubReply::ok("{}"),
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok("[]"),
        NODE_AGENTS_PATH | NODE_SESSIONS_PATH => StubReply::ok("{}"),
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
            NODE_JOIN_PATH => StubReply::ok("{}"),
            NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
            NODE_REGISTRY_PATH => StubReply::ok("[]"),
            NODE_AGENTS_PATH => {
                if scans.fetch_add(1, Ordering::Relaxed) == 0 {
                    StubReply::ok("{}")
                } else {
                    StubReply::error(500, "scan down")
                }
            }
            NODE_SESSIONS_PATH => StubReply::ok("{}"),
            _ => StubReply::ok("{\"ok\":true,\"scan_epoch\":1}"),
        }
    })
    .await;
    // A failing scan must not end the node: the heartbeat retries the same
    // epoch on its next tick instead of waiting for the Hub to bump it.
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        run(test_config(&hub, base.clone()), async {
            tokio::time::sleep(Duration::from_millis(300)).await;
        }),
    )
    .await
    .unwrap();
    assert!(
        result.is_ok(),
        "a failed scan ended the node: {:?}",
        result.err()
    );
    assert!(
        scans.load(Ordering::Relaxed) >= 3,
        "the failed scan was not retried ({} attempts)",
        scans.load(Ordering::Relaxed)
    );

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
            tags: Vec::new(),
            ..Default::default()
        },
        KeyPair::from_bytes([1u8; 32]),
        scan,
        scan_done(),
        Duration::from_millis(10),
        temp_dir("heartbeat-logs"),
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
            tags: Vec::new(),
            ..Default::default()
        },
        KeyPair::from_bytes([1u8; 32]),
        scan,
        scan_done(),
        Duration::from_millis(10),
        temp_dir("heartbeat-logs"),
    )
    .await;

    let (hub, _calls) = stub_hub(|_, _| {
        StubReply::ok(
            "{\"ok\":true,\"scan_epoch\":0,\"commands\":[{\"id\":1,\"kind\":\"未知命令\",\"payload\":\"{}\"}]}",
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
            tags: Vec::new(),
            ..Default::default()
        },
        KeyPair::from_bytes([1u8; 32]),
        events,
        scan_done(),
        Duration::from_millis(10),
        temp_dir("heartbeat-logs"),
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

#[tokio::test]
async fn events_are_streamed_while_the_session_starts() {
    let (hub, calls) = stub_hub(|path, _body| match path {
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok(
            serde_json::json!([registry_entry_json(
                "agent",
                &agent_script("{}").to_string_lossy()
            )])
            .to_string(),
        ),
        NODE_EVENTS_PATH => StubReply::ok("{}"),
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let config = test_config(&hub, temp_dir("prompt"));
    let client = reqwest::Client::new();
    let mut sessions = Vec::new();
    let start = NodeCommand {
        id: 1,
        kind: "start_session".to_string(),
        payload: serde_json::json!({
            "title": "t",
            "agent": "agent",
            "fd_message": "你好"
        })
        .to_string(),
    };
    let key = KeyPair::from_bytes([1u8; 32]);
    let outcome = execute_command(
        &start,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(outcome.ok, "{}", outcome.detail);
    assert!(outcome.detail.contains("new-s1"), "{}", outcome.detail);
    assert_eq!(outcome.fd_agent_session_id.as_deref(), Some("new-s1"));
    assert!(!outcome.events_failed);
    assert!(calls
        .lock()
        .unwrap()
        .iter()
        .any(|call| call == "POST /api/nodes/events"));
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn prompt_events_reach_the_hub_before_the_turn_ends() {
    let release_dir = temp_dir("stream-release");
    let release = release_dir.join("go");
    let release_str = serde_json::to_string(&release.to_string_lossy().as_ref()).unwrap();
    let script = node_script(&format!(
        r#"#!/usr/bin/env python3
import json, os, sys, time
for line in sys.stdin:
    msg = json.loads(line)
    method = msg.get('method')
    if method == 'initialize':
        print(json.dumps({{'jsonrpc':'2.0','id':msg['id'],'result':{{'protocolVersion':1}}}}), flush=True)
    elif method == 'session/new':
        print(json.dumps({{'jsonrpc':'2.0','id':msg['id'],'result':{{'sessionId':'new-s1'}}}}), flush=True)
    elif method == 'session/prompt':
        print(json.dumps({{'jsonrpc':'2.0','method':'session/update','params':{{'sessionUpdate':'tool_call','title':'working','status':'in_progress'}}}}), flush=True)
        deadline = time.time() + 3
        while not os.path.exists({release_str}) and time.time() < deadline:
            time.sleep(0.02)
        if not os.path.exists({release_str}):
            sys.exit(1)
        print(json.dumps({{'jsonrpc':'2.0','id':msg['id'],'result':{{'stopReason':'end_turn'}}}}), flush=True)
"#
    ));
    let agent = script.clone();
    let release_for_hub = release.clone();
    let (hub, _calls) = stub_hub(move |path, body| match path {
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok(
            serde_json::json!([registry_entry_json("agent", &agent.to_string_lossy())]).to_string(),
        ),
        NODE_EVENTS_PATH => {
            let posted: serde_json::Value = serde_json::from_slice(body).unwrap();
            if posted["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|event| event["tool_name"] == "working")
            {
                std::fs::write(&release_for_hub, "go").unwrap();
            }
            StubReply::ok("{}")
        }
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let config = test_config(&hub, temp_dir("stream-prompt"));
    let client = reqwest::Client::new();
    let mut sessions = Vec::new();
    let start = NodeCommand {
        id: 1,
        kind: "start_session".to_string(),
        payload: serde_json::json!({
            "session_id": "hub-1",
            "title": "t",
            "agent": "agent",
            "fd_message": "开始"
        })
        .to_string(),
    };
    let key = KeyPair::from_bytes([1u8; 32]);
    let outcome = execute_command(
        &start,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(outcome.ok, "{}", outcome.detail);
    assert!(!outcome.events_failed);
    std::fs::remove_dir_all(config.base).unwrap();
    std::fs::remove_dir_all(release_dir).unwrap();
}

#[tokio::test]
async fn a_failed_event_report_does_not_break_the_prompt() {
    let script = node_script(
        r#"#!/usr/bin/env python3
import json, sys
for line in sys.stdin:
    msg = json.loads(line)
    method = msg.get('method')
    if method == 'initialize':
        print(json.dumps({'jsonrpc':'2.0','id':msg['id'],'result':{'protocolVersion':1}}), flush=True)
    elif method == 'session/new':
        print(json.dumps({'jsonrpc':'2.0','id':msg['id'],'result':{'sessionId':'new-s1'}}), flush=True)
    elif method == 'session/prompt':
        print(json.dumps({'jsonrpc':'2.0','method':'session/update','params':{'sessionUpdate':'agent_message_chunk','content':{'type':'text','text':'a'}}}), flush=True)
        print(json.dumps({'jsonrpc':'2.0','method':'session/update','params':{'sessionUpdate':'tool_call','title':'read','status':'in_progress'}}), flush=True)
        print(json.dumps({'jsonrpc':'2.0','method':'session/update','params':{'sessionUpdate':'agent_message_chunk','content':{'type':'text','text':'b'}}}), flush=True)
        print(json.dumps({'jsonrpc':'2.0','id':msg['id'],'result':{'stopReason':'end_turn'}}), flush=True)
"#,
    );
    let broken = agent_with_prompt_error();
    let script_text = script.to_string_lossy().to_string();
    let broken_text = broken.to_string_lossy().to_string();
    let (hub, _calls) = stub_hub(move |path, _body| match path {
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok(
            serde_json::json!([
                registry_entry_json("agent", &script_text),
                registry_entry_json("broken", &broken_text)
            ])
            .to_string(),
        ),
        NODE_EVENTS_PATH => StubReply::error(500, "events down"),
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let config = test_config(&hub, temp_dir("stream-report-fail"));
    let client = reqwest::Client::new();
    let key = KeyPair::from_bytes([1u8; 32]);
    let mut sessions = Vec::new();
    let start = NodeCommand {
        id: 1,
        kind: "start_session".to_string(),
        payload: serde_json::json!({
            "session_id": "hub-1",
            "title": "t",
            "agent": "agent",
            "fd_message": "你好"
        })
        .to_string(),
    };
    let outcome = execute_command(
        &start,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(outcome.ok, "{}", outcome.detail);
    assert!(outcome.events_failed);
    let failing = NodeCommand {
        id: 2,
        kind: "start_session".to_string(),
        payload: serde_json::json!({
            "session_id": "hub-2",
            "title": "t",
            "agent": "broken",
            "fd_message": "开始"
        })
        .to_string(),
    };
    let outcome = execute_command(
        &failing,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(!outcome.ok, "{}", outcome.detail);
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn resume_prompt_error_streams_partial_output_then_fails_the_command() {
    let (hub, calls) = stub_hub(|path, _body| match path {
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok(
            serde_json::json!([registry_entry_json(
                "broken",
                &agent_with_prompt_error().to_string_lossy()
            )])
            .to_string(),
        ),
        NODE_EVENTS_PATH => StubReply::ok("{}"),
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let config = test_config(&hub, temp_dir("prompt-error"));
    let client = reqwest::Client::new();
    let mut sessions = Vec::new();
    let resume = NodeCommand {
        id: 1,
        kind: "resume_session".to_string(),
        payload: serde_json::json!({
            "session_id": "s1",
            "agent": "broken",
            "fd_message": "继续"
        })
        .to_string(),
    };
    let key = KeyPair::from_bytes([1u8; 32]);
    let outcome = execute_command(
        &resume,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(!outcome.ok);
    assert!(
        outcome
            .detail
            .contains("session/prompt failed: prompt broke"),
        "{}",
        outcome.detail
    );
    assert!(sessions.is_empty());
    assert!(calls
        .lock()
        .unwrap()
        .iter()
        .any(|call| call == "POST /api/nodes/events"));
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn start_prompt_error_reports_the_stream_then_fails_the_command() {
    let (hub, _calls) = stub_hub(|path, _body| match path {
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok(
            serde_json::json!([registry_entry_json(
                "broken",
                &agent_with_prompt_error().to_string_lossy()
            )])
            .to_string(),
        ),
        NODE_EVENTS_PATH => StubReply::ok("{}"),
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let config = test_config(&hub, temp_dir("start-prompt-error"));
    let client = reqwest::Client::new();
    let mut sessions = Vec::new();
    let start = NodeCommand {
        id: 1,
        kind: "start_session".to_string(),
        payload: serde_json::json!({
            "title": "t",
            "agent": "broken",
            "fd_message": "开始"
        })
        .to_string(),
    };
    let key = KeyPair::from_bytes([1u8; 32]);
    let outcome = execute_command(
        &start,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    let (ok, detail) = (outcome.ok, outcome.detail);
    assert!(!ok);
    assert!(
        detail.contains("session/prompt failed: prompt broke"),
        "{detail}"
    );
    assert!(sessions.is_empty());
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn prompt_transport_failure_is_a_failed_command() {
    let exits_on_prompt = node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/new"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"new-s1\"}}" ;;
    *'"session/prompt"'*) exit 0 ;;
  esac
done
"#,
    );
    let (hub, _calls) = stub_hub(move |path, _body| match path {
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok(
            serde_json::json!([registry_entry_json(
                "quits",
                &exits_on_prompt.to_string_lossy()
            )])
            .to_string(),
        ),
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let config = test_config(&hub, temp_dir("prompt-quit"));
    let client = reqwest::Client::new();
    let mut sessions = Vec::new();
    let start = NodeCommand {
        id: 1,
        kind: "start_session".to_string(),
        payload: serde_json::json!({
            "title": "t",
            "agent": "quits",
            "fd_message": "开始"
        })
        .to_string(),
    };
    let key = KeyPair::from_bytes([1u8; 32]);
    let outcome = execute_command(
        &start,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    let (ok, detail) = (outcome.ok, outcome.detail);
    assert!(!ok);
    assert!(detail.contains("session/prompt failed"), "{detail}");
    assert!(sessions.is_empty());
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn resume_with_a_message_sends_the_prompt_and_reports_events() {
    let (hub, calls) = stub_hub(|path, _body| match path {
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok(
            serde_json::json!([registry_entry_json(
                "agent",
                &agent_script("{}").to_string_lossy()
            )])
            .to_string(),
        ),
        NODE_EVENTS_PATH => StubReply::ok("{}"),
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let config = test_config(&hub, temp_dir("resume-prompt"));
    let client = reqwest::Client::new();
    let mut sessions = Vec::new();
    let resume = NodeCommand {
        id: 1,
        kind: "resume_session".to_string(),
        payload: serde_json::json!({
            "session_id": "s1",
            "agent": "agent",
            "fd_message": "继续"
        })
        .to_string(),
    };
    let key = KeyPair::from_bytes([1u8; 32]);
    let outcome = execute_command(
        &resume,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(outcome.ok, "{}", outcome.detail);
    assert!(outcome.detail.contains("已恢复"), "{}", outcome.detail);
    assert_eq!(outcome.fd_agent_session_id.as_deref(), Some("s1"));
    assert!(!outcome.events_failed);
    assert!(calls
        .lock()
        .unwrap()
        .iter()
        .any(|call| call == "POST /api/nodes/events"));
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn resume_prompt_without_updates_reports_no_events() {
    let (hub, calls) = stub_hub(|path, _body| match path {
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok(
            serde_json::json!([registry_entry_json(
                "quiet",
                &agent_with_silent_prompt().to_string_lossy()
            )])
            .to_string(),
        ),
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let config = test_config(&hub, temp_dir("resume-quiet"));
    let client = reqwest::Client::new();
    let mut sessions = Vec::new();
    let resume = NodeCommand {
        id: 1,
        kind: "resume_session".to_string(),
        payload: serde_json::json!({
            "session_id": "s1",
            "agent": "quiet",
            "fd_message": "继续"
        })
        .to_string(),
    };
    let key = KeyPair::from_bytes([1u8; 32]);
    let outcome = execute_command(
        &resume,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    let (ok, detail) = (outcome.ok, outcome.detail);
    assert!(ok, "{detail}");
    assert!(!calls
        .lock()
        .unwrap()
        .iter()
        .any(|call| call == "POST /api/nodes/events"));
    std::fs::remove_dir_all(config.base).unwrap();
}

fn no_option_agent_script() -> PathBuf {
    node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/new"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"ps1\"}}" ;;
    *'"session/prompt"'*)
      printf '%s\n' '{"jsonrpc":"2.0","id":7,"method":"session/request_permission","params":{"title":"运行 bash","options":[]}}'
      read reply
      echo "$reply" > "$0.out"
      printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"stopReason\":\"end_turn\"}}" ;;
  esac
done
"#,
    )
}

fn permission_agent_script() -> PathBuf {
    node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/new"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"ps1\"}}" ;;
    *'"session/prompt"'*)
      printf '%s\n' '{"jsonrpc":"2.0","id":7,"method":"session/request_permission","params":{"title":"运行 bash","options":[{"optionId":"opt-deny","kind":"reject_once"},{"optionId":"opt-allow","kind":"allow_once"}],"toolCall":{"title":"运行 bash","kind":"execute"}}}'
      read reply
      echo "$reply" > "$0.out"
      printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"stopReason\":\"end_turn\"}}"
      ;;
  esac
done
"#,
    )
}

fn node_with_permission_bin(script: &std::path::Path) -> String {
    serde_json::to_string(&serde_json::json!([{
        "id": "agent", "name": "agent", "version": "1", "description": "",
        "repository": "", "license": "", "icon": "",
        "distribution": script.to_string_lossy(), "authMethods": []
    }]))
    .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn permission_request_is_relayed_to_hub_and_answered_allow_or_deny() {
    std::env::set_var("FDNODE_PERMISSION_TIMEOUT_MS", "500");
    for mode in ["approve", "deny", "fail", "timeout", "no_options"] {
        let mode_owned = mode.to_string();
        let script = if mode == "no_options" {
            no_option_agent_script()
        } else {
            permission_agent_script()
        };
        let registry_json = node_with_permission_bin(&script);
        let (hub, _calls) = stub_hub(move |path, _body| {
            match path {
                NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
                NODE_REGISTRY_PATH => StubReply::ok(registry_json.clone()),
                NODE_PERMISSION_PATH => match mode_owned.as_str() {
                    "fail" => StubReply::error(500, "hub down"),
                    _ => StubReply::ok(r#"{"request_id":"ps1:7","session_id":"s","title":"t","tool_name":"","options":[],"status":"待批准","decision":"","auto":false}"#),
                },
                _ => StubReply::ok("{}"),
            }
        })
        .await;
        let config = test_config(&hub, temp_dir(&format!("perm-{mode}")));
        let client = reqwest::Client::new();
        let key = KeyPair::from_bytes([1u8; 32]);
        let decisions: DecisionTable = Default::default();
        if mode == "approve" || mode == "deny" {
            let d = decisions.clone();
            let value = if mode == "approve" {
                protocol::DECISION_APPROVE_ONCE
            } else {
                protocol::DECISION_DENY
            };
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(150));
                lock(&d).insert("ps1:7".to_string(), value.to_string());
            });
        }
        let mut sessions = Vec::new();
        let start = NodeCommand {
            id: 1,
            kind: COMMAND_START_SESSION.to_string(),
            payload: serde_json::json!({ "title": "t", "agent": "agent", "fd_message": "go" })
                .to_string(),
        };
        let outcome =
            execute_command(&start, &config, &client, &key, &mut sessions, &decisions).await;
        let (ok, detail) = (outcome.ok, outcome.detail);
        assert!(ok, "{mode}: {detail}");
        let reply = std::fs::read_to_string(format!("{}.out", script.to_string_lossy()))
            .unwrap_or_default();
        match mode {
            "approve" => assert!(reply.contains("opt-allow"), "{mode}: {reply}"),
            "deny" | "timeout" => assert!(reply.contains("opt-deny"), "{mode}: {reply}"),
            _ => assert!(reply.contains("cancelled"), "{mode}: {reply}"),
        }
        std::fs::remove_dir_all(&config.base).unwrap();
        let _ = std::fs::remove_file(format!("{}.out", script.to_string_lossy()));
        let _ = std::fs::remove_file(&script);
        std::fs::remove_dir_all(script.parent().unwrap()).ok();
    }
    std::env::remove_var("FDNODE_PERMISSION_TIMEOUT_MS");

    let (hub, _calls) = stub_hub(|path, _| match path {
        NODE_HEARTBEAT_PATH => StubReply::ok(r#"{"ok":true,"scan_epoch":0,"commands":[{"id":9,"kind":"permission_decision","payload":"{\"request_id\":\"k1\",\"decision\":\"deny\"}"},{"id":12,"kind":"permission_decision","payload":"bad"}]}"#),
        _ => StubReply::ok("{}"),
    }).await;
    let decisions: DecisionTable = Default::default();
    let (tx, mut rx) = tokio::sync::mpsc::channel(4);
    let hb = tokio::spawn(run_heartbeat_loop(
        reqwest::Client::new(),
        hub,
        HeartbeatRequest {
            node_name: "n".to_string(),
            last_scan_epoch: 0,
            tags: vec![],
            ..Default::default()
        },
        KeyPair::from_bytes([1u8; 32]),
        tx,
        ScanAck::default(),
        Duration::from_millis(10),
        temp_dir("heartbeat-logs"),
    ));
    let mut seen = Vec::new();
    while seen.len() < 2 {
        match tokio::time::timeout(Duration::from_millis(500), rx.recv()).await {
            Ok(Some(HeartbeatEvent::Command(command))) => seen.push(command.kind),
            _ => break,
        }
    }
    hb.abort();
    assert_eq!(
        seen,
        vec![COMMAND_PERMISSION_DECISION, COMMAND_PERMISSION_DECISION]
    );
    assert!(
        !lock(&decisions).contains_key("k1"),
        "heartbeat must not pre-apply permission decisions"
    );

    let cfg = test_config("http://127.0.0.1:1", temp_dir("pd-cmd"));
    let outcome3 = execute_command(
        &NodeCommand {
            id: 10,
            kind: COMMAND_PERMISSION_DECISION.to_string(),
            payload: r#"{"request_id":"k2","decision":"approve_once"}"#.to_string(),
        },
        &cfg,
        &reqwest::Client::new(),
        &KeyPair::from_bytes([1u8; 32]),
        &mut Vec::new(),
        &decisions,
    )
    .await;
    assert!(outcome3.ok, "{}", outcome3.detail);
    let outcome4 = execute_command(
        &NodeCommand {
            id: 11,
            kind: COMMAND_PERMISSION_DECISION.to_string(),
            payload: "bad json".to_string(),
        },
        &cfg,
        &reqwest::Client::new(),
        &KeyPair::from_bytes([1u8; 32]),
        &mut Vec::new(),
        &decisions,
    )
    .await;
    assert!(!outcome4.ok);
    std::fs::remove_dir_all(&cfg.base).ok();
}

#[test]
fn permission_option_helpers_cover_fallbacks_and_default_timeout() {
    std::env::remove_var("FDNODE_PERMISSION_TIMEOUT_MS");
    assert_eq!(permission_wait_timeout(), Duration::from_secs(120));
    std::env::set_var("FDNODE_PERMISSION_TIMEOUT_MS", "bad");
    assert_eq!(permission_wait_timeout(), Duration::from_secs(120));
    std::env::set_var("FDNODE_PERMISSION_TIMEOUT_MS", "25");
    assert_eq!(permission_wait_timeout(), Duration::from_millis(25));
    std::env::remove_var("FDNODE_PERMISSION_TIMEOUT_MS");

    let opts = vec!["a".to_string(), "b".to_string()];
    assert_eq!(allow_option(&opts, &[]), "a");
    let with_allow = vec!["x".to_string(), "allow_always".to_string()];
    assert_eq!(allow_option(&with_allow, &[]), "allow_always");
    assert_eq!(allow_option(&[], &[]), "");
    assert_eq!(
        allow_option(&opts, &[("k".to_string(), "allow_once".to_string())]),
        "k"
    );

    assert_eq!(deny_option(&opts), "b");
    assert_eq!(
        deny_option(&["keep".to_string(), "my_deny".to_string()]),
        "my_deny"
    );
    assert_eq!(deny_option(&[]), "");
    assert_eq!(
        deny_pick(&opts, &[("r1".to_string(), "reject_once".to_string())]),
        "r1"
    );
    assert_eq!(deny_pick(&opts, &[]), "b");

    let p = serde_json::json!({ "toolCall": { "title": "工具标题" }, "options": [{"id":"i1"}, {"optionId":"i2"}, {"optionId":""}] });
    let params_only_tool = p.clone();
    assert_eq!(
        permission_options(&params_only_tool),
        vec!["i1".to_string(), "i2".to_string()]
    );
    assert_eq!(option_kinds(&params_only_tool).len(), 2);
    assert_eq!(
        permission_options(&serde_json::json!({})),
        Vec::<String>::new()
    );
    assert_eq!(option_kinds(&serde_json::json!({})).len(), 0);
    assert_eq!(
        permission_title(&serde_json::json!({ "toolCall": { "title": "t2" } })),
        "t2"
    );
    assert_eq!(
        permission_title(&serde_json::json!({ "title": 1 })),
        "权限确认"
    );
    assert_eq!(option_id(&serde_json::json!({ "id": 5 })), None);
    assert_eq!(
        option_id(&serde_json::json!({ "optionId": "a", "id": "b" })),
        Some("a".to_string())
    );
}

#[test]
fn permission_reply_write_fails_when_agent_closes_stdin() {
    let path = node_script(
        r##"#!/usr/bin/env python3
import sys, json, os
for line in sys.stdin:
    msg = json.loads(line)
    if msg.get('method') == 'initialize':
        print(json.dumps({'jsonrpc':'2.0','id':msg['id'],'result':{'protocolVersion':1}}), flush=True)
    elif msg.get('method') == 'session/prompt':
        os.close(0)
        print(json.dumps({'jsonrpc':'2.0','id':55,'method':'session/request_permission','params':{'title':'x'}}), flush=True)
"##,
    );
    let mut process = acp_client::AcpProcess::start(&path).unwrap();
    let result = process.session_prompt("s", "x", &mut |_| {}, &mut |_, _| {
        Some(serde_json::json!({"outcome":{"outcome":"selected"}}))
    });
    assert!(result.is_err());
    drop(process);
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(path.parent().unwrap()).ok();
}

#[test]
fn lock_decisions_recovers_poisoned_mutex() {
    let table: DecisionTable = Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
    let poison = table.clone();
    let _ = std::thread::spawn(move || {
        let _guard = poison.lock().unwrap();
        panic!("poison");
    })
    .join();
    {
        let mut guard = lock(&table);
        guard.insert("r1".to_string(), "allow".to_string());
    }
    assert_eq!(lock(&table).get("r1").map(String::as_str), Some("allow"));
}

#[test]
fn session_env_writes_skills_and_session_meta_carries_the_provider() {
    let base = temp_dir("session-env");
    let request: SessionCommand = serde_json::from_str(
        r#"{"session_id":"s1","title":"t","agent":"amp","fd_model":"m1",
            "fd_provider":{"name":"openrouter","endpoint":"https://x","default_model":"d","models":["m1"],"credential":"sk-secret"},
            "fd_skills":[{"name":"review","body":"检查代码"},{"name":"../evil name","body":"b"}]}"#,
    )
    .unwrap();
    let env = session_env(&request, &base).unwrap();
    let env_map: std::collections::HashMap<_, _> = env.into_iter().collect();
    assert_eq!(env_map.len(), 1);
    assert!(!env_map.contains_key("FD_PROVIDER_CREDENTIAL"));
    assert!(!env_map.contains_key("FD_PROVIDER_ENDPOINT"));
    assert!(!env_map.contains_key("FD_PROVIDER_MODEL"));
    assert!(!env_map.contains_key("FD_MODEL"));
    let skills_dir = PathBuf::from(&env_map["FD_SKILLS_DIR"]);
    assert_eq!(skills_dir, base.join("skills"));
    assert_eq!(
        std::fs::read_to_string(skills_dir.join("review.md")).unwrap(),
        "检查代码"
    );
    assert!(skills_dir.join("___evil_name.md").exists());
    let meta = session_meta(&request).unwrap();
    assert_eq!(meta["foundry"]["provider"]["name"], "openrouter");
    assert_eq!(meta["foundry"]["provider"]["endpoint"], "https://x");
    assert_eq!(meta["foundry"]["provider"]["credential"], "sk-secret");
    assert_eq!(meta["foundry"]["model"], "m1");

    // Without a model the provider default is used; an empty credential is
    // omitted and no skills directory is created.
    let bare: SessionCommand = serde_json::from_str(
        r#"{"agent":"amp","fd_provider":{"name":"p","endpoint":"","default_model":"d","models":[],"credential":""}}"#,
    )
    .unwrap();
    let bare_base = temp_dir("session-env-bare");
    let env = session_env(&bare, &bare_base).unwrap();
    let env_map: std::collections::HashMap<_, _> = env.into_iter().collect();
    assert!(!env_map.contains_key("FD_SKILLS_DIR"));
    let meta = session_meta(&bare).unwrap();
    assert_eq!(meta["foundry"]["model"], "d");
    assert!(meta["foundry"]["provider"].get("credential").is_none());
    let empty: SessionCommand = serde_json::from_str("{}").unwrap();
    assert!(session_meta(&empty).is_none());
    let blank_provider: SessionCommand = serde_json::from_str(
        r#"{"agent":"amp","fd_provider":{"name":"","endpoint":"","default_model":"","models":[],"credential":""}}"#,
    )
    .unwrap();
    assert!(session_meta(&blank_provider).is_none());
    assert_eq!(skill_file_name(""), "skill");
    std::fs::remove_dir_all(base).unwrap();
    std::fs::remove_dir_all(bare_base).unwrap();
}

#[tokio::test]
async fn start_session_sends_provider_via_acp_meta_and_skills_into_the_agent() {
    let base = temp_dir("inject");
    let env_dump = base.join("env-dump.txt");
    let meta_dump = base.join("meta-dump.txt");
    let script = node_script(&format!(
        r#"#!/bin/sh
printf '%s|%s|%s\n' "${{FD_PROVIDER_CREDENTIAL:-}}" "${{FD_PROVIDER_ENDPOINT:-}}" "${{FD_MODEL:-}}" > "{}"
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"protocolVersion\":1}}}}" ;;
    *'"session/new"'*) printf '%s\n' "$line" >> "{}"; printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"sessionId\":\"new-s1\"}}}}" ;;
    *'"session/set_model"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{}}}}" ;;
  esac
done
"#,
        env_dump.display(),
        meta_dump.display()
    ));
    let (hub, _calls) = stub_hub(move |path, _body| match path {
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok(
            serde_json::json!([registry_entry_json("amp", &script.to_string_lossy())]).to_string(),
        ),
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let config = test_config(&hub, base.clone());
    let client = reqwest::Client::new();
    let mut sessions = Vec::new();
    let start = NodeCommand {
        id: 1,
        kind: "start_session".to_string(),
        payload: serde_json::json!({
            "session_id": "s1",
            "title": "t",
            "agent": "amp",
            "fd_model": "m1",
            "fd_provider": {"name":"openrouter","endpoint":"https://x","default_model":"d","models":["m1"],"credential":"sk-secret"},
            "fd_skills": [{"name":"review","body":"检查代码"}]
        })
        .to_string(),
    };
    let key = KeyPair::from_bytes([1u8; 32]);
    let outcome = execute_command(
        &start,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    let (ok, detail) = (outcome.ok, outcome.detail);
    assert!(ok, "{detail}");
    assert!(
        !detail.contains("sk-secret"),
        "credential leaked into the command detail: {detail}"
    );
    assert_eq!(std::fs::read_to_string(&env_dump).unwrap().trim(), "||");
    let posted = std::fs::read_to_string(&meta_dump).unwrap();
    assert!(posted.contains("\"_meta\""), "{posted}");
    assert!(posted.contains("\"foundry\""), "{posted}");
    assert!(posted.contains("\"credential\":\"sk-secret\""), "{posted}");
    assert!(posted.contains("\"endpoint\":\"https://x\""), "{posted}");
    assert!(posted.contains("\"model\":\"m1\""), "{posted}");
    assert_eq!(
        std::fs::read_to_string(base.join("skills/review.md")).unwrap(),
        "检查代码"
    );
    drop(sessions);
    std::fs::remove_dir_all(base).unwrap();
}

#[tokio::test]
async fn follow_up_reuses_live_process_streams_chunks_and_reads_nested_updates() {
    let marker_dir = temp_dir("reuse-marker");
    std::fs::create_dir_all(&marker_dir).unwrap();
    let marker_path = marker_dir.join("prompts.log");
    let marker_str = serde_json::to_string(&marker_path.to_string_lossy().as_ref()).unwrap();
    let script_body = format!(
        r#"#!/usr/bin/env python3
import sys, json
count = 0
for line in sys.stdin:
    msg = json.loads(line)
    method = msg.get('method')
    if method == 'initialize':
        print(json.dumps({{'jsonrpc':'2.0','id':msg['id'],'result':{{'protocolVersion':1}}}}), flush=True)
    elif method == 'session/new':
        print(json.dumps({{'jsonrpc':'2.0','id':msg['id'],'result':{{'sessionId':'agent-s1'}}}}), flush=True)
    elif method == 'session/resume':
        print(json.dumps({{'jsonrpc':'2.0','id':msg['id'],'result':{{'sessionId':'agent-s1'}}}}), flush=True)
    elif method == 'session/prompt':
        count += 1
        for text in ['p', 'on', 'g']:
            print(json.dumps({{'jsonrpc':'2.0','method':'session/update','params':{{'sessionId':'agent-s1','update':{{'sessionUpdate':'agent_message_chunk','content':{{'type':'text','text':text}}}}}}}}), flush=True)
        print(json.dumps({{'jsonrpc':'2.0','method':'session/update','params':{{'sessionId':'agent-s1','update':{{'sessionUpdate':'tool_call','title':'read','status':'in_progress'}}}}}}), flush=True)
        print(json.dumps({{'jsonrpc':'2.0','method':'session/update','params':{{'sessionId':'agent-s1','update':{{'sessionUpdate':'agent_message_chunk','content':{{'type':'text','text':'!'}}}}}}}}), flush=True)
        with open({marker_str}, 'a') as fh:
            fh.write('prompt-%d\n' % count)
        print(json.dumps({{'jsonrpc':'2.0','id':msg['id'],'result':{{'stopReason':'end_turn'}}}}), flush=True)
"#
    );
    let script_path = node_script(&script_body);
    let agent_script = script_path.clone();
    let event_reports = Arc::new(Mutex::new(Vec::new()));
    let captured_events = event_reports.clone();
    let (hub, _calls) = stub_hub(move |path, body| match path {
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok(
            serde_json::json!([registry_entry_json(
                "agent",
                &agent_script.to_string_lossy()
            )])
            .to_string(),
        ),
        NODE_EVENTS_PATH => {
            let posted: serde_json::Value = serde_json::from_slice(body).unwrap();
            for event in posted["events"].as_array().unwrap() {
                captured_events.lock().unwrap().push(event.clone());
            }
            StubReply::ok("{}")
        }
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let config = test_config(&hub, temp_dir("reuse-live"));
    let client = reqwest::Client::new();
    let mut sessions = Vec::new();
    let key = KeyPair::from_bytes([1u8; 32]);

    let start = NodeCommand {
        id: 1,
        kind: COMMAND_START_SESSION.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-1", "title": "t", "agent": "agent", "fd_message": "ping"
        })
        .to_string(),
    };
    let first = execute_command(
        &start,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(first.ok, "{}", first.detail);
    assert_eq!(sessions.len(), 1);
    let streamed = event_reports.lock().unwrap().clone();
    assert_eq!(streamed.len(), 5, "{streamed:?}");
    assert_eq!(streamed[0]["kind"], "agent");
    assert_eq!(streamed[0]["body"], "p");
    assert_eq!(streamed[0]["fd_chat_session_id"], "hub-1");
    assert_eq!(streamed[1]["body"], "on");
    assert_eq!(streamed[2]["body"], "g");
    assert_eq!(streamed[3]["kind"], "tool");
    assert_eq!(streamed[3]["fd_chat_session_id"], "hub-1");
    assert_eq!(streamed[4]["body"], "!");

    let resume = NodeCommand {
        id: 2,
        kind: COMMAND_RESUME_SESSION.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-1", "fd_agent_session_id": "agent-s1", "agent": "agent", "fd_message": "again"
        }).to_string(),
    };
    let second = execute_command(
        &resume,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(second.ok, "{}", second.detail);
    assert_eq!(
        sessions.len(),
        1,
        "resume must not spawn a second agent process"
    );
    assert_eq!(second.fd_agent_session_id.as_deref(), Some("agent-s1"));
    let streamed = event_reports.lock().unwrap().clone();
    assert_eq!(streamed.len(), 10, "{streamed:?}");
    assert_eq!(streamed[5]["body"], "p");
    assert_eq!(streamed[6]["body"], "on");
    assert_eq!(streamed[7]["body"], "g");
    assert_eq!(streamed[8]["kind"], "tool");
    assert_eq!(streamed[9]["body"], "!");

    std::fs::remove_dir_all(config.base).unwrap();
    std::fs::remove_dir_all(marker_dir).unwrap();
}

#[tokio::test]
async fn follow_up_matches_a_live_process_by_agent_session_id() {
    let script = agent_script("{}");
    let (hub, _calls) = stub_hub(move |path, _body| match path {
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok(
            serde_json::json!([registry_entry_json("amp", &script.to_string_lossy())]).to_string(),
        ),
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let config = test_config(&hub, temp_dir("reuse-hint"));
    let client = reqwest::Client::new();
    let mut sessions = Vec::new();
    let key = KeyPair::from_bytes([1u8; 32]);
    let start = NodeCommand {
        id: 1,
        kind: COMMAND_START_SESSION.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-a", "title": "t", "agent": "amp", "fd_message": "你好"
        })
        .to_string(),
    };
    let first = execute_command(
        &start,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(first.ok, "{}", first.detail);
    assert_eq!(sessions.len(), 1);
    let agent_id = sessions[0].summary.id.clone();
    // A different Hub session id still reaches the live process through the
    // agent session id recorded on it.
    let resume = NodeCommand {
        id: 2,
        kind: COMMAND_RESUME_SESSION.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-b",
            "fd_agent_session_id": agent_id,
            "agent": "amp",
            "fd_message": "继续"
        })
        .to_string(),
    };
    let second = execute_command(
        &resume,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(second.ok, "{}", second.detail);
    assert!(second.detail.contains("复用进程"), "{}", second.detail);
    assert_eq!(sessions.len(), 1);
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn follow_up_on_an_exited_live_process_is_reported() {
    let live_script = node_script("#!/bin/sh\nexit 0\n");
    let live_process = acp_client::AcpProcess::start(&live_script).unwrap();
    let (hub, _calls) = stub_hub(|_, _body| StubReply::ok("[]")).await;
    let config = test_config(&hub, temp_dir("exited-live"));
    let client = reqwest::Client::new();
    let key = KeyPair::from_bytes([1u8; 32]);
    let mut sessions = vec![LiveSession {
        summary: SessionSummary {
            id: "agent-gone".to_string(),
            title: "t".to_string(),
            cwd: "/tmp".to_string(),
            fd_node: None,
            fd_agent: None,
            fd_updated_at: None,
        },
        process: live_process,
        chat_id: "hub-gone".to_string(),
        base_commit: String::new(),
        work_branch: String::new(),
        models: Vec::new(),
        model_option_id: None,
    }];
    // The script exits at once; wait for it to actually go away so the exit
    // check cannot race the spawn.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !sessions[0].process.has_exited() {
        assert!(
            std::time::Instant::now() < deadline,
            "live script never exited"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let resume = NodeCommand {
        id: 1,
        kind: COMMAND_RESUME_SESSION.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-gone", "agent": "amp", "fd_message": "继续"
        })
        .to_string(),
    };
    let outcome = execute_command(
        &resume,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(!outcome.ok);
    assert!(
        outcome
            .detail
            .contains("agent process for this session has exited"),
        "{}",
        outcome.detail
    );
    std::fs::remove_file(live_script).unwrap();
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn follow_up_prompt_failure_on_a_live_process_is_reported() {
    let count_path = temp_dir("reuse-fail-count").join("count");
    std::fs::create_dir_all(count_path.parent().unwrap()).unwrap();
    let count_text = count_path.display().to_string();
    let script = node_script(&format!(
        r#"#!/bin/sh
count=0
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"protocolVersion\":1}}}}" ;;
    *'"session/new"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"sessionId\":\"agent-s1\"}}}}" ;;
    *'"session/resume"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"sessionId\":\"agent-s1\"}}}}" ;;
    *'"session/prompt"'*)
      count=$((count + 1))
      echo "$count" > "{count_text}"
      if [ "$count" = "1" ]; then
        printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"stopReason\":\"end_turn\"}}}}"
      else
        printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{{\"code\":-1,\"message\":\"second prompt broke\"}}}}"
      fi
      ;;
  esac
done
"#
    ));
    let (hub, _calls) = stub_hub(move |path, _body| match path {
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok(
            serde_json::json!([registry_entry_json("amp", &script.to_string_lossy())]).to_string(),
        ),
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let config = test_config(&hub, temp_dir("reuse-fail"));
    let client = reqwest::Client::new();
    let mut sessions = Vec::new();
    let key = KeyPair::from_bytes([1u8; 32]);
    let start = NodeCommand {
        id: 1,
        kind: COMMAND_START_SESSION.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-1", "title": "t", "agent": "amp", "fd_message": "你好"
        })
        .to_string(),
    };
    let first = execute_command(
        &start,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(first.ok, "{}", first.detail);
    let resume = NodeCommand {
        id: 2,
        kind: COMMAND_RESUME_SESSION.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-1", "agent": "amp", "fd_message": "again"
        })
        .to_string(),
    };
    let second = execute_command(
        &resume,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(!second.ok);
    assert!(
        second
            .detail
            .contains("session/prompt failed: second prompt broke"),
        "{}",
        second.detail
    );
    std::fs::remove_dir_all(count_path.parent().unwrap()).unwrap();
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn session_resume_transport_failure_and_session_new_transport_failure_are_reported() {
    let exits_on_new = node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/new"'*) exit 0 ;;
  esac
done
"#,
    );
    let exits_on_resume = node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/resume"'*) exit 0 ;;
  esac
done
"#,
    );
    let (hub, _calls) = stub_hub(move |path, _body| match path {
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok(
            serde_json::json!([
                registry_entry_json("new-quits", &exits_on_new.to_string_lossy()),
                registry_entry_json("resume-quits", &exits_on_resume.to_string_lossy()),
            ])
            .to_string(),
        ),
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let config = test_config(&hub, temp_dir("session-transport-fail"));
    let client = reqwest::Client::new();
    let mut sessions = Vec::new();
    let key = KeyPair::from_bytes([1u8; 32]);
    let start = NodeCommand {
        id: 1,
        kind: COMMAND_START_SESSION.to_string(),
        payload: serde_json::json!({
            "session_id": "s1", "title": "t", "agent": "new-quits", "fd_message": "你好"
        })
        .to_string(),
    };
    let start_outcome = execute_command(
        &start,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(!start_outcome.ok);
    assert!(
        start_outcome.detail.contains("session command failed: "),
        "{}",
        start_outcome.detail
    );
    let resume = NodeCommand {
        id: 2,
        kind: COMMAND_RESUME_SESSION.to_string(),
        payload: serde_json::json!({
            "session_id": "s1", "agent": "resume-quits", "fd_message": "你好"
        })
        .to_string(),
    };
    let resume_outcome = execute_command(
        &resume,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(!resume_outcome.ok);
    assert!(
        resume_outcome.detail.contains("session command failed: "),
        "{}",
        resume_outcome.detail
    );
    assert!(sessions.is_empty());
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn report_plan_posts_the_snapshot_and_survives_an_unreachable_hub() {
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen_handler = seen.clone();
    let (hub, _calls) = stub_hub(move |path, body| {
        if path == protocol::NODE_PLAN_PATH {
            seen_handler
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(body).to_string());
        }
        StubReply::ok("{\"ok\":true}")
    })
    .await;
    let ctx = session::PromptContext {
        client: reqwest::Client::new(),
        hub: hub.clone(),
        node: "devbox".to_string(),
        key: KeyPair::from_bytes([1u8; 32]),
        decisions: Arc::new(Mutex::new(std::collections::HashMap::new())),
    };
    let entries = vec![acp::PlanEntry {
        content: "分析".to_string(),
        priority: "high".to_string(),
        status: "completed".to_string(),
    }];
    let ctx_for_task = session::PromptContext {
        client: ctx.client.clone(),
        hub: ctx.hub.clone(),
        node: ctx.node.clone(),
        key: KeyPair::from_bytes([1u8; 32]),
        decisions: ctx.decisions.clone(),
    };
    let result = tokio::task::spawn_blocking(move || {
        session::report_plan(&ctx_for_task, "agent-1", "c1", entries)
    })
    .await
    .unwrap();
    assert!(result.is_ok(), "{:?}", result.err());
    let bodies = seen.lock().unwrap().clone();
    assert_eq!(bodies.len(), 1);
    let sent: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
    assert_eq!(sent["node_name"], "devbox");
    assert_eq!(sent["session_id"], "agent-1");
    assert_eq!(sent["fd_chat_session_id"], "c1");
    assert_eq!(sent["entries"][0]["content"], "分析");
    assert_eq!(sent["entries"][0]["status"], "completed");

    // A dead Hub yields an error the prompt loop can log without aborting.
    let failing = session::PromptContext {
        client: reqwest::Client::builder()
            .timeout(Duration::from_millis(100))
            .build()
            .unwrap(),
        hub: "http://127.0.0.1:1".to_string(),
        node: "devbox".to_string(),
        key: KeyPair::from_bytes([1u8; 32]),
        decisions: Arc::new(Mutex::new(std::collections::HashMap::new())),
    };
    let failed = tokio::task::spawn_blocking(move || {
        session::report_plan(
            &failing,
            "agent-1",
            "c1",
            vec![acp::PlanEntry {
                content: "x".to_string(),
                priority: String::new(),
                status: "pending".to_string(),
            }],
        )
    })
    .await
    .unwrap();
    assert!(failed.is_err());
}

#[tokio::test]
async fn git_merge_and_cleanup_commands_are_dispatched() {
    let (hub, _calls) = stub_hub(|_, _| StubReply::ok("{}")).await;
    let config = test_config(&hub, temp_dir("git-commands"));
    let client = reqwest::Client::new();
    let key = KeyPair::from_bytes([9u8; 32]);
    let mut sessions = Vec::new();
    let decisions = Default::default();
    for (kind, expected) in [
        (protocol::COMMAND_GIT_PUSH_BRANCH, "git push failed"),
        (protocol::COMMAND_GIT_LOCAL_MERGE, "git local merge failed"),
        (
            protocol::COMMAND_WORKTREE_CLEANUP,
            "worktree cleanup failed",
        ),
    ] {
        let command = NodeCommand {
            id: 1,
            kind: kind.to_string(),
            payload: serde_json::json!({"session_id":"s1"}).to_string(),
        };
        let outcome =
            execute_command(&command, &config, &client, &key, &mut sessions, &decisions).await;
        assert!(!outcome.ok);
        assert!(outcome.detail.contains(expected), "{}", outcome.detail);
    }
    // Session cleanup removes the working directory and drops the live session.
    let alive = node_script("#!/bin/sh\nsleep 30\n");
    let mut live = vec![live_session(&alive, "agent-s1")];
    live[0].chat_id = "hub-s1".to_string();
    let session_dir = config.work_dir.join("session-cleanup");
    std::fs::create_dir_all(session_dir.join(".foundry/attachments")).unwrap();
    std::fs::write(session_dir.join(".foundry/attachments/a.txt"), "x").unwrap();
    let command = NodeCommand {
        id: 3,
        kind: protocol::COMMAND_SESSION_CLEANUP.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-s1",
            "fd_work_dir": session_dir.to_string_lossy(),
        })
        .to_string(),
    };
    let outcome = execute_command(&command, &config, &client, &key, &mut live, &decisions).await;
    assert!(outcome.ok, "{}", outcome.detail);
    assert!(outcome.detail.starts_with("removed:"));
    assert!(!session_dir.exists());
    assert!(live.is_empty());

    // A malformed cleanup payload fails with a readable prefix.
    let bad = NodeCommand {
        id: 4,
        kind: protocol::COMMAND_SESSION_CLEANUP.to_string(),
        payload: "not-json".to_string(),
    };
    let outcome = execute_command(&bad, &config, &client, &key, &mut live, &decisions).await;
    assert!(!outcome.ok);
    assert!(outcome.detail.contains("session cleanup failed"));

    let plain = config.work_dir.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let command = NodeCommand {
        id: 2,
        kind: protocol::COMMAND_WORKTREE_CLEANUP.to_string(),
        payload: serde_json::json!({
            "session_id": "s1",
            "fd_work_dir": plain.to_string_lossy(),
        })
        .to_string(),
    };
    let outcome =
        execute_command(&command, &config, &client, &key, &mut sessions, &decisions).await;
    assert!(outcome.ok);
    assert!(outcome.detail.starts_with("removed:"));
    assert!(!plain.exists());
    std::fs::remove_dir_all(config.base).unwrap();
}

fn git_in(dir: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=Foundry",
            "-c",
            "user.email=foundry@localhost",
        ])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {:?} failed", args);
}

fn git_origin(root: &Path) -> PathBuf {
    let origin = root.join("origin.git");
    let seed = root.join("seed");
    std::fs::create_dir_all(&seed).unwrap();
    git_in(root, &["init", "--bare", origin.to_string_lossy().as_ref()]);
    git_in(&seed, &["init"]);
    git_in(&seed, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    std::fs::write(seed.join("README.md"), "seed").unwrap();
    git_in(&seed, &["add", "."]);
    git_in(&seed, &["commit", "-m", "seed"]);
    git_in(
        &seed,
        &["remote", "add", "origin", origin.to_string_lossy().as_ref()],
    );
    git_in(&seed, &["push", "origin", "main"]);
    origin
}

fn agent_with_plan_script() -> PathBuf {
    node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/new"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"plan-1\"}}" ;;
    *'"session/prompt"'*)
      printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionUpdate":"plan","entries":[{"content":"分析","status":"in_progress"}]}}'
      printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"stopReason\":\"end_turn\"}}" ;;
  esac
done
"#,
    )
}

#[tokio::test]
async fn session_prompt_reports_plan_updates_to_hub() {
    let script = agent_with_plan_script();
    let plan_calls = Arc::new(AtomicUsize::new(0));
    let counter = plan_calls.clone();
    let (hub, _calls) = stub_hub(move |path, _body| match path {
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok(
            serde_json::json!([registry_entry_json("agent", &script.to_string_lossy())])
                .to_string(),
        ),
        protocol::NODE_PLAN_PATH => {
            if counter.fetch_add(1, Ordering::Relaxed) == 0 {
                StubReply::ok("{}")
            } else {
                StubReply::error(500, "plan failed")
            }
        }
        _ => StubReply::ok("{}"),
    })
    .await;
    let config = test_config(&hub, temp_dir("plan-callback"));
    let client = reqwest::Client::new();
    let key = KeyPair::from_bytes([1u8; 32]);
    for _ in 0..2 {
        let mut sessions = Vec::new();
        let start = NodeCommand {
            id: 1,
            kind: COMMAND_START_SESSION.to_string(),
            payload: serde_json::json!({
                "session_id": "c1",
                "title": "t",
                "agent": "agent",
                "fd_message": "做点事"
            })
            .to_string(),
        };
        let outcome = execute_command(
            &start,
            &config,
            &client,
            &key,
            &mut sessions,
            &Default::default(),
        )
        .await;
        assert!(outcome.ok, "{}", outcome.detail);
    }
    assert_eq!(plan_calls.load(Ordering::Relaxed), 2);
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn git_session_reports_workdir_and_survives_events_failure() {
    let script = agent_script("{}");
    let root = temp_dir("git-events");
    let origin = git_origin(&root);
    let event_calls = Arc::new(AtomicUsize::new(0));
    let counter = event_calls.clone();
    let (hub, _calls) = stub_hub(move |path, _body| match path {
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok(
            serde_json::json!([registry_entry_json("agent", &script.to_string_lossy())])
                .to_string(),
        ),
        NODE_EVENTS_PATH => {
            if counter.fetch_add(1, Ordering::Relaxed) == 0 {
                StubReply::ok("{}")
            } else {
                StubReply::error(500, "events failed")
            }
        }
        _ => StubReply::ok("{}"),
    })
    .await;
    let node_root = root.join("node");
    std::fs::create_dir_all(&node_root).unwrap();
    let config = test_config(&hub, node_root);
    let client = reqwest::Client::new();
    let key = KeyPair::from_bytes([2u8; 32]);
    for session_id in ["hub-1", "hub-2"] {
        let mut sessions = Vec::new();
        let start = NodeCommand {
            id: 1,
            kind: COMMAND_START_SESSION.to_string(),
            payload: serde_json::json!({
                "session_id": session_id,
                "title": "t",
                "agent": "agent",
                "fd_message": "",
                "fd_git_url": origin.to_string_lossy(),
                "fd_base_branch": "main",
                "fd_project_slug": "p"
            })
            .to_string(),
        };
        let outcome = execute_command(
            &start,
            &config,
            &client,
            &key,
            &mut sessions,
            &Default::default(),
        )
        .await;
        assert!(outcome.ok, "{}", outcome.detail);
    }
    assert_eq!(event_calls.load(Ordering::Relaxed), 2);
    std::fs::remove_dir_all(config.base).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn git_command_dispatchers_succeed_on_a_real_repository() {
    let (hub, _calls) = stub_hub(|_, _| StubReply::ok("{}")).await;
    let config = test_config(&hub, temp_dir("git-dispatch"));
    let root = temp_dir("git-dispatch-repo");
    let origin = git_origin(&root);
    let work = root.join("work");
    git_in(
        &root,
        &[
            "clone",
            origin.to_string_lossy().as_ref(),
            work.to_string_lossy().as_ref(),
        ],
    );
    git_in(&work, &["checkout", "-b", "fd/x"]);
    std::fs::write(work.join("change.txt"), "x").unwrap();
    git_in(&work, &["add", "."]);
    git_in(&work, &["commit", "-m", "change"]);
    let payload = protocol::GitCommandPayload {
        session_id: "sess1234".to_string(),
        title: "t".to_string(),
        fd_project_id: String::new(),
        fd_work_dir: work.to_string_lossy().into_owned(),
        fd_base_branch: "main".to_string(),
        fd_work_branch: "fd/x".to_string(),
        fd_base_commit: String::new(),
        fd_git_url: origin.to_string_lossy().into_owned(),
        fd_git_token: String::new(),
        fd_git_kind: "github".to_string(),
        fd_merge_strategy: String::new(),
        fd_force_cleanup: false,
        fd_repo_key: String::new(),
    };
    let client = reqwest::Client::new();
    let key = KeyPair::from_bytes([7u8; 32]);
    let mut sessions = Vec::new();
    for (id, kind, needle) in [
        (1, protocol::COMMAND_GIT_SYNC, "已同步主分支"),
        (2, protocol::COMMAND_GIT_PUSH_BRANCH, "已推送分支"),
        (3, protocol::COMMAND_GIT_LOCAL_MERGE, "已本地合并"),
    ] {
        let command = NodeCommand {
            id,
            kind: kind.to_string(),
            payload: serde_json::to_string(&payload).unwrap(),
        };
        let outcome = execute_command(
            &command,
            &config,
            &client,
            &key,
            &mut sessions,
            &Default::default(),
        )
        .await;
        assert!(outcome.ok, "{} {}", kind, outcome.detail);
        assert!(outcome.detail.contains(needle), "{}", outcome.detail);
    }
    std::fs::remove_dir_all(config.base).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn switch_model_reuses_live_process_and_skips_prompt() {
    let prompt_log = temp_dir("switch-model-prompt").join("prompted");
    let prompt_text = prompt_log.display().to_string();
    let agent = node_script(&format!(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"protocolVersion\":1}}}}" ;;
    *'"session/set_model"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{}}}}" ;;
    *'"session/prompt"'*) printf 'prompted' > "{prompt_text}"; printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"stopReason\":\"end_turn\"}}}}" ;;
  esac
done
"#
    ));
    let mut sessions = vec![LiveSession {
        summary: SessionSummary {
            id: "agent-s1".to_string(),
            title: "t".to_string(),
            cwd: "/tmp".to_string(),
            fd_node: None,
            fd_agent: None,
            fd_updated_at: None,
        },
        process: acp_client::AcpProcess::start(&agent).unwrap(),
        chat_id: "hub-s1".to_string(),
        base_commit: String::new(),
        work_branch: String::new(),
        models: vec!["m1".to_string(), "m2".to_string()],
        model_option_id: None,
    }];
    let config = test_config("http://127.0.0.1:1", temp_dir("switch-model"));
    let client = reqwest::Client::new();
    let key = KeyPair::from_bytes([1u8; 32]);
    let command = NodeCommand {
        id: 1,
        kind: protocol::COMMAND_SWITCH_MODEL.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-s1",
            "fd_model": "m2"
        })
        .to_string(),
    };
    let outcome = execute_command(
        &command,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(outcome.ok, "{}", outcome.detail);
    assert!(outcome.detail.contains("m2"), "{}", outcome.detail);
    assert_eq!(sessions.len(), 1);
    assert!(!prompt_log.exists(), "switching the model must not prompt");
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn session_new_captures_advertised_models_and_config_option() {
    let agent = node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/new"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"new-s1\",\"models\":{\"availableModels\":[{\"modelId\":\"m1\"},{\"modelId\":\"m2\"}]},\"configOptions\":[{\"id\":\"model\",\"category\":\"model\",\"options\":[{\"value\":\"m2\"},{\"value\":\"m3\"}]}]}}" ;;
    *'"session/set_model"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{}}" ;;
    *'"session/prompt"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"stopReason\":\"end_turn\"}}" ;;
  esac
done
"#,
    );
    let (hub, _calls) = stub_hub(move |path, _body| match path {
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok(
            serde_json::json!([registry_entry_json("amp", &agent.to_string_lossy())]).to_string(),
        ),
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let config = test_config(&hub, temp_dir("capture-models"));
    let client = reqwest::Client::new();
    let mut sessions = Vec::new();
    let start = NodeCommand {
        id: 1,
        kind: "start_session".to_string(),
        payload: serde_json::json!({
            "session_id": "hub-s1",
            "title": "t",
            "agent": "amp",
            "fd_message": "开始",
            "fd_model": "m1"
        })
        .to_string(),
    };
    let key = KeyPair::from_bytes([1u8; 32]);
    let outcome = execute_command(
        &start,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(outcome.ok, "{}", outcome.detail);
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].models, vec!["m1", "m2", "m3"]);
    assert_eq!(sessions[0].model_option_id.as_deref(), Some("model"));
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn apply_model_switch_returns_the_config_option_error_message() {
    let agent = node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/set_model"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-1,\"message\":\"set failed\"}}" ;;
    *'"session/set_config_option"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-1,\"message\":\"config failed\"}}" ;;
  esac
done
"#,
    );
    let mut process = acp_client::AcpProcess::start(&agent).unwrap();
    let error = apply_model_switch(&mut process, "s1", "m2", Some("model")).unwrap_err();
    assert_eq!(error, "config failed");
    drop(process);
    std::fs::remove_file(agent).unwrap();
}

#[tokio::test]
async fn switch_model_falls_back_to_restart_and_resume_without_prompt() {
    let log_dir = temp_dir("switch-model-fallback");
    let model_log = log_dir.join("models.log");
    let prompt_log = log_dir.join("prompted");
    let model_text = model_log.display().to_string();
    let prompt_text = prompt_log.display().to_string();
    let agent = node_script(&format!(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"protocolVersion\":1}}}}" ;;
    *'"session/set_model"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{{\"code\":-1,\"message\":\"hot switch unsupported\"}}}}" ;;
    *'"session/resume"'*) printf '%s\n' "$line" >> "{model_text}"; printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"sessionId\":\"agent-s1\"}}}}" ;;
    *'"session/prompt"'*) printf 'prompted' > "{prompt_text}"; printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"stopReason\":\"end_turn\"}}}}" ;;
  esac
done
"#
    ));
    let (hub, _calls) = stub_hub({
        let agent = agent.to_string_lossy().to_string();
        move |path, _body| match path {
            NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
            NODE_REGISTRY_PATH => {
                StubReply::ok(serde_json::json!([registry_entry_json("amp", &agent)]).to_string())
            }
            other => StubReply::error(404, format!("unexpected {other}")),
        }
    })
    .await;
    let config = test_config(&hub, temp_dir("switch-model-fallback-config"));
    let work_dir = config.work_dir.join("sess");
    let mut sessions = vec![LiveSession {
        summary: SessionSummary {
            id: "agent-s1".to_string(),
            title: "t".to_string(),
            cwd: work_dir.to_string_lossy().to_string(),
            fd_node: None,
            fd_agent: Some("amp".to_string()),
            fd_updated_at: None,
        },
        process: acp_client::AcpProcess::start(&agent).unwrap(),
        chat_id: "hub-s1".to_string(),
        base_commit: String::new(),
        work_branch: String::new(),
        models: Vec::new(),
        model_option_id: None,
    }];
    let command = NodeCommand {
        id: 1,
        kind: protocol::COMMAND_SWITCH_MODEL.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-s1",
            "title": "t",
            "agent": "amp",
            "fd_model": "m2",
            "fd_agent_session_id": "agent-s1",
            "fd_work_dir": work_dir.to_string_lossy()
        })
        .to_string(),
    };
    let client = reqwest::Client::new();
    let key = KeyPair::from_bytes([1u8; 32]);
    let outcome = execute_command(
        &command,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(outcome.ok, "{}", outcome.detail);
    assert!(outcome.detail.contains("m2"), "{}", outcome.detail);
    assert_eq!(sessions.len(), 1);
    assert!(std::fs::read_to_string(&model_log)
        .unwrap()
        .contains("\"model\":\"m2\""));
    assert!(
        !prompt_log.exists(),
        "restarting for a model switch must not prompt"
    );
    std::fs::remove_dir_all(config.base).unwrap();
    std::fs::remove_dir_all(log_dir).unwrap();
}

#[tokio::test]
async fn switch_agent_starts_new_agent_in_the_same_work_dir_with_summary() {
    let log_dir = temp_dir("switch-agent");
    let prompt_log = log_dir.join("agent-prompt.txt");
    let prompt_text = prompt_log.display().to_string();
    let new_agent = node_script(&format!(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"protocolVersion\":1}}}}" ;;
    *'"session/new"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"sessionId\":\"new-agent-s1\"}}}}" ;;
    *'"session/prompt"'*) printf '%s\n' "$line" > "{prompt_text}"; printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"stopReason\":\"end_turn\"}}}}" ;;
  esac
done
"#
    ));
    let old_agent = node_script("#!/bin/sh\nwhile read line; do :; done\n");
    let (hub, _calls) = stub_hub({
        let old = old_agent.to_string_lossy().to_string();
        let new = new_agent.to_string_lossy().to_string();
        move |path, _body| match path {
            NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
            NODE_REGISTRY_PATH => StubReply::ok(
                serde_json::json!([
                    registry_entry_json("old", &old),
                    registry_entry_json("new", &new)
                ])
                .to_string(),
            ),
            other => StubReply::error(404, format!("unexpected {other}")),
        }
    })
    .await;
    let config = test_config(&hub, temp_dir("switch-agent-config"));
    let work_dir = config.work_dir.join("sess");
    std::fs::create_dir_all(&work_dir).unwrap();
    let mut sessions = vec![LiveSession {
        summary: SessionSummary {
            id: "old-agent-s1".to_string(),
            title: "t".to_string(),
            cwd: work_dir.to_string_lossy().to_string(),
            fd_node: None,
            fd_agent: Some("old".to_string()),
            fd_updated_at: None,
        },
        process: acp_client::AcpProcess::start(&old_agent).unwrap(),
        chat_id: "other-hub".to_string(),
        base_commit: String::new(),
        work_branch: String::new(),
        models: Vec::new(),
        model_option_id: None,
    }];
    let command = NodeCommand {
        id: 1,
        kind: protocol::COMMAND_SWITCH_AGENT.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-s1",
            "title": "t",
            "agent": "new",
            "fd_message": "SUMMARY-CONTEXT",
            "fd_agent_session_id": "old-agent-s1",
            "fd_work_dir": ""
        })
        .to_string(),
    };
    let client = reqwest::Client::new();
    let key = KeyPair::from_bytes([1u8; 32]);
    let outcome = execute_command(
        &command,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(outcome.ok, "{}", outcome.detail);
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].summary.id, "new-agent-s1");
    assert_eq!(sessions[0].summary.fd_agent.as_deref(), Some("new"));
    assert_eq!(
        sessions[0].summary.cwd,
        work_dir.to_string_lossy().to_string()
    );
    let prompt = std::fs::read_to_string(&prompt_log).unwrap();
    assert!(prompt.contains("SUMMARY-CONTEXT"), "{prompt}");
    std::fs::remove_dir_all(config.base).unwrap();
    std::fs::remove_dir_all(log_dir).unwrap();
}

#[tokio::test]
async fn session_model_meta_handles_partial_entries_and_missing_results() {
    let partial = node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/new"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"partial-s1\",\"models\":{\"availableModels\":[{\"modelId\":\"m1\"},{}]},\"configOptions\":[{\"id\":\"model\",\"category\":\"model\",\"options\":[{\"value\":\"m2\"},{}]},{\"id\":\"temperature\",\"category\":\"other\"},{\"id\":\"\",\"category\":\"model\",\"options\":[]}]}}" ;;
  esac
done
"#,
    );
    let null_resume = node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/resume"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":null}" ;;
  esac
done
"#,
    );
    let (hub, _calls) = stub_hub({
        let partial = partial.to_string_lossy().to_string();
        let null_resume = null_resume.to_string_lossy().to_string();
        move |path, _body| match path {
            NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
            NODE_REGISTRY_PATH => StubReply::ok(
                serde_json::json!([
                    registry_entry_json("partial", &partial),
                    registry_entry_json("nullresume", &null_resume)
                ])
                .to_string(),
            ),
            other => StubReply::error(404, format!("unexpected {other}")),
        }
    })
    .await;
    let config = test_config(&hub, temp_dir("model-meta"));
    let client = reqwest::Client::new();
    let key = KeyPair::from_bytes([1u8; 32]);
    let mut sessions = Vec::new();
    let start = NodeCommand {
        id: 1,
        kind: protocol::COMMAND_START_SESSION.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-partial",
            "title": "partial",
            "agent": "partial"
        })
        .to_string(),
    };
    let outcome = execute_command(
        &start,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(outcome.ok, "{}", outcome.detail);
    assert_eq!(sessions[0].models, vec!["m1", "m2"]);
    assert_eq!(sessions[0].model_option_id.as_deref(), Some("model"));
    sessions.clear();
    let work_dir = config.work_dir.join("resume-null");
    std::fs::create_dir_all(&work_dir).unwrap();
    let resume = NodeCommand {
        id: 2,
        kind: protocol::COMMAND_RESUME_SESSION.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-null",
            "agent": "nullresume",
            "fd_agent_session_id": "agent-null",
            "fd_work_dir": work_dir.to_string_lossy()
        })
        .to_string(),
    };
    let outcome = execute_command(
        &resume,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(outcome.ok, "{}", outcome.detail);
    assert!(sessions[0].models.is_empty());
    assert_eq!(sessions[0].summary.id, "agent-null");
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn hot_switch_uses_model_config_option_when_set_model_fails() {
    let agent = node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/set_model"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-1,\"message\":\"no set_model\"}}" ;;
    *'"session/set_config_option"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{}}" ;;
  esac
done
"#,
    );
    let config = test_config("http://127.0.0.1:1", temp_dir("switch-model-config"));
    let mut sessions = vec![LiveSession {
        summary: SessionSummary {
            id: "agent-s1".to_string(),
            title: "t".to_string(),
            cwd: "/tmp".to_string(),
            fd_node: None,
            fd_agent: None,
            fd_updated_at: None,
        },
        process: acp_client::AcpProcess::start(&agent).unwrap(),
        chat_id: "hub-s1".to_string(),
        base_commit: String::new(),
        work_branch: String::new(),
        models: Vec::new(),
        model_option_id: Some("model".to_string()),
    }];
    let client = reqwest::Client::new();
    let key = KeyPair::from_bytes([1u8; 32]);
    let command = NodeCommand {
        id: 1,
        kind: protocol::COMMAND_SWITCH_MODEL.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-s1",
            "fd_model": "m2"
        })
        .to_string(),
    };
    let outcome = execute_command(
        &command,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(outcome.ok, "{}", outcome.detail);
    assert!(outcome.detail.contains("模型已切换"), "{}", outcome.detail);
    assert_eq!(sessions.len(), 1);
    assert!(!sessions[0].process.has_exited());
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn hot_switch_falls_back_when_config_option_rejects_with_empty_message() {
    let agent = node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/set_model"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-1,\"message\":\"set model broke\"}}" ;;
    *'"session/set_config_option"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-1,\"message\":\"$FD_MODEL\"}}" ;;
    *'"session/resume"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"agent-s1\",\"configOptions\":[{\"id\":\"model\",\"category\":\"model\"}]}}" ;;
  esac
done
"#,
    );
    let (hub, _calls) = stub_hub({
        let agent = agent.to_string_lossy().to_string();
        move |path, _body| match path {
            NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
            NODE_REGISTRY_PATH => {
                StubReply::ok(serde_json::json!([registry_entry_json("amp", &agent)]).to_string())
            }
            other => StubReply::error(404, format!("unexpected {other}")),
        }
    })
    .await;
    let config = test_config(&hub, temp_dir("switch-model-empty-config-error"));
    let work_dir = config.work_dir.join("sess");
    std::fs::create_dir_all(&work_dir).unwrap();
    let mut sessions = vec![LiveSession {
        summary: SessionSummary {
            id: "agent-s1".to_string(),
            title: "t".to_string(),
            cwd: work_dir.to_string_lossy().to_string(),
            fd_node: None,
            fd_agent: Some("amp".to_string()),
            fd_updated_at: None,
        },
        process: acp_client::AcpProcess::start(&agent).unwrap(),
        chat_id: "hub-s1".to_string(),
        base_commit: String::new(),
        work_branch: String::new(),
        models: Vec::new(),
        model_option_id: Some("model".to_string()),
    }];
    let command = NodeCommand {
        id: 1,
        kind: protocol::COMMAND_SWITCH_MODEL.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-s1",
            "title": "t",
            "agent": "amp",
            "fd_model": "m2",
            "fd_agent_session_id": "agent-s1",
            "fd_work_dir": work_dir.to_string_lossy()
        })
        .to_string(),
    };
    let client = reqwest::Client::new();
    let key = KeyPair::from_bytes([1u8; 32]);
    let outcome = execute_command(
        &command,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(outcome.ok, "{}", outcome.detail);
    assert!(outcome.detail.contains("重启恢复"), "{}", outcome.detail);
    let second = NodeCommand {
        id: 2,
        kind: protocol::COMMAND_SWITCH_MODEL.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-s1",
            "title": "t",
            "agent": "amp",
            "fd_model": "m3",
            "fd_agent_session_id": "agent-s1",
            "fd_work_dir": work_dir.to_string_lossy()
        })
        .to_string(),
    };
    let outcome = execute_command(
        &second,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(outcome.ok, "{}", outcome.detail);
    assert!(outcome.detail.contains("重启恢复"), "{}", outcome.detail);
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn hot_switch_handles_transport_failures_during_model_and_config_calls() {
    let dies_on_set = node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/set_model"'*) exit 0 ;;
    *'"session/resume"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"agent-s1\"}}" ;;
  esac
done
"#,
    );
    let dies_on_config = node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/set_model"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-1,\"message\":\"no set_model\"}}" ;;
    *'"session/set_config_option"'*) exit 0 ;;
    *'"session/resume"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"agent-s2\"}}" ;;
  esac
done
"#,
    );
    let (hub, _calls) = stub_hub({
        let dies_on_set = dies_on_set.to_string_lossy().to_string();
        let dies_on_config = dies_on_config.to_string_lossy().to_string();
        move |path, _body| match path {
            NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
            NODE_REGISTRY_PATH => StubReply::ok(
                serde_json::json!([
                    registry_entry_json("dies-set", &dies_on_set),
                    registry_entry_json("dies-config", &dies_on_config)
                ])
                .to_string(),
            ),
            other => StubReply::error(404, format!("unexpected {other}")),
        }
    })
    .await;
    let config = test_config(&hub, temp_dir("switch-model-transport"));
    let work_dir = config.work_dir.join("sess");
    std::fs::create_dir_all(&work_dir).unwrap();
    let client = reqwest::Client::new();
    let key = KeyPair::from_bytes([1u8; 32]);
    for (id, agent_name, option_id) in [
        (1, "dies-set", None),
        (2, "dies-config", Some("model".to_string())),
    ] {
        let mut sessions = vec![LiveSession {
            summary: SessionSummary {
                id: format!("agent-{id}"),
                title: "t".to_string(),
                cwd: work_dir.to_string_lossy().to_string(),
                fd_node: None,
                fd_agent: Some(agent_name.to_string()),
                fd_updated_at: None,
            },
            process: acp_client::AcpProcess::start(&if agent_name == "dies-set" {
                dies_on_set.clone()
            } else {
                dies_on_config.clone()
            })
            .unwrap(),
            chat_id: "hub-s1".to_string(),
            base_commit: String::new(),
            work_branch: String::new(),
            models: Vec::new(),
            model_option_id: option_id,
        }];
        let command = NodeCommand {
            id,
            kind: protocol::COMMAND_SWITCH_MODEL.to_string(),
            payload: serde_json::json!({
                "session_id": "hub-s1",
                "title": "t",
                "agent": agent_name,
                "fd_model": "m2",
                "fd_agent_session_id": format!("agent-{id}"),
                "fd_work_dir": work_dir.to_string_lossy()
            })
            .to_string(),
        };
        let outcome = execute_command(
            &command,
            &config,
            &client,
            &key,
            &mut sessions,
            &Default::default(),
        )
        .await;
        assert!(outcome.ok, "{}", outcome.detail);
        assert!(outcome.detail.contains("重启恢复"), "{}", outcome.detail);
    }
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn switch_model_uses_live_work_dir_and_session_id_when_payload_omits_them() {
    let agent = node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/set_model"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-1,\"message\":\"no hot switch\"}}" ;;
    *'"session/resume"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"agent-s1\"}}" ;;
  esac
done
"#,
    );
    let (hub, _calls) = stub_hub({
        let agent = agent.to_string_lossy().to_string();
        move |path, _body| match path {
            NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
            NODE_REGISTRY_PATH => {
                StubReply::ok(serde_json::json!([registry_entry_json("amp", &agent)]).to_string())
            }
            other => StubReply::error(404, format!("unexpected {other}")),
        }
    })
    .await;
    let config = test_config(&hub, temp_dir("switch-model-live-ids"));
    let work_dir = config.work_dir.join("sess");
    std::fs::create_dir_all(&work_dir).unwrap();
    let mut sessions = vec![LiveSession {
        summary: SessionSummary {
            id: "agent-s1".to_string(),
            title: "t".to_string(),
            cwd: work_dir.to_string_lossy().to_string(),
            fd_node: None,
            fd_agent: Some("amp".to_string()),
            fd_updated_at: None,
        },
        process: acp_client::AcpProcess::start(&agent).unwrap(),
        chat_id: "hub-s1".to_string(),
        base_commit: String::new(),
        work_branch: String::new(),
        models: Vec::new(),
        model_option_id: None,
    }];
    let command = NodeCommand {
        id: 1,
        kind: protocol::COMMAND_SWITCH_MODEL.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-s1",
            "title": "t",
            "agent": "amp",
            "fd_model": "m2"
        })
        .to_string(),
    };
    let client = reqwest::Client::new();
    let key = KeyPair::from_bytes([1u8; 32]);
    let outcome = execute_command(
        &command,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(outcome.ok, "{}", outcome.detail);
    assert!(outcome.detail.contains("重启恢复"), "{}", outcome.detail);
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].summary.cwd, work_dir.to_string_lossy());
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn switch_model_falls_back_when_exited_or_missing_ids() {
    let dead = node_script("#!/bin/sh\nexit 0\n");
    let live = node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/resume"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"agent-s1\"}}" ;;
  esac
done
"#,
    );
    let (hub, _calls) = stub_hub({
        let dead = dead.to_string_lossy().to_string();
        let live = live.to_string_lossy().to_string();
        move |path, _body| match path {
            NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
            NODE_REGISTRY_PATH => StubReply::ok(
                serde_json::json!([
                    registry_entry_json("dead", &dead),
                    registry_entry_json("live", &live)
                ])
                .to_string(),
            ),
            other => StubReply::error(404, format!("unexpected {other}")),
        }
    })
    .await;
    let config = test_config(&hub, temp_dir("switch-model-dead"));
    let client = reqwest::Client::new();
    let key = KeyPair::from_bytes([1u8; 32]);
    let mut process = acp_client::AcpProcess::start(&dead).unwrap();
    assert!(wait_until_exited(&mut process, 100).await);
    let mut sessions = vec![LiveSession {
        summary: SessionSummary {
            id: "dead-s1".to_string(),
            title: "t".to_string(),
            cwd: config.work_dir.join("sess").to_string_lossy().to_string(),
            fd_node: None,
            fd_agent: Some("dead".to_string()),
            fd_updated_at: None,
        },
        process,
        chat_id: "hub-s1".to_string(),
        base_commit: String::new(),
        work_branch: String::new(),
        models: Vec::new(),
        model_option_id: None,
    }];
    let command = NodeCommand {
        id: 1,
        kind: protocol::COMMAND_SWITCH_MODEL.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-s1",
            "title": "t",
            "agent": "live",
            "fd_model": "m2"
        })
        .to_string(),
    };
    let outcome = execute_command(
        &command,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(!outcome.ok);
    assert!(
        outcome.detail.contains("cannot resume"),
        "{}",
        outcome.detail
    );
    sessions.clear();
    let missing = NodeCommand {
        id: 2,
        kind: protocol::COMMAND_SWITCH_MODEL.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-missing",
            "agent": "live",
            "fd_model": "m2"
        })
        .to_string(),
    };
    let outcome = execute_command(
        &missing,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(!outcome.ok);
    assert!(
        outcome.detail.contains("agent process is not live"),
        "{}",
        outcome.detail
    );
    let process = acp_client::AcpProcess::start(&live).unwrap();
    let mut rejected = vec![LiveSession {
        summary: SessionSummary {
            id: "agent-s1".to_string(),
            title: "t".to_string(),
            cwd: config.work_dir.join("sess").to_string_lossy().to_string(),
            fd_node: None,
            fd_agent: Some("live".to_string()),
            fd_updated_at: None,
        },
        process,
        chat_id: "hub-offered".to_string(),
        base_commit: String::new(),
        work_branch: String::new(),
        models: vec!["m1".to_string()],
        model_option_id: None,
    }];
    let not_offered = NodeCommand {
        id: 30,
        kind: protocol::COMMAND_SWITCH_MODEL.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-offered",
            "title": "t",
            "agent": "live",
            "fd_model": "m2",
            "fd_agent_session_id": "agent-s1",
            "fd_work_dir": config.work_dir.join("sess").to_string_lossy()
        })
        .to_string(),
    };
    let outcome = execute_command(
        &not_offered,
        &config,
        &client,
        &key,
        &mut rejected,
        &Default::default(),
    )
    .await;
    assert!(outcome.ok, "{}", outcome.detail);
    assert!(outcome.detail.contains("重启恢复"), "{}", outcome.detail);
    let empty_model = NodeCommand {
        id: 3,
        kind: protocol::COMMAND_SWITCH_MODEL.to_string(),
        payload: serde_json::json!({ "session_id": "hub-s1" }).to_string(),
    };
    let outcome = execute_command(
        &empty_model,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(!outcome.ok);
    assert!(
        outcome.detail.contains("requires fd_model"),
        "{}",
        outcome.detail
    );
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn switch_model_fallback_failure_keeps_unsupported_model_reason() {
    let agent = node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/set_model"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-1,\"message\":\"\"}}" ;;
    *'"session/resume"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-1,\"message\":\"cannot resume\"}}" ;;
  esac
done
"#,
    );
    let (hub, _calls) = stub_hub({
        let agent = agent.to_string_lossy().to_string();
        move |path, _body| match path {
            NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
            NODE_REGISTRY_PATH => {
                StubReply::ok(serde_json::json!([registry_entry_json("amp", &agent)]).to_string())
            }
            other => StubReply::error(404, format!("unexpected {other}")),
        }
    })
    .await;
    let config = test_config(&hub, temp_dir("switch-model-unsupported"));
    let work_dir = config.work_dir.join("sess");
    std::fs::create_dir_all(&work_dir).unwrap();
    let mut sessions = vec![LiveSession {
        summary: SessionSummary {
            id: "agent-s1".to_string(),
            title: "t".to_string(),
            cwd: work_dir.to_string_lossy().to_string(),
            fd_node: None,
            fd_agent: Some("amp".to_string()),
            fd_updated_at: None,
        },
        process: acp_client::AcpProcess::start(&agent).unwrap(),
        chat_id: "hub-s1".to_string(),
        base_commit: String::new(),
        work_branch: String::new(),
        models: Vec::new(),
        model_option_id: None,
    }];
    let command = NodeCommand {
        id: 1,
        kind: protocol::COMMAND_SWITCH_MODEL.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-s1",
            "title": "t",
            "agent": "amp",
            "fd_model": "m2",
            "fd_agent_session_id": "agent-s1",
            "fd_work_dir": work_dir.to_string_lossy()
        })
        .to_string(),
    };
    let client = reqwest::Client::new();
    let key = KeyPair::from_bytes([1u8; 32]);
    let outcome = execute_command(
        &command,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(!outcome.ok);
    assert!(
        outcome
            .detail
            .contains("session/resume failed: cannot resume"),
        "{}",
        outcome.detail
    );
    std::fs::remove_dir_all(config.base).unwrap();
}

#[tokio::test]
async fn switch_agent_command_validates_inputs_and_starts_without_a_live_session() {
    let agent = node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/new"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"new-s1\"}}" ;;
  esac
done
"#,
    );
    let broken = node_script(
        r#"#!/bin/sh
while read line; do
  __READ_ID__
  case "$line" in
    *'"initialize"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}" ;;
    *'"session/new"'*) printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-1,\"message\":\"cannot create\"}}" ;;
  esac
done
"#,
    );
    let (hub, _calls) = stub_hub({
        let agent = agent.to_string_lossy().to_string();
        let broken = broken.to_string_lossy().to_string();
        move |path, _body| match path {
            NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
            NODE_REGISTRY_PATH => StubReply::ok(
                serde_json::json!([
                    registry_entry_json("amp", &agent),
                    registry_entry_json("broken", &broken)
                ])
                .to_string(),
            ),
            other => StubReply::error(404, format!("unexpected {other}")),
        }
    })
    .await;
    let config = test_config(&hub, temp_dir("switch-agent-inputs"));
    let work_dir = config.work_dir.join("sess");
    std::fs::create_dir_all(&work_dir).unwrap();
    let client = reqwest::Client::new();
    let key = KeyPair::from_bytes([1u8; 32]);
    let mut sessions = Vec::new();
    for (id, agent_name, work, needle) in [
        (
            1,
            "",
            work_dir.to_string_lossy().to_string(),
            "requires agent",
        ),
        (2, "amp", String::new(), "requires fd_work_dir"),
    ] {
        let command = NodeCommand {
            id,
            kind: protocol::COMMAND_SWITCH_AGENT.to_string(),
            payload: serde_json::json!({
                "session_id": "hub-s1",
                "agent": agent_name,
                "fd_work_dir": work
            })
            .to_string(),
        };
        let outcome = execute_command(
            &command,
            &config,
            &client,
            &key,
            &mut sessions,
            &Default::default(),
        )
        .await;
        assert!(!outcome.ok);
        assert!(outcome.detail.contains(needle), "{}", outcome.detail);
    }
    let command = NodeCommand {
        id: 3,
        kind: protocol::COMMAND_SWITCH_AGENT.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-new",
            "title": "t",
            "agent": "amp",
            "fd_message": "",
            "fd_work_dir": work_dir.to_string_lossy()
        })
        .to_string(),
    };
    let outcome = execute_command(
        &command,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(outcome.ok, "{}", outcome.detail);
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].summary.id, "new-s1");
    sessions.clear();
    let broken = NodeCommand {
        id: 4,
        kind: protocol::COMMAND_SWITCH_AGENT.to_string(),
        payload: serde_json::json!({
            "session_id": "hub-broken",
            "title": "t",
            "agent": "broken",
            "fd_message": "",
            "fd_work_dir": work_dir.to_string_lossy()
        })
        .to_string(),
    };
    let outcome = execute_command(
        &broken,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(!outcome.ok);
    assert!(
        outcome.detail.contains("cannot create"),
        "{}",
        outcome.detail
    );
    std::fs::remove_dir_all(config.base).unwrap();
}

#[derive(Debug)]
struct LeafError;

impl std::fmt::Display for LeafError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "leaf")
    }
}

impl std::error::Error for LeafError {}

#[derive(Debug)]
struct MiddleError(LeafError);

impl std::fmt::Display for MiddleError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "middle")
    }
}

impl std::error::Error for MiddleError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

#[derive(Debug)]
struct OuterError(MiddleError);

impl std::fmt::Display for OuterError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "outer")
    }
}

impl std::error::Error for OuterError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

#[test]
fn error_chain_includes_every_cause() {
    let error = OuterError(MiddleError(LeafError));
    assert_eq!(error_chain(&error), "outer: middle: leaf");
}

#[test]
fn jittered_backoff_stays_within_twenty_percent() {
    let base = Duration::from_secs(10);
    for _ in 0..64 {
        let jittered = jittered_backoff(base);
        assert!(jittered >= Duration::from_secs(8), "{jittered:?}");
        assert!(jittered <= Duration::from_secs(12), "{jittered:?}");
    }
    assert!(jittered_backoff(Duration::from_millis(0)) >= Duration::from_millis(1));
}

#[tokio::test]
async fn heartbeat_loop_logs_recovery_after_a_failure() {
    let calls_count = Arc::new(AtomicU64::new(0));
    let handler_calls = calls_count.clone();
    let (hub, calls) = stub_hub(move |_, _body| {
        let seen = handler_calls.fetch_add(1, Ordering::SeqCst);
        if seen == 0 {
            StubReply::error(500, "hub down")
        } else {
            StubReply::ok(r#"{"ok":true,"scan_epoch":0,"hub_version":""}"#)
        }
    })
    .await;
    let (scan, _scan_receiver) = tokio::sync::mpsc::channel(1);
    let task = tokio::spawn(run_heartbeat_loop(
        reqwest::Client::new(),
        hub,
        HeartbeatRequest {
            node_name: "n".to_string(),
            last_scan_epoch: 0,
            tags: Vec::new(),
            ..Default::default()
        },
        KeyPair::from_bytes([1u8; 32]),
        scan,
        scan_done(),
        Duration::from_millis(10),
        temp_dir("heartbeat-logs"),
    ));
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while calls.lock().unwrap().len() < 2 && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(
        calls.lock().unwrap().len() >= 2,
        "the heartbeat did not recover after a hub error"
    );
    assert!(!task.is_finished(), "recovery ended the heartbeat loop");
    task.abort();
}

#[test]
fn scan_dirs_include_user_tool_locations() {
    let home = std::env::temp_dir().join(format!("foundry-scan-home-{}", std::process::id()));
    let mise_bin = home.join(".local/share/mise/installs/opencode/1.0/bin");
    let npm_bin = home.join(".npm-global/bin");
    std::fs::create_dir_all(&mise_bin).unwrap();
    std::fs::create_dir_all(&npm_bin).unwrap();
    std::fs::write(mise_bin.join("opencode"), b"").unwrap();
    std::fs::write(npm_bin.join("amp-acp"), b"").unwrap();
    let path = std::ffi::OsString::from("/usr/bin");
    let dirs = scan_dirs(Some(&path), Some(&home));
    assert!(dirs.contains(&std::path::PathBuf::from("/usr/bin")));
    assert!(dirs.contains(&npm_bin));
    assert_eq!(
        find_in_scan_dirs("amp-acp", &dirs),
        Some(npm_bin.join("amp-acp"))
    );
    assert_eq!(
        find_in_scan_dirs("opencode", &dirs),
        Some(mise_bin.join("opencode"))
    );
    assert!(find_in_scan_dirs("absent", &dirs).is_none());
    // Missing roots and duplicate entries must not break discovery.
    let empty = home.join("missing-home");
    let dirs = scan_dirs(None, Some(&empty));
    assert!(!dirs.is_empty());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn scan_dirs_handle_nested_and_direct_layouts() {
    let home = std::env::temp_dir().join(format!("foundry-scan-layout-{}", std::process::id()));
    let nvm_bin = home.join(".nvm/versions/node/22.0.0/bin");
    let direct_bin = home.join(".local/share/mise/installs/direct/bin");
    let loose_file = home.join(".local/share/mise/installs/loose-file");
    let empty_base = home.join(".local/share/mise/installs/empty-base");
    let nested_without_bin = home.join(".local/share/mise/installs/plugin/no-bin");
    std::fs::create_dir_all(&nvm_bin).unwrap();
    std::fs::create_dir_all(&direct_bin).unwrap();
    std::fs::create_dir_all(&empty_base).unwrap();
    std::fs::create_dir_all(&nested_without_bin).unwrap();
    std::fs::write(&loose_file, b"").unwrap();
    std::fs::write(nvm_bin.join("nvm-agent"), b"").unwrap();
    std::fs::write(direct_bin.join("direct-agent"), b"").unwrap();
    let dirs = scan_dirs(None, Some(&home));
    assert_eq!(
        find_in_scan_dirs("nvm-agent", &dirs),
        Some(nvm_bin.join("nvm-agent"))
    );
    assert_eq!(
        find_in_scan_dirs("direct-agent", &dirs),
        Some(direct_bin.join("direct-agent"))
    );
    assert!(find_in_scan_dirs("no-bin-agent", &dirs).is_none());
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn prompt_content_blocks_save_files_and_describe_images_and_resources() {
    let root = temp_dir("prompt-content-blocks");
    let image_data = base64::engine::general_purpose::STANDARD.encode(b"image-bytes");
    let text_data = base64::engine::general_purpose::STANDARD.encode(b"hello");
    let attachments = vec![
        protocol::SessionAttachmentPayload {
            id: "img/1".to_string(),
            name: "photo.png".to_string(),
            mime: "image/png".to_string(),
            size: 11,
            data_base64: image_data.clone(),
        },
        protocol::SessionAttachmentPayload {
            id: "txt-1".to_string(),
            name: "note.txt".to_string(),
            mime: "text/plain".to_string(),
            size: 5,
            data_base64: text_data.clone(),
        },
    ];
    let blocks = prompt_content_blocks(&root, "请看附件", &attachments).unwrap();
    assert_eq!(blocks[0]["type"], "text");
    assert_eq!(blocks[1]["type"], "image");
    assert_eq!(blocks[1]["data"], image_data);
    assert_eq!(blocks[2]["type"], "resource_link");
    assert_eq!(blocks[2]["name"], "note.txt");
    assert_eq!(blocks[2]["size"], 5);
    assert!(blocks[2]["uri"].as_str().unwrap().starts_with("file://"));
    assert!(root.join(".foundry/attachments/img_1/photo.png").is_file());
    assert!(root.join(".foundry/attachments/txt-1/note.txt").is_file());
    assert!(prompt_content_blocks(&root, "", &[]).unwrap().is_empty());

    assert!(attachment_file_name("..").is_err());
    assert!(attachment_file_name("").is_err());
    assert!(attachment_file_name("bad\nname").is_err());
    assert_eq!(
        attachment_file_name("C:\\tmp\\report.txt").unwrap(),
        "report.txt"
    );
    assert_eq!(attachment_dir_name(""), "attachment");
    assert_eq!(attachment_dir_name("a/b"), "a_b");
    assert!(file_uri(Path::new("relative/attachment.txt")).is_err());
    assert!(file_uri(&root.join("absolute.txt"))
        .unwrap()
        .starts_with("file://"));

    let bad_base64 = protocol::SessionAttachmentPayload {
        id: "bad".to_string(),
        name: "bad.txt".to_string(),
        mime: "text/plain".to_string(),
        size: 1,
        data_base64: "not base64!!".to_string(),
    };
    assert!(prompt_content_blocks(&root, "", &[bad_base64]).is_err());
    let bad_name = protocol::SessionAttachmentPayload {
        id: "bad".to_string(),
        name: "..".to_string(),
        mime: "text/plain".to_string(),
        size: 1,
        data_base64: text_data.clone(),
    };
    assert!(prompt_content_blocks(&root, "", &[bad_name]).is_err());

    let blocked = root.join("blocked");
    std::fs::create_dir_all(&blocked).unwrap();
    std::fs::write(blocked.join(".foundry"), b"file").unwrap();
    assert!(prompt_content_blocks(&blocked, "", &[attachments[1].clone()]).is_err());

    let taken_root = root.join("taken");
    std::fs::create_dir_all(taken_root.join(".foundry/attachments/taken")).unwrap();
    std::fs::create_dir_all(taken_root.join(".foundry/attachments/taken/note.txt")).unwrap();
    let taken = protocol::SessionAttachmentPayload {
        id: "taken".to_string(),
        name: "note.txt".to_string(),
        mime: "text/plain".to_string(),
        size: 5,
        data_base64: text_data,
    };
    assert!(prompt_content_blocks(&taken_root, "", &[taken]).is_err());
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn session_command_accepts_attachments_and_sends_acp_content_blocks() {
    let prompt_dir = temp_dir("attachment-prompt-log");
    let prompt_log = prompt_dir.join("prompt.json");
    let prompt_file = serde_json::to_string(&prompt_log.to_string_lossy().as_ref()).unwrap();
    let agent = node_script(&format!(
        r#"#!/usr/bin/env python3
import json, sys
for line in sys.stdin:
    msg = json.loads(line)
    method = msg.get('method')
    if method == 'initialize':
        print(json.dumps({{'jsonrpc':'2.0','id':msg['id'],'result':{{'protocolVersion':1}}}}), flush=True)
    elif method == 'session/new':
        print(json.dumps({{'jsonrpc':'2.0','id':msg['id'],'result':{{'sessionId':'new-s1'}}}}), flush=True)
    elif method == 'session/prompt':
        with open({prompt_file}, 'w') as handle:
            json.dump(msg['params']['prompt'], handle)
        print(json.dumps({{'jsonrpc':'2.0','id':msg['id'],'result':{{'stopReason':'end_turn'}}}}), flush=True)
"#
    ));
    let agent_path = agent.to_string_lossy().to_string();
    let (hub, _calls) = stub_hub(move |path, _body| match path {
        NODE_REGISTRY_BINS_PATH => StubReply::ok("[]"),
        NODE_REGISTRY_PATH => StubReply::ok(
            serde_json::json!([registry_entry_json("agent", &agent_path)]).to_string(),
        ),
        NODE_EVENTS_PATH => StubReply::ok("{}"),
        other => StubReply::error(404, format!("unexpected {other}")),
    })
    .await;
    let config = test_config(&hub, temp_dir("attachment-session"));
    let client = reqwest::Client::new();
    let mut sessions = Vec::new();
    let image = base64::engine::general_purpose::STANDARD.encode(b"img");
    let note = base64::engine::general_purpose::STANDARD.encode(b"note");
    let start = NodeCommand {
        id: 1,
        kind: "start_session".to_string(),
        payload: serde_json::json!({
            "session_id": "hub-attach",
            "title": "t",
            "agent": "agent",
            "fd_message": "看附件",
            "fd_attachments": [
                {"id": "i1", "name": "photo.png", "mime": "image/png", "size": 3, "data_base64": image},
                {"id": "t1", "name": "note.txt", "mime": "text/plain", "size": 4, "data_base64": note}
            ]
        })
        .to_string(),
    };
    let key = KeyPair::from_bytes([1u8; 32]);
    let outcome = execute_command(
        &start,
        &config,
        &client,
        &key,
        &mut sessions,
        &Default::default(),
    )
    .await;
    assert!(outcome.ok, "{}", outcome.detail);
    let blocks: Vec<serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(&prompt_log).unwrap()).unwrap();
    assert_eq!(blocks[0]["type"], "text");
    assert_eq!(blocks[1]["type"], "image");
    assert_eq!(blocks[1]["mimeType"], "image/png");
    assert_eq!(blocks[2]["type"], "resource_link");
    assert_eq!(blocks[2]["name"], "note.txt");
    let work_dir = PathBuf::from(outcome.fd_work_dir.unwrap());
    assert!(work_dir.join(".foundry/attachments/i1/photo.png").is_file());
    assert!(work_dir.join(".foundry/attachments/t1/note.txt").is_file());
    std::fs::remove_dir_all(config.base).unwrap();
    std::fs::remove_dir_all(prompt_dir).unwrap();
}
