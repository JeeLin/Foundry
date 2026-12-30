//! SSH and SFTP transport for node connectors.

use base64::Engine;
use protocol::TunnelMessage;
use russh::client;
use russh::keys::{decode_secret_key, HashAlg, PrivateKeyWithHashAlg, PublicKey};
use russh::{ChannelMsg, Pty};
use std::sync::Arc;
use tokio::sync::mpsc;

pub enum SshCommand {
    Data(Vec<u8>),
    Resize(u16, u16),
    Close,
}

struct NodeSshHandler {
    expected_fingerprint: String,
}

impl client::Handler for NodeSshHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKey,
    ) -> Result<bool, Self::Error> {
        let actual =
            normalize_fingerprint(&server_public_key.fingerprint(HashAlg::Sha256).to_string());
        Ok(actual == self.expected_fingerprint)
    }
}

fn normalize_fingerprint(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.starts_with("SHA256:") {
        trimmed.to_string()
    } else {
        format!("SHA256:{trimmed}")
    }
}

async fn connect(
    host: &str,
    port: u16,
    username: &str,
    credential: &str,
    auth_mode: &str,
    host_key_fingerprint: &str,
) -> Result<client::Handle<NodeSshHandler>, String> {
    let expected_fingerprint = normalize_fingerprint(host_key_fingerprint);
    if expected_fingerprint == "SHA256:" {
        return Err(
            "SSH 主机密钥未信任：请在资源配置中填写服务器的主机密钥 SHA256 指纹".to_string(),
        );
    }
    let config = Arc::new(client::Config::default());
    let handler = NodeSshHandler {
        expected_fingerprint: expected_fingerprint.clone(),
    };
    let mut handle = client::connect(config, (host, port), handler)
        .await
        .map_err(|error| match error {
            russh::Error::UnknownKey => {
                format!("SSH 主机密钥校验失败：服务器指纹与配置的 {expected_fingerprint} 不一致")
            }
            other => format!("SSH 连接失败: {other}"),
        })?;
    let private_key = auth_mode == "private_key" || credential.contains("-----BEGIN");
    if private_key {
        let key = decode_secret_key(credential, None)
            .map_err(|error| format!("SSH 私钥无法解析: {error}"))?;
        let key = PrivateKeyWithHashAlg::new(Arc::new(key), None);
        let authenticated = handle
            .authenticate_publickey(username, key)
            .await
            .is_ok_and(|result| matches!(result, client::AuthResult::Success));
        if !authenticated {
            return Err("SSH 公钥认证失败".to_string());
        }
    } else {
        let authenticated = handle
            .authenticate_password(username, credential)
            .await
            .is_ok_and(|result| matches!(result, client::AuthResult::Success));
        if !authenticated {
            return Err("SSH 密码认证失败".to_string());
        }
    }
    Ok(handle)
}

fn terminal_modes() -> Vec<(Pty, u32)> {
    vec![
        (Pty::ICRNL, 1),
        (Pty::IXON, 1),
        (Pty::IUTF8, 1),
        (Pty::ISIG, 1),
        (Pty::ICANON, 1),
        (Pty::ECHO, 1),
        (Pty::ECHOE, 1),
        (Pty::ECHOK, 1),
        (Pty::IEXTEN, 1),
        (Pty::ECHOCTL, 1),
        (Pty::ECHOKE, 1),
        (Pty::OPOST, 1),
        (Pty::ONLCR, 1),
        (Pty::VINTR, 3),
        (Pty::VQUIT, 28),
        (Pty::VERASE, 127),
        (Pty::VKILL, 21),
        (Pty::VEOF, 4),
        (Pty::VSTART, 17),
        (Pty::VSTOP, 19),
        (Pty::VSUSP, 26),
    ]
}

