//! `fdcli` node process entry point.

#[cfg(not(test))]
use futures_util::SinkExt;
#[cfg(not(test))]
use identity::KeyPair;
#[cfg(not(test))]
use node::{
    build_hello, connect, hub_url_from, send_heartbeat_loop, wait_for_hello_ack, NodeError,
};
#[cfg(not(test))]
use protocol::Command;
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
