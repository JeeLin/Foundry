//! `fdcli` node process entry point.

#[cfg(not(test))]
use futures_util::SinkExt;
#[cfg(not(test))]
use identity::KeyPair;
#[cfg(not(test))]
use node::{
    build_hello, connect, hub_config_path, hub_url_from, load_hub_config, perform_join,
    run_node_session, save_hub_config, scan_agents, wait_for_hello_ack, HubConfig, NodeError,
};
#[cfg(not(test))]
use protocol::{Command, ScanAgentsRequest};
#[cfg(not(test))]
use std::path::{Path, PathBuf};
#[cfg(not(test))]
use std::time::Duration;
#[cfg(not(test))]
use tokio_tungstenite::tungstenite::Message;

#[cfg(not(test))]
fn key_path() -> PathBuf {
    std::env::var_os("FDCLI_KEY")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var_os("HOME").map(PathBuf::from);
            home.unwrap_or_else(std::env::temp_dir)
                .join(".fdcli")
                .join("device.key")
        })
}

#[cfg(not(test))]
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

#[cfg(not(test))]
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

#[cfg(not(test))]
async fn run_key_join(
    key_pair: &KeyPair,
    path: &Path,
    hub: &str,
    token: &str,
) -> Result<(), NodeError> {
    let capabilities = vec!["acp".to_owned()];
    let packet = build_hello(key_pair, capabilities.clone())?;
    let mut stream = connect(hub).await?;
    perform_join(&mut stream, token, Duration::from_secs(5)).await?;
    let hello_frame = protocol::encode(&Command::Hello(packet))?;
    stream
        .send(Message::Text(hello_frame.into()))
        .await
        .map_err(|error| NodeError::Transport(format!("hello send failed: {error}")))?;
    wait_for_hello_ack(&mut stream, Duration::from_secs(5)).await?;
    save_hub_config(
        path,
        &HubConfig {
            hub_url: hub.to_owned(),
        },
    )
}

#[cfg(not(test))]
async fn run_default_session(key_pair: &KeyPair, path: &Path) -> Result<(), NodeError> {
    let url = match load_hub_config(path)? {
        Some(config) if !config.hub_url.trim().is_empty() => config.hub_url,
        _ => hub_url_from(|name| std::env::var(name))?,
    };
    let capabilities = vec!["acp".to_owned()];
    let packet = build_hello(key_pair, capabilities.clone())?;
    let mut stream = connect(&url).await?;
    let hello_frame = protocol::encode(&Command::Hello(packet))?;
    stream
        .send(Message::Text(hello_frame.into()))
        .await
        .map_err(|error| NodeError::Transport(format!("hello send failed: {error}")))?;
    wait_for_hello_ack(&mut stream, Duration::from_secs(5)).await?;
    run_node_session(
        &mut stream,
        key_pair,
        &capabilities,
        Duration::from_secs(protocol::HEARTBEAT_INTERVAL_SECS),
    )
    .await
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
                "fdcli: 设备密钥加载失败：{error}。下一步：检查 {} 的读写权限",
                hub_config_path(&path).display()
            );
            return std::process::ExitCode::FAILURE;
        }
    };

    let mut args = std::env::args().skip(1);
    let first = args.next();
    if matches!(first.as_deref(), Some("scan")) {
        // CLI: `fdcli scan [agent_id] [bin]`. With no bin, `scan_agents` reports
        // one agent per compiled-in bin and derives each `agent_id` from the
        // bin name, so the default `cli` placeholder is never surfaced.
        let agent_id = args.next().unwrap_or_else(|| "cli".to_owned());
        let bin = args.next();
        return match scan_agents(ScanAgentsRequest { agent_id, bin }, &key_pair) {
            Ok(reports) => match serde_json::to_string(&reports) {
                Ok(json) => {
                    println!("{json}");
                    std::process::ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("fdcli: scan 报告编码失败：{error}。下一步：重试 scan 命令");
                    std::process::ExitCode::FAILURE
                }
            },
            Err(error) => {
                eprintln!("fdcli: scan 失败：{error}。下一步：检查 agent 可执行文件路径");
                std::process::ExitCode::FAILURE
            }
        };
    }

    let result = if first.as_deref() == Some("join") {
        let (hub, token) = match parse_join_args(&mut args) {
            Ok(args) => args,
            Err(error) => {
                eprintln!("fdcli: {error}。用法：fdcli join --hub <ws-url> --token <t>");
                return std::process::ExitCode::FAILURE;
            }
        };
        match tokio::runtime::Runtime::new() {
            Ok(runtime) => match runtime.block_on(run_key_join(&key_pair, &path, &hub, &token)) {
                Ok(()) => return std::process::ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("fdcli: {}", join_failure_hint(&error));
                    return std::process::ExitCode::FAILURE;
                }
            },
            Err(error) => {
                eprintln!("fdcli: 无法启动运行时：{error}。下一步：重试 join 命令");
                return std::process::ExitCode::FAILURE;
            }
        }
    } else {
        match tokio::runtime::Runtime::new() {
            Ok(runtime) => runtime.block_on(run_default_session(&key_pair, &path)),
            Err(error) => {
                eprintln!("fdcli: 无法启动运行时：{error}。下一步：重试启动");
                return std::process::ExitCode::FAILURE;
            }
        }
    };

    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("fdcli: 连接 Hub 失败：{error}。下一步：运行 fdcli join 重新接入");
            std::process::ExitCode::FAILURE
        }
    }
}