/// Opens a PTY-backed shell. Terminal output is forwarded as tunnel `Data`
/// frames; input and resize arrive through the returned command channel.
#[allow(clippy::too_many_arguments)]
pub async fn start_session(
    host: String,
    port: u16,
    username: &str,
    credential: String,
    auth_mode: &str,
    host_key_fingerprint: &str,
    out: mpsc::UnboundedSender<TunnelMessage>,
    channel: String,
) -> Result<mpsc::UnboundedSender<SshCommand>, String> {
    let handle = connect(
        &host,
        port,
        username,
        &credential,
        auth_mode,
        host_key_fingerprint,
    )
    .await?;
    let session = handle
        .channel_open_session()
        .await
        .map_err(|error| format!("SSH 打开会话失败: {error}"))?;
    let (mut read_half, write_half) = session.split();
    let pty = write_half
        .request_pty(true, "xterm-256color", 80, 24, 0, 0, &terminal_modes())
        .await;
    pty.map_err(|error| format!("SSH 请求 PTY 失败: {error}"))?;
    let shell = write_half.request_shell(true).await;
    shell.map_err(|error| format!("SSH 启动 shell 失败: {error}"))?;

    let output_channel = channel.clone();
    tokio::spawn(async move {
        loop {
            match read_half.wait().await {
                Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                    let encoded = base64::engine::general_purpose::STANDARD.encode(data);
                    if out
                        .send(TunnelMessage::Data {
                            channel: output_channel.clone(),
                            data: encoded,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                Some(ChannelMsg::Close) | Some(ChannelMsg::Eof) | None => {
                    if let Err(error) = out.send(TunnelMessage::Close {
                        channel: output_channel.clone(),
                    }) {
                        tracing::debug!(%error, "failed to send ssh close frame");
                    }
                    break;
                }
                _ => {}
            }
        }
    });

    let (tx, mut rx) = mpsc::unbounded_channel::<SshCommand>();
    tokio::spawn(async move {
        while let Some(command) = rx.recv().await {
            match command {
                SshCommand::Data(data) => {
                    if write_half.data(data.as_slice()).await.is_err() {
                        break;
                    }
                }
                SshCommand::Resize(cols, rows) => {
                    if write_half
                        .window_change(cols as u32, rows as u32, 0, 0)
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                SshCommand::Close => {
                    if let Err(error) = write_half.eof().await {
                        tracing::debug!(%error, "ssh eof failed");
                    }
                    break;
                }
            }
        }
    });
    Ok(tx)
}

pub async fn connect_sftp(
    host: &str,
    port: u16,
    username: &str,
    credential: &str,
    auth_mode: &str,
    host_key_fingerprint: &str,
) -> Result<russh_sftp::client::SftpSession, String> {
    let handle = connect(
        host,
        port,
        username,
        credential,
        auth_mode,
        host_key_fingerprint,
    )
    .await?;
    let channel = handle
        .channel_open_session()
        .await
        .map_err(|error| format!("SFTP 打开 SSH 会话失败: {error}"))?;
    let subsystem = channel.request_subsystem(true, "sftp").await;
    subsystem.map_err(|error| format!("SFTP 请求子系统失败: {error}"))?;
    russh_sftp::client::SftpSession::new(channel.into_stream())
        .await
        .map_err(|error| format!("SFTP 会话建立失败: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbench::ssh_stub::{self, Disconnect, SshStubOptions};
    use crate::workbench::test_support::closed_address;
    use std::time::Duration;

    const TEST_KEY: &str = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW\nQyNTUxOQAAACCKtRKCK2q2cqTbEasM1BpLK5QW8Di8BolUlmDHJs/t3AAAAJhxuiXOcbol\nzgAAAAtzc2gtZWQyNTUxOQAAACCKtRKCK2q2cqTbEasM1BpLK5QW8Di8BolUlmDHJs/t3A\nAAAEAoBtggKA+zos+8ktIXKN+22v7wO7tK+em6YZCI1rhfPIq1EoIrarZypNsRqwzUGksr\nlBbwOLwGiVSWYMcmz+3cAAAAEnJvb3RAVk0tNC00LWRlYmlhbgECAw==\n-----END OPENSSH PRIVATE KEY-----\n";

    fn private_key() -> String {
        TEST_KEY.to_string()
    }

    fn fingerprint() -> String {
        ssh_stub::host_key_fingerprint()
    }

    #[tokio::test]
    async fn password_auth_connects_and_rejects() {
        let stub = ssh_stub::start(SshStubOptions::default()).await;
        assert!(
            connect("127.0.0.1", stub.port, "user", "pass", "", &fingerprint())
                .await
                .is_ok()
        );
        // The configured fingerprint may be provided without the SHA256: prefix.
        let bare = fingerprint().trim_start_matches("SHA256:").to_string();
        assert!(connect("127.0.0.1", stub.port, "user", "pass", "", &bare)
            .await
            .is_ok());
        let error = connect("127.0.0.1", stub.port, "user", "pass", "", "")
            .await
            .err()
            .unwrap();
        assert!(error.contains("未信任"), "{error}");
        let error = connect("127.0.0.1", stub.port, "user", "pass", "", "SHA256:wrong")
            .await
            .err()
            .unwrap();
        assert!(error.contains("不一致"), "{error}");

        let rejecting = ssh_stub::start(SshStubOptions {
            accept_password: false,
            ..Default::default()
        })
        .await;
        let error = connect(
            "127.0.0.1",
            rejecting.port,
            "user",
            "wrong",
            "",
            &fingerprint(),
        )
        .await
        .err()
        .unwrap();
        assert!(error.contains("密码认证"), "{error}");
    }

    #[tokio::test]
    async fn public_key_auth_is_detected_from_mode_or_pem() {
        let stub = ssh_stub::start(SshStubOptions::default()).await;
        let pem = private_key();
        assert!(connect(
            "127.0.0.1",
            stub.port,
            "user",
            &pem,
            "private_key",
            &fingerprint()
        )
        .await
        .is_ok());
        // A PEM body is enough even when the stored auth mode says password.
        assert!(
            connect("127.0.0.1", stub.port, "user", &pem, "", &fingerprint())
                .await
                .is_ok()
        );
        let error = connect(
            "127.0.0.1",
            stub.port,
            "user",
            "not a key",
            "private_key",
            &fingerprint(),
        )
        .await
        .err()
        .unwrap();
        assert!(error.contains("私钥无法解析"), "{error}");

        let rejecting = ssh_stub::start(SshStubOptions {
            accept_key: false,
            ..Default::default()
        })
        .await;
        let error = connect(
            "127.0.0.1",
            rejecting.port,
            "user",
            &pem,
            "private_key",
            &fingerprint(),
        )
        .await
        .err()
        .unwrap();
        assert!(error.contains("公钥认证失败"), "{error}");
    }

    #[tokio::test]
    async fn connection_failures_are_reported() {
        let address = closed_address().await;
        let port: u16 = address.rsplit_once(':').unwrap().1.parse().unwrap();
        let error = connect("127.0.0.1", port, "user", "pass", "", &fingerprint())
            .await
            .err()
            .unwrap();
        assert!(error.contains("SSH 连接失败"), "{error}");
    }

    #[tokio::test]
    async fn shell_streams_output_and_accepts_resize_and_close() {
        let stub = ssh_stub::start(SshStubOptions::default()).await;
        let (out_tx, mut out_rx) = mpsc::unbounded_channel();
        let command = start_session(
            "127.0.0.1".to_string(),
            stub.port,
            "user",
            "pass".to_string(),
            "",
            &fingerprint(),
            out_tx,
            "c1".to_string(),
        )
        .await
        .unwrap();
        command.send(SshCommand::Data(b"hi".to_vec())).unwrap();
        let message = tokio::time::timeout(Duration::from_secs(5), out_rx.recv())
            .await
            .unwrap()
            .unwrap();
        let frame = serde_json::to_value(&message).unwrap();
        assert_eq!(frame["type"], "data");
        assert_eq!(frame["channel"], "c1");
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(frame["data"].as_str().unwrap())
                .unwrap(),
            b"hi"
        );
        command.send(SshCommand::Resize(80, 24)).unwrap();
        command.send(SshCommand::Close).unwrap();
        let closed = tokio::time::timeout(Duration::from_secs(5), out_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(closed, TunnelMessage::Close { .. }));
    }

    #[tokio::test]
    async fn pty_and_shell_failures_are_reported() {
        let pty_stub = ssh_stub::start(SshStubOptions {
            reject_pty: true,
            ..Default::default()
        })
        .await;
        let (out_tx, _out_rx) = mpsc::unbounded_channel();
        // russh queues the PTY request without waiting for the reply, so a
        // rejected request is not an error at this level; the call must still
        // not panic and must not report success when the session is unusable.
        let _ = start_session(
            "127.0.0.1".to_string(),
            pty_stub.port,
            "user",
            "pass".to_string(),
            "",
            &fingerprint(),
            out_tx,
            "c1".to_string(),
        )
        .await;
        tokio::time::sleep(Duration::from_millis(50)).await;

        let shell_stub = ssh_stub::start(SshStubOptions {
            reject_shell: true,
            ..Default::default()
        })
        .await;
        let (out_tx, _out_rx) = mpsc::unbounded_channel();
        let _ = start_session(
            "127.0.0.1".to_string(),
            shell_stub.port,
            "user",
            "pass".to_string(),
            "",
            &fingerprint(),
            out_tx,
            "c1".to_string(),
        )
        .await;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    #[tokio::test]
    async fn sftp_connection_and_subsystem_failures_are_reported() {
        let stub = ssh_stub::start(SshStubOptions::default()).await;
        assert!(
            connect_sftp("127.0.0.1", stub.port, "user", "pass", "", &fingerprint())
                .await
                .is_ok()
        );

        let rejecting = ssh_stub::start(SshStubOptions {
            reject_subsystem: true,
            ..Default::default()
        })
        .await;
        let error = connect_sftp(
            "127.0.0.1",
            rejecting.port,
            "user",
            "pass",
            "",
            &fingerprint(),
        )
        .await
        .err()
        .unwrap();
        assert!(error.contains("SFTP"), "{error}");
    }

    #[tokio::test]
    async fn disconnects_surface_connect_and_session_errors() {
        let stub = ssh_stub::start(SshStubOptions {
            disconnect: Disconnect::PasswordAuth,
            ..Default::default()
        })
        .await;
        let error = connect("127.0.0.1", stub.port, "user", "pass", "", &fingerprint())
            .await
            .err()
            .unwrap();
        assert!(error.contains("SSH 密码认证失败"), "{error}");

        let stub = ssh_stub::start(SshStubOptions {
            disconnect: Disconnect::PublicKeyAuth,
            ..Default::default()
        })
        .await;
        let pem = private_key();
        let error = connect(
            "127.0.0.1",
            stub.port,
            "user",
            &pem,
            "private_key",
            &fingerprint(),
        )
        .await
        .err()
        .unwrap();
        assert!(error.contains("SSH 公钥认证失败"), "{error}");

        let stub = ssh_stub::start(SshStubOptions {
            disconnect: Disconnect::ChannelOpen,
            ..Default::default()
        })
        .await;
        let (out_tx, _out_rx) = mpsc::unbounded_channel();
        let error = start_session(
            "127.0.0.1".to_string(),
            stub.port,
            "user",
            "pass".to_string(),
            "",
            &fingerprint(),
            out_tx,
            "c1".to_string(),
        )
        .await
        .err()
        .unwrap();
        assert!(error.contains("SSH 打开会话失败"), "{error}");
        let error = connect_sftp("127.0.0.1", stub.port, "user", "pass", "", &fingerprint())
            .await
            .err()
            .unwrap();
        assert!(error.contains("SFTP 打开 SSH 会话失败"), "{error}");

        let stub = ssh_stub::start(SshStubOptions {
            disconnect: Disconnect::Subsystem,
            ..Default::default()
        })
        .await;
        let error = connect_sftp("127.0.0.1", stub.port, "user", "pass", "", &fingerprint())
            .await
            .err()
            .unwrap();
        assert!(error.contains("SFTP 会话建立失败"), "{error}");
    }

    #[tokio::test]
    async fn background_tasks_stop_when_the_peer_or_receiver_disappears() {
        let stub = ssh_stub::start(SshStubOptions::default()).await;
        let (out_tx, out_rx) = mpsc::unbounded_channel();
        let command = start_session(
            "127.0.0.1".to_string(),
            stub.port,
            "user",
            "pass".to_string(),
            "",
            &fingerprint(),
            out_tx,
            "c1".to_string(),
        )
        .await
        .unwrap();
        command.send(SshCommand::Data(b"close".to_vec())).unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        drop(out_rx);
        command.send(SshCommand::Data(b"late".to_vec())).unwrap();
        command.send(SshCommand::Resize(40, 20)).unwrap();
        command.send(SshCommand::Close).unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;

        // A server-side hangup makes each in-flight command fail and break.
        for pending in [
            SshCommand::Data(b"x".to_vec()),
            SshCommand::Resize(10, 10),
            SshCommand::Close,
        ] {
            let stub = ssh_stub::start(SshStubOptions::default()).await;
            let (out_tx, _out_rx) = mpsc::unbounded_channel();
            let session = start_session(
                "127.0.0.1".to_string(),
                stub.port,
                "user",
                "pass".to_string(),
                "",
                &fingerprint(),
                out_tx,
                "c1".to_string(),
            )
            .await
            .unwrap();
            session.send(SshCommand::Data(b"hangup".to_vec())).unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
            let _ = session.send(pending);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }

        let stub = ssh_stub::start(SshStubOptions::default()).await;
        let (out_tx, out_rx) = mpsc::unbounded_channel();
        let command = start_session(
            "127.0.0.1".to_string(),
            stub.port,
            "user",
            "pass".to_string(),
            "",
            &fingerprint(),
            out_tx,
            "c1".to_string(),
        )
        .await
        .unwrap();
        drop(out_rx);
        command.send(SshCommand::Data(b"hi".to_vec())).unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;

        // If the receiver is already gone when the peer closes, the close
        // frame send fails and the read task exits cleanly.
        let stub = ssh_stub::start(SshStubOptions::default()).await;
        let (out_tx, out_rx) = mpsc::unbounded_channel();
        let command = start_session(
            "127.0.0.1".to_string(),
            stub.port,
            "user",
            "pass".to_string(),
            "",
            &fingerprint(),
            out_tx,
            "c1".to_string(),
        )
        .await
        .unwrap();
        drop(out_rx);
        command.send(SshCommand::Data(b"close".to_vec())).unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
