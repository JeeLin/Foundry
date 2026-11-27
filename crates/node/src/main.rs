//! `afcli` node process entry point.

#[cfg(not(test))]
use futures_util::{SinkExt, StreamExt};
#[cfg(not(test))]
use identity::KeyPair;
#[cfg(not(test))]
use node::{build_hello, connect, hub_url_from, send_heartbeat_loop, NodeError};
#[cfg(not(test))]
use protocol::Command;
#[cfg(not(test))]
use std::time::Duration;
#[cfg(not(test))]
use tokio_tungstenite::tungstenite::Message;

#[cfg(not(test))]
fn main() -> std::process::ExitCode {
    let key_pair = KeyPair::generate();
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
        match stream.next().await {
            Some(Ok(Message::Text(text))) => {
                if !text.contains("\"ok\":true") {
                    return Err(NodeError::Transport("hub rejected hello".to_owned()));
                }
            }
            Some(Ok(other)) => {
                return Err(NodeError::Transport(format!(
                    "unexpected hello reply: {other}"
                )))
            }
            Some(Err(error)) => {
                return Err(NodeError::Transport(format!("hello reply failed: {error}")))
            }
            None => {
                return Err(NodeError::Transport(
                    "hub closed before hello ack".to_owned(),
                ))
            }
        }
        send_heartbeat_loop(
            &mut stream,
            &key_pair,
            &capabilities,
            Duration::from_secs(15),
        )
        .await
    };

    match tokio::runtime::Runtime::new() {
        Ok(runtime) => match runtime.block_on(result) {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("afcli: {error}");
                std::process::ExitCode::FAILURE
            }
        },
        Err(error) => {
            eprintln!("afcli: cannot start runtime: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
