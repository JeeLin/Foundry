//! `fdcli` node process entry point.

#[cfg(not(test))]
use futures_util::SinkExt;
#[cfg(not(test))]
use identity::KeyPair;
#[cfg(not(test))]
use node::{
    build_hello, connect, hub_url_from, scan_agents, send_heartbeat_loop, wait_for_hello_ack,
    NodeError,
};
#[cfg(not(test))]
use protocol::{Command, ScanAgentsRequest};
#[cfg(not(test))]
use std::time::Duration;
#[cfg(not(test))]
use tokio_tungstenite::tungstenite::Message;

/// Binary entry point. All logic under test lives in the `node` library crate;
/// this wiring is compiled and type-checked by `cargo check --all-targets`.
#[cfg(not(test))]
fn main() -> std::process::ExitCode {
    let key_path = std::env::var_os("FDCLI_KEY")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
            home.unwrap_or_else(std::env::temp_dir)
                .join(".fdcli")
                .join("device.key")
        });
    let key_pair = match KeyPair::load_or_generate(&key_path) {
        Ok(key_pair) => key_pair,
        Err(error) => {
            eprintln!("fdcli: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };

    let mut args = std::env::args().skip(1);
    if matches!(args.next().as_deref(), Some("scan")) {
        // CLI: `fdcli scan [agent_id] [bin]`. With no bin, `scan_agents` reports
        // one agent per compiled-in bin and derives each `agent_id` from the
        // bin name, so the default `cli` placeholder is never surfaced.
        let agent_id = args.next().unwrap_or_else(|| "cli".to_owned());
        let bin = args.next();
        return match scan_agents(ScanAgentsRequest { agent_id, bin }, &key_pair) {
            Ok(reports) => {
                match serde_json::to_string(&reports) {
                    Ok(json) => println!("{json}"),
                    Err(error) => {
                        eprintln!("fdcli: scan report encode failed: {error}");
                        return std::process::ExitCode::FAILURE;
                    }
                }
                std::process::ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("fdcli: scan failed: {error}");
                std::process::ExitCode::FAILURE
            }
        };
    }

    let capabilities = vec!["acp".to_owned()];
    let result = async {
        let packet = build_hello(&key_pair, capabilities.clone())?;
        let url = hub_url_from(|name| std::env::var(name))?;
        let mut stream = connect(&url).await?;
        let hello_frame = protocol::encode(&Command::Hello(packet))?;
        stream
            .send(Message::Text(hello_frame.into()))
            .await
            .map_err(|error| NodeError::Transport(format!("hello send failed: {error}")))?;
        wait_for_hello_ack(&mut stream, Duration::from_secs(5)).await?;
        send_heartbeat_loop(
            &mut stream,
            &key_pair,
            &capabilities,
            Duration::from_secs(protocol::HEARTBEAT_INTERVAL_SECS),
        )
        .await
    };

    match tokio::runtime::Runtime::new() {
        Ok(runtime) => match runtime.block_on(result) {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("fdcli: {error}");
                std::process::ExitCode::FAILURE
            }
        },
        Err(error) => {
            eprintln!("fdcli: cannot start runtime: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
