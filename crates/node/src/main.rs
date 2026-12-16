//! `fdnode` node process entry point.

use futures_util::SinkExt;
use identity::KeyPair;
use node::{build_hello, hub_url_from, normalize_hub_ws_url, wait_for_hello_ack, NodeError};
use protocol::Command;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

#[cfg(not(test))]
use node::update;
#[cfg(not(test))]
use node::{
    connect, hub_config_path, load_hub_config, perform_join, run_node_session, save_hub_config,
    HubConfig,
};
#[cfg(not(test))]
use protocol::UpdatePhase;

fn current_exe_path() -> Result<PathBuf, NodeError> {
    std::env::current_exe()
        .map_err(|error| NodeError::Update(format!("cannot locate current executable: {error}")))
}

#[cfg(test)]
use node::{connect, load_hub_config, perform_join, run_node_session, save_hub_config, HubConfig};

#[cfg(test)]
use futures_util::StreamExt;

#[cfg(not(test))]
fn key_path() -> PathBuf {
    std::env::var_os("FDNODE_KEY")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var_os("HOME").map(PathBuf::from);
            home.unwrap_or_else(std::env::temp_dir)
                .join(".fdnode")
                .join("device.key")
        })
}

fn join_failure_hint(error: &NodeError) -> String {
    let message = error.to_string();
    let lower = message.to_ascii_lowercase();
    let next = if lower.contains("token") || lower.contains("used") {
        "请在页面重新生成 join token 并重试"
    } else if lower.contains("connect") || lower.contains("closed") {
        "请确认 Hub 已启动，且 --hub 地址正确"
    } else if lower.contains("config") || lower.contains("key") || lower.contains("permission") {
        "请检查设备密钥与 hub.json 所在目录的读写权限"
    } else {
        "请检查 Hub 日志后重试"
    };
    format!("join 失败：{message}。下一步：{next}")
}

/// Capabilities advertised by every fdnode process, from the protocol-level
/// wire tokens so the node and Hub gates cannot drift apart.
fn node_capabilities() -> Vec<String> {
    vec![
        protocol::CAPABILITY_ACP.to_owned(),
        protocol::CAPABILITY_UPDATE.to_owned(),
        protocol::CAPABILITY_TASK.to_owned(),
    ]
}

fn parse_join_args<I>(args: &mut I) -> Result<(String, String), String>
where
    I: Iterator<Item = String>,
{
    let mut hub = None;
    let mut token = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--hub" => hub = Some(args.next().ok_or("--hub 缺少 WebSocket 地址".to_owned())?),
            "--token" => token = Some(args.next().ok_or("--token 缺少 join token".to_owned())?),
            other => return Err(format!("未知的 join 参数：{other}")),
        }
    }
    let hub = hub.ok_or_else(|| "缺少 --hub <ws-url>".to_owned())?;
    let token = token.ok_or_else(|| "缺少 --token <t>".to_owned())?;
    Ok((hub, token))
}

async fn send_hello_and_wait_ack<S>(
    stream: &mut tokio_tungstenite::WebSocketStream<S>,
    key_pair: &KeyPair,
    capabilities: &[String],
) -> Result<(), NodeError>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let packet = build_hello(key_pair, capabilities.to_vec())?;
    let hello_frame = protocol::encode(&Command::Hello(packet))?;
    stream
        .send(Message::Text(hello_frame.into()))
        .await
        .map_err(|error| NodeError::Transport(format!("hello send failed: {error}")))?;
    wait_for_hello_ack(stream, Duration::from_secs(5)).await
}

async fn run_key_join(
    key_pair: &KeyPair,
    path: &Path,
    hub: &str,
    token: &str,
) -> Result<(), NodeError> {
    let capabilities = node_capabilities();
    let hub_ws = normalize_hub_ws_url(hub)?;
    eprintln!("fdnode: 正在连接 Hub {hub_ws}");
    let mut stream = connect(&hub_ws).await?;
    eprintln!("fdnode: Hub 已连接，正在发送 join 请求");
    perform_join(&mut stream, token, Duration::from_secs(5)).await?;
    eprintln!("fdnode: join 已确认，正在完成设备握手");
    send_hello_and_wait_ack(&mut stream, key_pair, &capabilities).await?;
    save_hub_config(
        path,
        &HubConfig {
            hub_url: hub_ws.clone(),
        },
    )?;
    eprintln!(
        "fdnode: 接入成功，设备 ID {}",
        identity::node_id(&key_pair.public_key())
    );
    Ok(())
}

#[cfg(test)]
async fn run_default_session_with<F>(
    key_pair: &KeyPair,
    path: &Path,
    get_bind: F,
) -> Result<(), NodeError>
where
    F: Fn(&str) -> Result<String, std::env::VarError>,
{
    let url = match load_hub_config(path)? {
        Some(config) if !config.hub_url.trim().is_empty() => config.hub_url,
        _ => hub_url_from(get_bind)?,
    };
    let capabilities = node_capabilities();
    let current_exe = current_exe_path()?;
    let mut stream = connect(&url).await?;
    send_hello_and_wait_ack(&mut stream, key_pair, &capabilities).await?;
    run_node_session(
        &mut stream,
        key_pair,
        &capabilities,
        Duration::from_secs(protocol::HEARTBEAT_INTERVAL_SECS),
        &current_exe,
        &url,
    )
    .await
}

#[cfg(test)]
async fn run_default_session(key_pair: &KeyPair, path: &Path) -> Result<(), NodeError> {
    run_default_session_with(key_pair, path, |name| std::env::var(name)).await
}

/// Worker path: connect, prove health, publish the local commit signal and
/// stay in the normal session loop until Hub closure or an update handoff.
#[cfg(not(test))]
async fn run_worker_session(key_pair: &KeyPair, path: &Path) -> Result<(), NodeError> {
    let url = match load_hub_config(path)? {
        Some(config) if !config.hub_url.trim().is_empty() => config.hub_url,
        _ => hub_url_from(|name| std::env::var(name))?,
    };
    let capabilities = node_capabilities();
    let current_exe = current_exe_path()?;
    let mut stream = connect(&url).await?;
    send_hello_and_wait_ack(&mut stream, key_pair, &capabilities).await?;

    // The supervisor starts a new worker only after replacing the binary.
    // A successful hello is the local health signal; the WS frame is the
    // Hub-facing projection of the same event.
    let state_file = update::state_path(&current_exe);
    if update::should_commit_state(&state_file)? {
        update::commit_state(&state_file)?;
        let status = protocol::encode(&Command::UpdateStatus {
            node_id: identity::node_id(&key_pair.public_key()),
            phase: UpdatePhase::Committed.as_str().to_owned(),
            error: None,
        })?;
        stream
            .send(Message::Text(status.into()))
            .await
            .map_err(|error| NodeError::Transport(format!("update status send failed: {error}")))?;
    }

    run_node_session(
        &mut stream,
        key_pair,
        &capabilities,
        Duration::from_secs(protocol::HEARTBEAT_INTERVAL_SECS),
        &current_exe,
        &url,
    )
    .await
}

#[cfg(not(test))]
fn worker_mode() -> bool {
    matches!(std::env::var("FDNODE_WORKER"), Ok(value) if value == "1")
}

/// What the binary should do for a given first CLI argument.
#[derive(Debug, PartialEq, Eq)]
enum EntryMode {
    Join,
    Run,
    Unknown(String),
}

fn entry_mode(first: Option<&str>) -> EntryMode {
    match first {
        Some("join") => EntryMode::Join,
        None => EntryMode::Run,
        Some(other) => EntryMode::Unknown(other.to_owned()),
    }
}

fn unknown_entry_message(command: &str) -> String {
    format!("未知命令：{command}。下一步：扫描请在页面上操作，如需接入设备请运行 fdnode join")
}

#[cfg(not(test))]
fn spawn_worker(exe: &Path, key_path: &Path) -> Result<std::process::Child, NodeError> {
    std::process::Command::new(exe)
        .env("FDNODE_WORKER", "1")
        .env("FDNODE_KEY", key_path)
        .spawn()
        .map_err(|error| {
            NodeError::Update(format!("cannot spawn worker {}: {error}", exe.display()))
        })
}

#[cfg(not(test))]
fn worker_exit_code(child: &mut std::process::Child) -> Result<i32, NodeError> {
    let status = child
        .wait()
        .map_err(|error| NodeError::Update(format!("cannot wait for worker: {error}")))?;
    status
        .code()
        .ok_or_else(|| NodeError::Update(format!("worker terminated without exit code: {status}")))
}

#[cfg(not(test))]
fn stop_worker(child: &mut std::process::Child) {
    if let Err(error) = child.kill() {
        eprintln!("fdnode: 无法终止待回滚 worker：{error}。下一步：手动检查 fdnode 进程");
    }
    if let Err(error) = child.wait() {
        eprintln!("fdnode: 无法回收待回滚 worker：{error}。下一步：手动检查 fdnode 进程");
    }
}

#[cfg(not(test))]
fn run_supervisor(path: &Path) -> Result<(), NodeError> {
    let exe = current_exe_path()?;
    let state_file = update::state_path(&exe);
    let mut active = Some(spawn_worker(&exe, path)?);
    let mut consecutive = 0u32;
    loop {
        let mut worker = active.take().ok_or_else(|| {
            NodeError::Update("supervisor lost its worker before wait".to_owned())
        })?;
        let code = worker_exit_code(&mut worker)?;
        match update::supervisor_action(code) {
            update::SupervisorAction::Propagate(code) => {
                eprintln!("fdnode: worker 退出码 {code}，交由服务管理器重启");
                std::process::exit(code);
            }
            update::SupervisorAction::ApplyUpdate => {
                let state = update::read_state(&state_file)?;
                let backup = update::replace_and_stage(&exe, &state)?;
                let mut new_worker = match spawn_worker(&exe, path) {
                    Ok(worker) => worker,
                    Err(spawn_error) => {
                        // The binary is already replaced: restore it before
                        // giving up, and bring the old worker back on retry so
                        // the device never sits without a worker.
                        update::begin_rollback(&state_file)?;
                        update::rollback(&exe, &backup, &state_file)?;
                        let (next_consecutive, rollback_outcome) = update::next_rollback_decision(
                            consecutive,
                            update::UPDATE_MAX_CONSECUTIVE_FAILURES,
                        );
                        consecutive = next_consecutive;
                        match rollback_outcome {
                            update::RollbackOutcome::RetryWithOldWorker => {
                                active = Some(spawn_worker(&exe, path).map_err(|error| {
                                    NodeError::Update(format!(
                                        "cannot restart old worker after update spawn failure ({spawn_error}): {error}"
                                    ))
                                })?);
                                continue;
                            }
                            update::RollbackOutcome::Fail => {
                                update::mark_failed(&state_file)?;
                                return Err(NodeError::Update(format!(
                                    "cannot start updated worker after {consecutive} consecutive failures; rolled back: {spawn_error}"
                                )));
                            }
                        }
                    }
                };
                let mut attempt = 0u32;
                let committed = loop {
                    let phase = update::read_state(&state_file)?.phase.as_str();
                    match update::health_outcome(phase, attempt, update::HEALTH_MAX_ATTEMPTS) {
                        update::HealthOutcome::Committed => break true,
                        update::HealthOutcome::Retry => {
                            std::thread::sleep(update::HEALTH_POLL_INTERVAL);
                            attempt += 1;
                        }
                        update::HealthOutcome::Failed => break false,
                    }
                };
                if committed {
                    active = Some(new_worker);
                    consecutive = 0;
                    continue;
                }
                stop_worker(&mut new_worker);
                update::begin_rollback(&state_file)?;
                update::rollback(&exe, &backup, &state_file)?;
                let (next_consecutive, rollback_outcome) = update::next_rollback_decision(
                    consecutive,
                    update::UPDATE_MAX_CONSECUTIVE_FAILURES,
                );
                consecutive = next_consecutive;
                match rollback_outcome {
                    update::RollbackOutcome::RetryWithOldWorker => {
                        active = Some(spawn_worker(&exe, path)?);
                        continue;
                    }
                    update::RollbackOutcome::Fail => {
                        update::mark_failed(&state_file)?;
                        return Err(NodeError::Update(format!(
                            "update health check failed after {consecutive} consecutive failures; rolled back"
                        )));
                    }
                }
            }
        }
    }
}

#[cfg(not(test))]
fn report_supervisor_error(error: &NodeError) {
    eprintln!("fdnode: {error}。下一步：检查 Hub 可达性与 update-state.json");
}

/// The only place that turns the worker's staged-update signal into a process
/// exit code. All decision logic lives in already-tested `node::update`.
#[cfg(not(test))]
fn exit_for_worker_result(result: Result<(), NodeError>) -> std::process::ExitCode {
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) if update::is_update_handoff(&error) => {
            std::process::ExitCode::from(protocol::NODE_UPDATE_EXIT_CODE as u8)
        }
        Err(error) => {
            eprintln!("fdnode: 连接 Hub 失败：{error}。下一步：运行 fdnode join 重新接入");
            std::process::ExitCode::FAILURE
        }
    }
}

/// Binary entry point. All logic under test lives in the `node` library crate;
/// this wiring is compiled and type-checked by `cargo check --all-targets`.
#[cfg(not(test))]
fn main() -> std::process::ExitCode {
    let path = key_path();
    let key_pair = match KeyPair::load_or_generate(&path) {
        Ok(key_pair) => key_pair,
        Err(error) => {
            eprintln!(
                "fdnode: 设备密钥加载失败：{error}。下一步：检查 {} 的读写权限",
                hub_config_path(&path).display()
            );
            return std::process::ExitCode::FAILURE;
        }
    };

    let mut args = std::env::args().skip(1);
    let first = args.next();
    match entry_mode(first.as_deref()) {
        EntryMode::Unknown(command) => {
            eprintln!("fdnode: {}", unknown_entry_message(&command));
            std::process::ExitCode::FAILURE
        }
        EntryMode::Join => {
            let (hub, token) = match parse_join_args(&mut args) {
                Ok(args) => args,
                Err(error) => {
                    eprintln!("fdnode: {error}。用法：fdnode join --hub <ws-url> --token <t>");
                    return std::process::ExitCode::FAILURE;
                }
            };
            match tokio::runtime::Runtime::new() {
                Ok(runtime) => match runtime.block_on(run_key_join(&key_pair, &path, &hub, &token))
                {
                    Ok(()) => std::process::ExitCode::SUCCESS,
                    Err(error) => {
                        eprintln!("fdnode: {}", join_failure_hint(&error));
                        std::process::ExitCode::FAILURE
                    }
                },
                Err(error) => {
                    eprintln!("fdnode: 无法启动运行时：{error}。下一步：重试 join 命令");
                    std::process::ExitCode::FAILURE
                }
            }
        }
        EntryMode::Run => {
            if worker_mode() {
                match tokio::runtime::Runtime::new() {
                    Ok(runtime) => exit_for_worker_result(
                        runtime.block_on(run_worker_session(&key_pair, &path)),
                    ),
                    Err(error) => {
                        eprintln!("fdnode: 无法启动运行时：{error}。下一步：重试启动");
                        std::process::ExitCode::FAILURE
                    }
                }
            } else {
                match run_supervisor(&path) {
                    Ok(()) => std::process::ExitCode::SUCCESS,
                    Err(error) => {
                        report_supervisor_error(&error);
                        std::process::ExitCode::FAILURE
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{HelloAck, JoinAckPacket};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use tokio::net::TcpListener;
    use tokio_tungstenite::accept_async;

    static NEXT_TMP: AtomicU64 = AtomicU64::new(0);

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "fdnode-handshake-{}-{}",
                std::process::id(),
                NEXT_TMP.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).expect("create test dir");
            Self { path }
        }

        fn key_path(&self) -> PathBuf {
            self.path.join("device.key")
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _removed = std::fs::remove_dir_all(&self.path);
        }
    }

    async fn listener_url(listener: &TcpListener) -> String {
        let addr = listener.local_addr().expect("listener address");
        format!("ws://{addr}")
    }

    fn decode_command(text: &str) -> Command {
        protocol::decode(text).expect("decode command")
    }

    fn decode_hello_packet(text: &str) -> protocol::HelloPacket {
        match decode_command(text) {
            Command::Hello(packet) => packet,
            other => panic!("expected hello command, got {other:?}"),
        }
    }

    async fn next_text<S>(stream: &mut tokio_tungstenite::WebSocketStream<S>) -> String
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    {
        stream
            .next()
            .await
            .expect("frame")
            .expect("valid frame")
            .into_text()
            .expect("text frame")
            .to_string()
    }

    async fn fake_hub_join(listener: TcpListener) -> (String, String) {
        let (tcp, _) = listener.accept().await.expect("accept node connection");
        let mut stream = accept_async(tcp).await.expect("accept websocket");
        let join = next_text(&mut stream).await;
        assert!(matches!(decode_command(&join), Command::Join(_)));
        let ack = protocol::encode(&Command::JoinAck(JoinAckPacket {
            ok: true,
            error: None,
        }))
        .expect("encode join ack");
        stream
            .send(Message::Text(ack.into()))
            .await
            .expect("send join ack");
        let hello = next_text(&mut stream).await;
        let hello_ack = protocol::encode(&HelloAck { ok: true }).expect("encode hello ack");
        stream
            .send(Message::Text(hello_ack.into()))
            .await
            .expect("send hello ack");
        (join, hello)
    }

    async fn fake_hub_default(listener: TcpListener) -> String {
        let (tcp, _) = listener.accept().await.expect("accept node connection");
        let mut stream = accept_async(tcp).await.expect("accept websocket");
        let hello = next_text(&mut stream).await;
        let hello_ack = protocol::encode(&HelloAck { ok: true }).expect("encode hello ack");
        stream
            .send(Message::Text(hello_ack.into()))
            .await
            .expect("send hello ack");
        drop(stream);
        hello
    }

    #[tokio::test]
    async fn run_key_join_reaches_handshake_after_join() {
        let tmp = TestDir::new();
        let key_pair = KeyPair::generate();
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind websocket listener");
        let url = listener_url(&listener).await;
        let hub = tokio::spawn(fake_hub_join(listener));
        let token = "join-token";
        let page_url = url.strip_suffix("/ws").unwrap_or(&url).to_owned();

        run_key_join(&key_pair, &tmp.key_path(), &page_url, token)
            .await
            .expect("join and hello complete");

        let (join, hello) = hub.await.expect("fake hub task");
        assert_eq!(
            decode_command(&join),
            Command::Join(protocol::JoinRequest {
                token: token.to_owned()
            })
        );
        let packet = decode_hello_packet(&hello);
        assert_eq!(packet.hello.capabilities, node_capabilities());
        assert_eq!(
            load_hub_config(&tmp.key_path()).expect("saved config"),
            Some(HubConfig {
                hub_url: format!("{url}/ws")
            })
        );
    }

    #[test]
    fn current_exe_path_returns_the_runtime_executable() {
        let from_helper = current_exe_path().expect("locate current executable");
        let direct = std::env::current_exe().expect("runtime executable");
        assert_eq!(from_helper, direct);
    }

    #[tokio::test]
    async fn run_default_session_reaches_handshake_from_hub_config() {
        let tmp = TestDir::new();
        let key_pair = KeyPair::generate();
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind websocket listener");
        let url = listener_url(&listener).await;
        save_hub_config(
            &tmp.key_path(),
            &HubConfig {
                hub_url: url.clone(),
            },
        )
        .expect("write hub config");
        let hub = tokio::spawn(fake_hub_default(listener));

        let result = tokio::time::timeout(
            Duration::from_secs(5),
            run_default_session(&key_pair, &tmp.key_path()),
        )
        .await
        .expect("session must stop after hub closes");

        assert!(result.is_err(), "closed hub must end the session");
        let hello = hub.await.expect("fake hub task");
        let packet = decode_hello_packet(&hello);
        assert_eq!(packet.hello.capabilities, node_capabilities());
    }

    #[tokio::test]
    async fn run_default_session_uses_env_fallback_when_config_missing() {
        let tmp = TestDir::new();
        let key_pair = KeyPair::generate();
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind websocket listener");
        let url = listener_url(&listener).await;
        let hub = tokio::spawn(fake_hub_default(listener));

        let result = tokio::time::timeout(Duration::from_secs(5), async {
            run_default_session_with(&key_pair, &tmp.key_path(), |name| {
                assert_eq!(name, "FDHUB_BIND");
                Ok(url.trim_start_matches("ws://").to_owned())
            })
            .await
        })
        .await
        .expect("session must stop after hub closes");

        assert!(result.is_err(), "closed hub must end the session");
        let hello = hub.await.expect("fake hub task");
        let packet = decode_hello_packet(&hello);
        assert_eq!(packet.hello.capabilities, node_capabilities());
    }

    #[test]
    fn node_capabilities_uses_protocol_wire_tokens() {
        assert_eq!(
            node_capabilities(),
            vec!["acp".to_owned(), "update".to_owned(), "task".to_owned()]
        );
        assert_eq!(protocol::CAPABILITY_ACP, "acp");
        assert_eq!(protocol::CAPABILITY_UPDATE, "update");
        assert_eq!(protocol::CAPABILITY_TASK, "task");
    }

    #[test]
    fn normalize_hub_ws_url_accepts_page_origins_and_adds_ws_path() {
        assert_eq!(
            normalize_hub_ws_url("http://43.143.25.7:3002").expect("http origin"),
            "ws://43.143.25.7:3002/ws"
        );
        assert_eq!(
            normalize_hub_ws_url("https://hub.example:8443/").expect("https origin"),
            "wss://hub.example:8443/ws"
        );
        assert_eq!(
            normalize_hub_ws_url("ws://hub.example:8080/ws").expect("ws url"),
            "ws://hub.example:8080/ws"
        );
        assert_eq!(
            normalize_hub_ws_url(" wss://hub.example/ws ").expect("trimmed wss url"),
            "wss://hub.example/ws"
        );
        assert!(normalize_hub_ws_url("").is_err());
        assert!(normalize_hub_ws_url("ftp://hub.example").is_err());
    }

    #[test]
    fn parse_join_args_accepts_hub_and_token() {
        let args = ["--hub", "ws://127.0.0.1:8080", "--token", "t-1"];
        let parsed = parse_join_args(&mut args.into_iter().map(str::to_owned)).expect("valid args");
        assert_eq!(parsed.0, "ws://127.0.0.1:8080");
        assert_eq!(parsed.1, "t-1");
    }

    #[test]
    fn entry_mode_maps_no_arg_and_join() {
        assert_eq!(entry_mode(None), EntryMode::Run);
        assert_eq!(entry_mode(Some("join")), EntryMode::Join);
    }

    #[test]
    fn entry_mode_rejects_removed_scan_and_unknown_commands() {
        assert_eq!(
            entry_mode(Some("scan")),
            EntryMode::Unknown("scan".to_owned())
        );
        assert_eq!(
            entry_mode(Some("bogus")),
            EntryMode::Unknown("bogus".to_owned())
        );
        assert_eq!(
            unknown_entry_message("scan"),
            "未知命令：scan。下一步：扫描请在页面上操作，如需接入设备请运行 fdnode join"
        );
    }

    #[test]
    fn parse_join_args_reports_missing_values_and_unknown_flags() {
        assert_eq!(
            parse_join_args(&mut ["--hub"].into_iter().map(str::to_owned)).unwrap_err(),
            "--hub 缺少 WebSocket 地址"
        );
        assert_eq!(
            parse_join_args(&mut ["--token"].into_iter().map(str::to_owned)).unwrap_err(),
            "--token 缺少 join token"
        );
        assert_eq!(
            parse_join_args(&mut ["--bogus"].into_iter().map(str::to_owned)).unwrap_err(),
            "未知的 join 参数：--bogus"
        );
        assert_eq!(
            parse_join_args(&mut ["--token", "t-1"].into_iter().map(str::to_owned)).unwrap_err(),
            "缺少 --hub <ws-url>"
        );
        assert_eq!(
            parse_join_args(
                &mut ["--hub", "ws://127.0.0.1:8080"]
                    .into_iter()
                    .map(str::to_owned)
            )
            .unwrap_err(),
            "缺少 --token <t>"
        );
    }

    #[test]
    fn join_failure_hint_guides_each_error_class() {
        assert_eq!(
            join_failure_hint(&NodeError::Transport("token already used".to_owned())),
            "join 失败：token already used。下一步：请在页面重新生成 join token 并重试"
        );
        assert_eq!(
            join_failure_hint(&NodeError::Transport("connect closed".to_owned())),
            "join 失败：connect closed。下一步：请确认 Hub 已启动，且 --hub 地址正确"
        );
        assert_eq!(
            join_failure_hint(&NodeError::Identity("key permission denied".to_owned())),
            "join 失败：key permission denied。下一步：请检查设备密钥与 hub.json 所在目录的读写权限"
        );
        assert_eq!(
            join_failure_hint(&NodeError::Protocol("unexpected frame".to_owned())),
            "join 失败：unexpected frame。下一步：请检查 Hub 日志后重试"
        );
    }

    #[test]
    #[should_panic(expected = "expected hello command")]
    fn decode_hello_packet_rejects_non_hello_command() {
        let join = protocol::encode(&Command::Join(protocol::JoinRequest {
            token: "not-a-hello".to_owned(),
        }))
        .expect("encode join command");
        decode_hello_packet(&join);
    }

    #[tokio::test]
    async fn both_paths_share_hello_ack_error_text() {
        let key_pair = KeyPair::generate();
        let capabilities = vec!["acp".to_owned()];
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind websocket listener");
        let url = listener_url(&listener).await;
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.expect("accept node connection");
            let mut stream = accept_async(tcp).await.expect("accept websocket");
            let _hello = next_text(&mut stream).await;
            stream
                .send(Message::Close(None))
                .await
                .expect("send close frame");
        });

        let mut stream = connect(&url).await.expect("connect");
        let error = send_hello_and_wait_ack(&mut stream, &key_pair, &capabilities)
            .await
            .expect_err("closed hub must reject hello");
        server.await.expect("fake hub task");

        let expected = wait_for_hello_error_text();
        assert_eq!(error.to_string(), expected);
    }

    fn wait_for_hello_error_text() -> String {
        "hub closed before hello ack".to_owned()
    }
}
