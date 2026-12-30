//! Node-side resource workbench: one outbound WebSocket to the Hub and a
//! worker per opened resource. Every channel owns its connector, so a slow
//! query or terminal never blocks the tunnel read loop or other channels.
//! Connectors run inside the private network; errors are sanitized before
//! they travel back to the browser.

mod redis;
mod s3;
mod sftp;
mod sql;
mod ssh;
#[cfg(test)]
mod ssh_stub;
#[cfg(test)]
mod test_support;

use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use identity::KeyPair;
use protocol::{TunnelMessage, NODE_KEY_HEADER, NODE_SIGNATURE_HEADER, NODE_TUNNEL_PATH};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use crate::lock;
use ssh::SshCommand;

const TUNNEL_RETRY_MIN: Duration = Duration::from_secs(1);
const TUNNEL_RETRY_MAX: Duration = Duration::from_secs(30);
const MAX_TRANSFER_BYTES: usize = 10 * 1024 * 1024;

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ResourceConfig {
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub database: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub dialect: String,
    #[serde(default)]
    pub bucket: String,
    #[serde(default)]
    pub region: String,
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub auth_mode: String,
    #[serde(default)]
    pub host_key_fingerprint: String,
    #[serde(default)]
    pub db: Option<u32>,
}

impl ResourceConfig {
    pub fn port_or(&self, fallback: u16) -> u16 {
        self.port.unwrap_or(fallback)
    }
}

/// Reads an HTTP response body while enforcing the transfer limit before the
/// full payload is buffered in memory.
pub(crate) async fn read_response_limited(
    mut response: reqwest::Response,
    label: &str,
) -> Result<Vec<u8>, String> {
    if response
        .content_length()
        .is_some_and(|length| length > MAX_TRANSFER_BYTES as u64)
    {
        return Err(format!("{label} 响应超过大小上限"));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| format!("{label} 响应读取失败: {error}"))?
    {
        if body.len() + chunk.len() > MAX_TRANSFER_BYTES {
            return Err(format!("{label} 响应超过大小上限"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

enum ActiveChannel {
    Sql {
        host: String,
        config: ResourceConfig,
        username: String,
        secret: String,
    },
    S3 {
        host: String,
        config: ResourceConfig,
        access_key: String,
        secret: String,
    },
    Sftp {
        session: russh_sftp::client::SftpSession,
        secret: String,
    },
    Redis {
        host: String,
        config: ResourceConfig,
        username: String,
        secret: String,
    },
    Ssh {
        command: mpsc::UnboundedSender<SshCommand>,
        secret: String,
    },
}

impl ActiveChannel {
    fn secret(&self) -> &str {
        match self {
            ActiveChannel::Sql { secret, .. }
            | ActiveChannel::S3 { secret, .. }
            | ActiveChannel::Sftp { secret, .. }
            | ActiveChannel::Redis { secret, .. }
            | ActiveChannel::Ssh { secret, .. } => secret,
        }
    }
}

/// What one channel worker must establish before it reports `Opened`.
enum WorkerSpec {
    Sql {
        host: String,
        config: ResourceConfig,
        username: String,
        secret: String,
    },
    S3 {
        host: String,
        config: ResourceConfig,
        access_key: String,
        secret: String,
    },
    Redis {
        host: String,
        config: ResourceConfig,
        username: String,
        secret: String,
    },
    Ssh {
        host: String,
        port: u16,
        username: String,
        credential: String,
        auth_mode: String,
        host_key_fingerprint: String,
        secret: String,
    },
    Sftp {
        host: String,
        port: u16,
        username: String,
        credential: String,
        auth_mode: String,
        host_key_fingerprint: String,
        secret: String,
    },
}

impl WorkerSpec {
    fn secret(&self) -> &str {
        match self {
            WorkerSpec::Sql { secret, .. }
            | WorkerSpec::S3 { secret, .. }
            | WorkerSpec::Redis { secret, .. }
            | WorkerSpec::Ssh { secret, .. }
            | WorkerSpec::Sftp { secret, .. } => secret,
        }
    }
}

/// Requests routed to one channel worker. The channel id is implied by the
/// worker's slot, so workers never need to filter by id.
enum WorkerMessage {
    Query { sql: String },
    List { path: String, token: String },
    Download { path: String },
    Upload { path: String, data: String },
    RedisKeys { pattern: String },
    RedisGet { key: String },
    Data { data: String },
    Resize { cols: u16, rows: u16 },
    Close,
}

struct ChannelSlot {
    worker: u64,
    tx: mpsc::UnboundedSender<WorkerMessage>,
}

/// Shared channel registry for one tunnel connection. `dispatch` is fully
/// synchronous: it parses the frame, hands requests to an unbounded worker
/// queue, and returns to the WebSocket read loop without awaiting connector
/// I/O.
#[derive(Clone, Default)]
struct ChannelHub {
    inner: Arc<ChannelHubInner>,
}

#[derive(Default)]
struct ChannelHubInner {
    channels: Mutex<HashMap<String, ChannelSlot>>,
    next_worker: AtomicU64,
}

struct OpenWorker {
    channel: String,
    kind: String,
    host: String,
    config: serde_json::Value,
    username: String,
    credential: String,
}

impl ChannelHub {
    fn dispatch(&self, message: TunnelMessage, out: &mpsc::UnboundedSender<TunnelMessage>) {
        match message {
            TunnelMessage::Open {
                channel,
                kind,
                host,
                config,
                username,
                credential,
            } => {
                self.open(
                    OpenWorker {
                        channel,
                        kind,
                        host,
                        config,
                        username,
                        credential,
                    },
                    out,
                );
            }
            TunnelMessage::Query { channel, sql } => {
                self.request(channel, WorkerMessage::Query { sql }, out);
            }
            TunnelMessage::List {
                channel,
                path,
                token,
            } => {
                self.request(channel, WorkerMessage::List { path, token }, out);
            }
            TunnelMessage::Download { channel, path } => {
                self.request(channel, WorkerMessage::Download { path }, out);
            }
            TunnelMessage::Upload {
                channel,
                path,
                data,
            } => {
                self.request(channel, WorkerMessage::Upload { path, data }, out);
            }
            TunnelMessage::RedisKeys { channel, pattern } => {
                self.request(channel, WorkerMessage::RedisKeys { pattern }, out);
            }
            TunnelMessage::RedisGet { channel, key } => {
                self.request(channel, WorkerMessage::RedisGet { key }, out);
            }
            TunnelMessage::Data { channel, data } => {
                if !self.send(&channel, WorkerMessage::Data { data }) {
                    tracing::debug!(channel = %channel, "ssh input dropped: channel not open");
                }
            }
            TunnelMessage::Resize {
                channel,
                cols,
                rows,
            } => {
                if !self.send(&channel, WorkerMessage::Resize { cols, rows }) {
                    tracing::debug!(channel = %channel, "ssh resize dropped: channel not open");
                }
            }
            TunnelMessage::Close { channel } => {
                if let Some(slot) = self.remove(&channel) {
                    if let Err(error) = slot.tx.send(WorkerMessage::Close) {
                        tracing::debug!(%error, "failed to close workbench worker");
                    }
                }
            }
            TunnelMessage::Opened { .. }
            | TunnelMessage::Result { .. }
            | TunnelMessage::Error { .. } => {}
        }
    }

    fn open(&self, request: OpenWorker, out: &mpsc::UnboundedSender<TunnelMessage>) {
        let OpenWorker {
            channel,
            kind,
            host,
            config,
            username,
            credential,
        } = request;
        let config: ResourceConfig = match serde_json::from_value(config) {
            Ok(config) => config,
            Err(error) => {
                send_error(out, &channel, &credential, format!("资源配置无效: {error}"));
                return;
            }
        };
        let spec = match kind.trim() {
            "SQL" => WorkerSpec::Sql {
                host,
                config,
                username,
                secret: credential,
            },
            "S3" => WorkerSpec::S3 {
                host,
                config,
                access_key: username,
                secret: credential,
            },
            "REDIS" => WorkerSpec::Redis {
                host,
                config,
                username,
                secret: credential,
            },
            "SSH" => WorkerSpec::Ssh {
                host,
                port: config.port_or(22),
                username,
                credential: credential.clone(),
                auth_mode: config.auth_mode,
                host_key_fingerprint: config.host_key_fingerprint,
                secret: credential,
            },
            "SFTP" => WorkerSpec::Sftp {
                host,
                port: config.port_or(22),
                username,
                credential: credential.clone(),
                auth_mode: config.auth_mode,
                host_key_fingerprint: config.host_key_fingerprint,
                secret: credential,
            },
            other => {
                send_error(
                    out,
                    &channel,
                    &credential,
                    format!("不支持的资源类型: {other}"),
                );
                return;
            }
        };
        let (tx, rx) = mpsc::unbounded_channel();
        let worker = self.inner.next_worker.fetch_add(1, Ordering::SeqCst);
        let previous =
            lock(&self.inner.channels).insert(channel.clone(), ChannelSlot { worker, tx });
        if let Some(previous) = previous {
            if let Err(error) = previous.tx.send(WorkerMessage::Close) {
                tracing::debug!(%error, "failed to close replaced workbench worker");
            }
        }
        let hub = self.clone();
        let out = out.clone();
        tokio::spawn(async move {
            run_worker(hub, worker, channel, spec, rx, out).await;
        });
    }

    fn request(
        &self,
        channel: String,
        message: WorkerMessage,
        out: &mpsc::UnboundedSender<TunnelMessage>,
    ) {
        if !self.send(&channel, message) {
            send_error(out, &channel, "", "资源通道不存在".to_string());
        }
    }

    fn send(&self, channel: &str, message: WorkerMessage) -> bool {
        let tx = {
            let channels = lock(&self.inner.channels);
            channels.get(channel).map(|slot| slot.tx.clone())
        };
        tx.is_some_and(|tx| tx.send(message).is_ok())
    }

    fn remove(&self, channel: &str) -> Option<ChannelSlot> {
        lock(&self.inner.channels).remove(channel)
    }

    fn remove_worker(&self, channel: &str, worker: u64) {
        let mut channels = lock(&self.inner.channels);
        if channels
            .get(channel)
            .is_some_and(|slot| slot.worker == worker)
        {
            channels.remove(channel);
        }
    }

    fn close_all(&self) {
        lock(&self.inner.channels).clear();
    }
}

async fn run_worker(
    hub: ChannelHub,
    worker: u64,
    channel: String,
    spec: WorkerSpec,
    mut rx: mpsc::UnboundedReceiver<WorkerMessage>,
    out: mpsc::UnboundedSender<TunnelMessage>,
) {
    let secret = spec.secret().to_string();
    let mut active = match open_active(spec, &out, &channel).await {
        Ok(active) => active,
        Err(error) => {
            send_error(&out, &channel, &secret, error);
            hub.remove_worker(&channel, worker);
            return;
        }
    };
    send_message(
        &out,
        TunnelMessage::Opened {
            channel: channel.clone(),
        },
    );
    while let Some(message) = rx.recv().await {
        if !handle_active(&mut active, &channel, message, &out).await {
            break;
        }
    }
    if let ActiveChannel::Ssh { command, .. } = active {
        if let Err(error) = command.send(SshCommand::Close) {
            tracing::debug!(%error, "failed to send ssh close");
        }
    }
    hub.remove_worker(&channel, worker);
}

async fn open_active(
    spec: WorkerSpec,
    out: &mpsc::UnboundedSender<TunnelMessage>,
    channel: &str,
) -> Result<ActiveChannel, String> {
    match spec {
        WorkerSpec::Sql {
            host,
            config,
            username,
            secret,
        } => Ok(ActiveChannel::Sql {
            host,
            config,
            username,
            secret,
        }),
        WorkerSpec::S3 {
            host,
            config,
            access_key,
            secret,
        } => Ok(ActiveChannel::S3 {
            host,
            config,
            access_key,
            secret,
        }),
        WorkerSpec::Redis {
            host,
            config,
            username,
            secret,
        } => Ok(ActiveChannel::Redis {
            host,
            config,
            username,
            secret,
        }),
        WorkerSpec::Ssh {
            host,
            port,
            username,
            credential,
            auth_mode,
            host_key_fingerprint,
            secret,
        } => {
            let command = ssh::start_session(
                host,
                port,
                &username,
                credential,
                &auth_mode,
                &host_key_fingerprint,
                out.clone(),
                channel.to_string(),
            )
            .await?;
            Ok(ActiveChannel::Ssh { command, secret })
        }
        WorkerSpec::Sftp {
            host,
            port,
            username,
            credential,
            auth_mode,
            host_key_fingerprint,
            secret,
        } => {
            let session = ssh::connect_sftp(
                &host,
                port,
                &username,
                &credential,
                &auth_mode,
                &host_key_fingerprint,
            )
            .await?;
            Ok(ActiveChannel::Sftp { session, secret })
        }
    }
}

async fn handle_active(
    active: &mut ActiveChannel,
    channel: &str,
    message: WorkerMessage,
    out: &mpsc::UnboundedSender<TunnelMessage>,
) -> bool {
    match message {
        WorkerMessage::Query { sql } => {
            let secret = active.secret().to_string();
            let result = match active {
                ActiveChannel::Sql {
                    host,
                    config,
                    username,
                    secret,
                } => sql::execute(host, config, username, secret, &sql).await,
                _ => Err("该通道不是 SQL 资源".to_string()),
            };
            match result {
                Ok(data) => send_message(
                    out,
                    TunnelMessage::Result {
                        channel: channel.to_string(),
                        data,
                    },
                ),
                Err(error) => send_error(out, channel, &secret, error),
            }
            true
        }
        WorkerMessage::List { path, token } => {
            let secret = active.secret().to_string();
            let result = match active {
                ActiveChannel::S3 {
                    host,
                    config,
                    access_key,
                    secret,
                } => s3::list(host, config, access_key, secret, &path, &token).await,
                ActiveChannel::Sftp { session, .. } => sftp::list(session, &path).await,
                _ => Err("该通道不支持目录列表".to_string()),
            };
            match result {
                Ok(data) => send_message(
                    out,
                    TunnelMessage::Result {
                        channel: channel.to_string(),
                        data,
                    },
                ),
                Err(error) => send_error(out, channel, &secret, error),
            }
            true
        }
        WorkerMessage::Download { path } => {
            let secret = active.secret().to_string();
            let result = match active {
                ActiveChannel::S3 {
                    host,
                    config,
                    access_key,
                    secret,
                } => s3::download(host, config, access_key, secret, &path).await,
                ActiveChannel::Sftp { session, .. } => sftp::download(session, &path).await,
                _ => Err("该通道不支持下载".to_string()),
            };
            match result {
                Ok(bytes) => {
                    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
                    send_message(
                        out,
                        TunnelMessage::Data {
                            channel: channel.to_string(),
                            data,
                        },
                    );
                }
                Err(error) => send_error(out, channel, &secret, error),
            }
            true
        }
        WorkerMessage::Upload { path, data } => {
            let secret = active.secret().to_string();
            let result = match active {
                ActiveChannel::Sftp { session, .. } => {
                    match base64::engine::general_purpose::STANDARD.decode(data.as_bytes()) {
                        Ok(bytes) => sftp::upload(session, &path, bytes).await,
                        Err(error) => Err(format!("文件数据无效: {error}")),
                    }
                }
                _ => Err("该通道不支持上传".to_string()),
            };
            match result {
                Ok(()) => send_message(
                    out,
                    TunnelMessage::Result {
                        channel: channel.to_string(),
                        data: serde_json::json!({ "ok": true }),
                    },
                ),
                Err(error) => send_error(out, channel, &secret, error),
            }
            true
        }
        WorkerMessage::RedisKeys { pattern } => {
            let secret = active.secret().to_string();
            let result = match active {
                ActiveChannel::Redis {
                    host,
                    config,
                    username,
                    secret,
                } => redis::keys(host, config, username, secret, &pattern).await,
                _ => Err("该通道不是 Redis 资源".to_string()),
            };
            match result {
                Ok(data) => send_message(
                    out,
                    TunnelMessage::Result {
                        channel: channel.to_string(),
                        data,
                    },
                ),
                Err(error) => send_error(out, channel, &secret, error),
            }
            true
        }
        WorkerMessage::RedisGet { key } => {
            let secret = active.secret().to_string();
            let result = match active {
                ActiveChannel::Redis {
                    host,
                    config,
                    username,
                    secret,
                } => redis::get(host, config, username, secret, &key).await,
                _ => Err("该通道不是 Redis 资源".to_string()),
            };
            match result {
                Ok(data) => send_message(
                    out,
                    TunnelMessage::Result {
                        channel: channel.to_string(),
                        data,
                    },
                ),
                Err(error) => send_error(out, channel, &secret, error),
            }
            true
        }
        WorkerMessage::Data { data } => {
            if let ActiveChannel::Ssh { command, .. } = active {
                if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data.as_bytes())
                {
                    if let Err(error) = command.send(SshCommand::Data(bytes)) {
                        tracing::debug!(%error, "failed to send ssh input");
                    }
                }
            }
            true
        }
        WorkerMessage::Resize { cols, rows } => {
            if let ActiveChannel::Ssh { command, .. } = active {
                if let Err(error) = command.send(SshCommand::Resize(cols, rows)) {
                    tracing::debug!(%error, "failed to send ssh resize");
                }
            }
            true
        }
        WorkerMessage::Close => false,
    }
}

fn send_message(out: &mpsc::UnboundedSender<TunnelMessage>, message: TunnelMessage) {
    if let Err(error) = out.send(message) {
        tracing::debug!(%error, "failed to send workbench frame");
    }
}

fn send_error(
    out: &mpsc::UnboundedSender<TunnelMessage>,
    channel: &str,
    secret: &str,
    error: String,
) {
    send_message(
        out,
        TunnelMessage::Error {
            channel: channel.to_string(),
            message: sanitize(&error, secret),
        },
    );
}

pub(crate) fn sanitize(message: &str, secret: &str) -> String {
    let mut text = if secret.is_empty() {
        message.to_string()
    } else {
        message.replace(secret, "***")
    };
    if text.chars().count() > 500 {
        text = text.chars().take(500).collect();
    }
    text
}

/// Reconnects forever with bounded backoff. The node must keep its tunnel up
/// even when the Hub restarts; an open socket is independent of heartbeats.
pub async fn run_tunnel_loop(hub: String, key: KeyPair) {
    let mut backoff = TUNNEL_RETRY_MIN;
    loop {
        let outcome = connect_once(&hub, &key).await;
        match outcome {
            Ok(()) => {
                tracing::info!("workbench tunnel closed");
                backoff = TUNNEL_RETRY_MIN;
            }
            Err(error) => {
                tracing::warn!(%error, "workbench tunnel failed; retrying");
                backoff = (backoff * 2).min(TUNNEL_RETRY_MAX);
            }
        }
        tokio::time::sleep(crate::jittered_backoff(backoff)).await;
    }
}

fn tunnel_url(hub: &str) -> String {
    let base = hub.trim_end_matches('/');
    let ws_base = if let Some(rest) = base.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = base.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        base.to_string()
    };
    format!("{ws_base}{NODE_TUNNEL_PATH}")
}

async fn connect_once(hub: &str, key: &KeyPair) -> Result<(), String> {
    let url = tunnel_url(hub);
    let signature = key.sign(&protocol::signing_payload("GET", NODE_TUNNEL_PATH, b""));
    let mut request = url
        .as_str()
        .into_client_request()
        .map_err(|error| error.to_string())?;
    let key_header = key.public_hex().parse();
    let key_header = key_header.map_err(|_| "invalid node key header")?;
    request.headers_mut().insert(NODE_KEY_HEADER, key_header);
    request.headers_mut().insert(
        NODE_SIGNATURE_HEADER,
        signature.parse().map_err(|_| "invalid signature header")?,
    );
    let (socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .map_err(|error| error.to_string())?;
    let (mut sink, mut stream) = socket.split();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<TunnelMessage>();
    let channels = ChannelHub::default();
    loop {
        tokio::select! {
            message = stream.next() => match message {
                Some(Ok(WsMessage::Text(text))) => {
                    if let Ok(message) = serde_json::from_str::<TunnelMessage>(&text) {
                        channels.dispatch(message, &out_tx);
                    }
                }
                Some(Ok(WsMessage::Close(_))) | Some(Err(_)) | None => break,
                _ => {}
            },
            Some(message) = out_rx.recv() => {
                let text = serde_json::to_string(&message).unwrap_or_default();
                #[rustfmt::skip]
                if sink.send(WsMessage::Text(text.into())).await.is_err() { break; };
            }
        }
    }
    channels.close_all();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbench::ssh_stub::{self, SshStubOptions};
    use crate::workbench::test_support::{
        closed_address, http_stub, split_host_port, tcp_script_stub, HttpReply,
    };
    use futures_util::SinkExt;
    use serde_json::json;
    use std::time::Instant;
    use tokio::net::TcpListener;
    use tokio::time::timeout;

    const WAIT: Duration = Duration::from_secs(5);

    fn open_message(
        channel: &str,
        kind: &str,
        host: &str,
        config: serde_json::Value,
    ) -> TunnelMessage {
        open_with(channel, kind, host, config, "user", "secret")
    }

    fn open_with(
        channel: &str,
        kind: &str,
        host: &str,
        config: serde_json::Value,
        username: &str,
        credential: &str,
    ) -> TunnelMessage {
        TunnelMessage::Open {
            channel: channel.to_string(),
            kind: kind.to_string(),
            host: host.to_string(),
            config,
            username: username.to_string(),
            credential: credential.to_string(),
        }
    }

    fn harness() -> (
        ChannelHub,
        mpsc::UnboundedSender<TunnelMessage>,
        mpsc::UnboundedReceiver<TunnelMessage>,
    ) {
        let (out, rx) = mpsc::unbounded_channel();
        (ChannelHub::default(), out, rx)
    }

    async fn recv(rx: &mut mpsc::UnboundedReceiver<TunnelMessage>) -> TunnelMessage {
        timeout(WAIT, rx.recv())
            .await
            .expect("timed out waiting for tunnel frame")
            .expect("tunnel frame channel closed")
    }

    async fn recv_frame(rx: &mut mpsc::UnboundedReceiver<TunnelMessage>) -> serde_json::Value {
        serde_json::to_value(recv(rx).await).unwrap()
    }

    async fn expect_error(rx: &mut mpsc::UnboundedReceiver<TunnelMessage>) -> String {
        let frame = recv_frame(rx).await;
        assert_eq!(frame["type"], "error");
        frame["message"].as_str().unwrap().to_string()
    }

    fn worker_count(hub: &ChannelHub) -> usize {
        lock(&hub.inner.channels).len()
    }

    #[tokio::test]
    async fn dispatch_ignores_reply_frames() {
        let (hub, out, mut rx) = harness();
        hub.dispatch(
            TunnelMessage::Opened {
                channel: "c".into(),
            },
            &out,
        );
        hub.dispatch(
            TunnelMessage::Result {
                channel: "c".into(),
                data: json!({}),
            },
            &out,
        );
        hub.dispatch(
            TunnelMessage::Error {
                channel: "c".into(),
                message: "boom".into(),
            },
            &out,
        );
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn stale_channel_slots_are_replaced_and_closed() {
        let (hub, out, mut rx) = harness();
        let (stale_tx, stale_rx) = mpsc::unbounded_channel();
        drop(stale_rx);
        lock(&hub.inner.channels).insert(
            "stale".into(),
            ChannelSlot {
                worker: 0,
                tx: stale_tx,
            },
        );
        hub.dispatch(
            TunnelMessage::Close {
                channel: "stale".into(),
            },
            &out,
        );
        assert_eq!(worker_count(&hub), 0);

        let (stale_tx, stale_rx) = mpsc::unbounded_channel();
        drop(stale_rx);
        lock(&hub.inner.channels).insert(
            "c1".into(),
            ChannelSlot {
                worker: 0,
                tx: stale_tx,
            },
        );
        hub.dispatch(
            open_message(
                "c1",
                "SQL",
                "ignored",
                json!({"dialect": "sqlite", "path": ":memory:"}),
            ),
            &out,
        );
        assert!(matches!(recv(&mut rx).await, TunnelMessage::Opened { .. }));
    }

    #[tokio::test]
    async fn query_on_a_non_sql_channel_is_rejected() {
        let (hub, out, mut rx) = harness();
        hub.dispatch(
            open_message("s3", "S3", "ignored", json!({"bucket": "b"})),
            &out,
        );
        assert!(matches!(recv(&mut rx).await, TunnelMessage::Opened { .. }));
        hub.dispatch(
            TunnelMessage::Query {
                channel: "s3".into(),
                sql: "SELECT 1".into(),
            },
            &out,
        );
        assert!(expect_error(&mut rx).await.contains("不是 SQL"));
    }

    #[tokio::test]
    async fn ssh_commands_after_the_stream_ends_are_reported() {
        let stub = ssh_stub::start(SshStubOptions::default()).await;
        let (hub, out, mut rx) = harness();
        hub.dispatch(
            open_message(
                "ssh",
                "SSH",
                "127.0.0.1",
                json!({"port": stub.port, "host_key_fingerprint": ssh_stub::host_key_fingerprint()}),
            ),
            &out,
        );
        assert!(matches!(recv(&mut rx).await, TunnelMessage::Opened { .. }));
        hub.dispatch(
            TunnelMessage::Data {
                channel: "ssh".into(),
                data: base64::engine::general_purpose::STANDARD.encode(b"hangup"),
            },
            &out,
        );
        let closed = recv_frame(&mut rx).await;
        assert_eq!(closed["type"], "close");
        tokio::time::sleep(Duration::from_millis(100)).await;
        hub.dispatch(
            TunnelMessage::Data {
                channel: "ssh".into(),
                data: base64::engine::general_purpose::STANDARD.encode(b"late"),
            },
            &out,
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
        hub.dispatch(
            TunnelMessage::Resize {
                channel: "ssh".into(),
                cols: 80,
                rows: 24,
            },
            &out,
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
        hub.dispatch(
            TunnelMessage::Data {
                channel: "ssh".into(),
                data: base64::engine::general_purpose::STANDARD.encode(b"later"),
            },
            &out,
        );
        hub.dispatch(
            TunnelMessage::Close {
                channel: "ssh".into(),
            },
            &out,
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    #[test]
    fn sanitize_hides_secrets_and_caps_length() {
        assert_eq!(sanitize("token=secret!", "secret"), "token=***!");
        assert_eq!(sanitize("no secret", ""), "no secret");
        let long = "x".repeat(600);
        assert_eq!(sanitize(&long, "").chars().count(), 500);
    }

    #[test]
    fn tunnel_url_maps_http_schemes() {
        assert_eq!(
            tunnel_url("http://hub:8080/"),
            "ws://hub:8080/api/nodes/tunnel"
        );
        assert_eq!(tunnel_url("https://hub"), "wss://hub/api/nodes/tunnel");
        assert_eq!(tunnel_url("hub:8080"), "hub:8080/api/nodes/tunnel");
    }

    #[tokio::test]
    async fn invalid_open_configs_return_errors() {
        let (hub, out, mut rx) = harness();
        hub.dispatch(open_message("c1", "SQL", "db", json!("bad")), &out);
        assert!(expect_error(&mut rx).await.contains("资源配置无效"));

        hub.dispatch(open_message("c1", "FTP", "db", json!({})), &out);
        assert!(expect_error(&mut rx).await.contains("不支持的资源类型"));
        assert_eq!(worker_count(&hub), 0);
    }

    #[tokio::test]
    async fn sql_channels_answer_queries_and_errors() {
        let (hub, out, mut rx) = harness();
        hub.dispatch(
            open_message(
                "c1",
                "SQL",
                "ignored",
                json!({"dialect": "sqlite", "path": ":memory:"}),
            ),
            &out,
        );
        assert!(
            matches!(recv(&mut rx).await, TunnelMessage::Opened { channel } if channel == "c1")
        );

        hub.dispatch(
            TunnelMessage::Query {
                channel: "c1".into(),
                sql: "SELECT 1".into(),
            },
            &out,
        );
        let result = recv_frame(&mut rx).await;
        assert_eq!(result["type"], "result");
        assert_eq!(result["channel"], "c1");
        assert_eq!(result["data"]["rows"], json!([[1]]));

        hub.dispatch(
            TunnelMessage::Query {
                channel: "c1".into(),
                sql: "DROP TABLE x".into(),
            },
            &out,
        );
        assert!(expect_error(&mut rx).await.contains("只读模式拒绝"));

        hub.dispatch(
            TunnelMessage::Query {
                channel: "missing".into(),
                sql: "SELECT 1".into(),
            },
            &out,
        );
        assert!(expect_error(&mut rx).await.contains("资源通道不存在"));

        // The SQL channel is not a valid target for other operations.
        for message in [
            TunnelMessage::List {
                channel: "c1".into(),
                path: "/".into(),
                token: String::new(),
            },
            TunnelMessage::Download {
                channel: "c1".into(),
                path: "a".into(),
            },
            TunnelMessage::Upload {
                channel: "c1".into(),
                path: "a".into(),
                data: "aGk=".into(),
            },
            TunnelMessage::RedisKeys {
                channel: "c1".into(),
                pattern: "*".into(),
            },
            TunnelMessage::RedisGet {
                channel: "c1".into(),
                key: "k".into(),
            },
        ] {
            hub.dispatch(message, &out);
            assert!(!expect_error(&mut rx).await.is_empty());
        }

        hub.dispatch(
            TunnelMessage::Close {
                channel: "c1".into(),
            },
            &out,
        );
        assert_eq!(worker_count(&hub), 0);
    }

    #[tokio::test]
    async fn s3_channel_lists_and_downloads() {
        let endpoint = http_stub(vec![
            HttpReply::ok(
                "<ListBucketResult><Contents><Key>k</Key><Size>1</Size></Contents></ListBucketResult>",
            ),
            HttpReply::ok("payload"),
        ])
        .await;
        let (hub, out, mut rx) = harness();
        hub.dispatch(
            open_message(
                "s3",
                "S3",
                "ignored",
                json!({"bucket": "b", "region": "us-east-1", "endpoint": endpoint}),
            ),
            &out,
        );
        assert!(matches!(recv(&mut rx).await, TunnelMessage::Opened { .. }));

        hub.dispatch(
            TunnelMessage::List {
                channel: "s3".into(),
                path: "pre".into(),
                token: String::new(),
            },
            &out,
        );
        let result = recv_frame(&mut rx).await;
        assert_eq!(result["type"], "result");
        assert_eq!(result["data"]["objects"][0]["key"], json!("k"));

        hub.dispatch(
            TunnelMessage::Download {
                channel: "s3".into(),
                path: "a".into(),
            },
            &out,
        );
        let data = recv_frame(&mut rx).await;
        assert_eq!(data["type"], "data");
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(data["data"].as_str().unwrap())
                .unwrap(),
            b"payload"
        );
    }

    #[tokio::test]
    async fn redis_channel_answers_keys_and_values() {
        let keys_address =
            tcp_script_stub(vec![b"*2\r\n$1\r\n0\r\n*1\r\n$1\r\nk\r\n".to_vec()]).await;
        let (host, port) = split_host_port(&keys_address);
        let (hub, out, mut rx) = harness();
        hub.dispatch(
            open_with("r", "REDIS", &host, json!({"port": port}), "", ""),
            &out,
        );
        assert!(matches!(recv(&mut rx).await, TunnelMessage::Opened { .. }));
        hub.dispatch(
            TunnelMessage::RedisKeys {
                channel: "r".into(),
                pattern: "*".into(),
            },
            &out,
        );
        let result = recv_frame(&mut rx).await;
        assert_eq!(result["type"], "result");
        assert_eq!(result["data"]["keys"], json!(["k"]));

        let get_address =
            tcp_script_stub(vec![b"$6\r\nstring\r\n".to_vec(), b"$1\r\nv\r\n".to_vec()]).await;
        let (host, port) = split_host_port(&get_address);
        hub.dispatch(
            open_with("r", "REDIS", &host, json!({"port": port}), "", ""),
            &out,
        );
        assert!(matches!(recv(&mut rx).await, TunnelMessage::Opened { .. }));
        hub.dispatch(
            TunnelMessage::RedisGet {
                channel: "r".into(),
                key: "k".into(),
            },
            &out,
        );
        let result = recv_frame(&mut rx).await;
        assert_eq!(result["type"], "result");
        assert_eq!(result["data"]["value"], json!("v"));
    }

    #[tokio::test]
    async fn ssh_and_sftp_channels_run_their_operations() {
        let stub = ssh_stub::start(SshStubOptions::default()).await;
        let (hub, out, mut rx) = harness();
        hub.dispatch(
            open_message(
                "ssh",
                "SSH",
                "127.0.0.1",
                json!({"port": stub.port, "host_key_fingerprint": ssh_stub::host_key_fingerprint()}),
            ),
            &out,
        );
        assert!(matches!(recv(&mut rx).await, TunnelMessage::Opened { .. }));

        hub.dispatch(
            TunnelMessage::Data {
                channel: "ssh".into(),
                data: base64::engine::general_purpose::STANDARD.encode(b"hi"),
            },
            &out,
        );
        let frame = recv_frame(&mut rx).await;
        assert_eq!(frame["type"], "data");
        assert_eq!(frame["channel"], "ssh");

        hub.dispatch(
            TunnelMessage::Resize {
                channel: "ssh".into(),
                cols: 100,
                rows: 40,
            },
            &out,
        );
        hub.dispatch(
            TunnelMessage::Data {
                channel: "ssh".into(),
                data: "not base64!!".into(),
            },
            &out,
        );
        hub.dispatch(
            TunnelMessage::Close {
                channel: "ssh".into(),
            },
            &out,
        );
        // Closing the SSH worker produces a Close frame from the reader task
        // once the stub sees EOF; it must not panic even if the worker slot is
        // already gone.
        let _ = rx.try_recv();

        hub.dispatch(
            open_message(
                "sftp",
                "SFTP",
                "127.0.0.1",
                json!({"port": stub.port, "host_key_fingerprint": ssh_stub::host_key_fingerprint()}),
            ),
            &out,
        );
        let sftp_opened = loop {
            let frame = recv_frame(&mut rx).await;
            if frame["type"] == "opened" && frame["channel"] == "sftp" {
                break true;
            }
            assert_eq!(frame["type"], "close");
            assert_eq!(frame["channel"], "ssh");
        };
        assert!(sftp_opened);

        hub.dispatch(
            TunnelMessage::List {
                channel: "sftp".into(),
                path: "/".into(),
                token: String::new(),
            },
            &out,
        );
        assert!(
            matches!(recv(&mut rx).await, TunnelMessage::Result { channel, .. } if channel == "sftp")
        );

        hub.dispatch(
            TunnelMessage::Download {
                channel: "sftp".into(),
                path: "a.txt".into(),
            },
            &out,
        );
        assert!(
            matches!(recv(&mut rx).await, TunnelMessage::Data { channel, .. } if channel == "sftp")
        );

        hub.dispatch(
            TunnelMessage::Upload {
                channel: "sftp".into(),
                path: "new.txt".into(),
                data: base64::engine::general_purpose::STANDARD.encode(b"hi"),
            },
            &out,
        );
        assert!(
            matches!(recv(&mut rx).await, TunnelMessage::Result { channel, .. } if channel == "sftp")
        );

        hub.dispatch(
            TunnelMessage::Upload {
                channel: "sftp".into(),
                path: "bad.txt".into(),
                data: "not base64!!".into(),
            },
            &out,
        );
        assert!(expect_error(&mut rx).await.contains("文件数据无效"));

        hub.dispatch(
            TunnelMessage::List {
                channel: "sftp".into(),
                path: "/missing".into(),
                token: String::new(),
            },
            &out,
        );
        assert!(expect_error(&mut rx).await.contains("SFTP"));
    }

    #[tokio::test]
    async fn ssh_and_sftp_open_failures_are_sanitized() {
        let address = closed_address().await;
        let (host, port) = split_host_port(&address);
        let (hub, out, mut rx) = harness();
        for kind in ["SSH", "SFTP"] {
            hub.dispatch(open_message("c", kind, &host, json!({"port": port})), &out);
            let message = expect_error(&mut rx).await;
            assert!(!message.is_empty());
            assert!(!message.contains("secret"), "{message}");
        }
        assert_eq!(worker_count(&hub), 0);
    }

    #[tokio::test]
    async fn non_ssh_data_and_resize_are_ignored() {
        let (hub, out, mut rx) = harness();
        hub.dispatch(
            open_message(
                "sql",
                "SQL",
                "ignored",
                json!({"dialect": "sqlite", "path": ":memory:"}),
            ),
            &out,
        );
        assert!(matches!(recv(&mut rx).await, TunnelMessage::Opened { .. }));

        hub.dispatch(
            TunnelMessage::Data {
                channel: "sql".into(),
                data: base64::engine::general_purpose::STANDARD.encode(b"x"),
            },
            &out,
        );
        hub.dispatch(
            TunnelMessage::Resize {
                channel: "sql".into(),
                cols: 10,
                rows: 20,
            },
            &out,
        );
        // A query after the ignored frames proves the worker stayed alive and
        // that neither frame produced a reply.
        hub.dispatch(
            TunnelMessage::Query {
                channel: "sql".into(),
                sql: "SELECT 1".into(),
            },
            &out,
        );
        assert!(matches!(recv(&mut rx).await, TunnelMessage::Result { .. }));

        // Unknown channels drop Data/Resize silently and report errors for
        // request frames.
        hub.dispatch(
            TunnelMessage::Data {
                channel: "missing".into(),
                data: "eA==".into(),
            },
            &out,
        );
        hub.dispatch(
            TunnelMessage::Resize {
                channel: "missing".into(),
                cols: 1,
                rows: 1,
            },
            &out,
        );
        hub.dispatch(
            TunnelMessage::Close {
                channel: "missing".into(),
            },
            &out,
        );
        assert!(rx.try_recv().is_err());

        hub.dispatch(
            TunnelMessage::Query {
                channel: "missing".into(),
                sql: "SELECT 1".into(),
            },
            &out,
        );
        assert!(expect_error(&mut rx).await.contains("资源通道不存在"));
    }

    #[tokio::test]
    async fn slow_channel_does_not_block_other_channels() {
        let slow_endpoint = http_stub(vec![HttpReply {
            delay: Duration::from_millis(600),
            ..HttpReply::ok(json!({"meta": [{"name": "slow"}], "data": [{"slow": 1}]}).to_string())
        }])
        .await;
        let (hub, out, mut rx) = harness();
        hub.dispatch(
            open_message(
                "slow",
                "SQL",
                "ignored",
                json!({"dialect": "clickhouse", "endpoint": slow_endpoint}),
            ),
            &out,
        );
        hub.dispatch(
            open_message(
                "fast",
                "SQL",
                "ignored",
                json!({"dialect": "sqlite", "path": ":memory:"}),
            ),
            &out,
        );
        let mut opened = Vec::new();
        for _ in 0..2 {
            let frame = recv_frame(&mut rx).await;
            assert_eq!(frame["type"], "opened");
            opened.push(frame["channel"].as_str().unwrap().to_string());
        }
        opened.sort();
        assert_eq!(opened, vec!["fast", "slow"]);

        let started = Instant::now();
        hub.dispatch(
            TunnelMessage::Query {
                channel: "slow".into(),
                sql: "SELECT slow".into(),
            },
            &out,
        );
        hub.dispatch(
            TunnelMessage::Query {
                channel: "fast".into(),
                sql: "SELECT 1".into(),
            },
            &out,
        );

        let first = recv_frame(&mut rx).await;
        let elapsed = started.elapsed();
        assert_eq!(first["type"], "result");
        assert_eq!(first["channel"], "fast");
        assert_eq!(first["data"]["rows"], json!([[1]]));
        assert!(
            elapsed < Duration::from_millis(500),
            "fast channel waited {elapsed:?} for the slow one"
        );

        let second = recv_frame(&mut rx).await;
        assert_eq!(second["type"], "result");
        assert_eq!(second["channel"], "slow");
        assert_eq!(second["data"]["rows"], json!([[1]]));
    }

    #[tokio::test]
    async fn opening_an_existing_channel_replaces_the_worker() {
        let (hub, out, mut rx) = harness();
        hub.dispatch(
            open_message(
                "c",
                "SQL",
                "ignored",
                json!({"dialect": "sqlite", "path": ":memory:"}),
            ),
            &out,
        );
        assert!(matches!(recv(&mut rx).await, TunnelMessage::Opened { .. }));
        hub.dispatch(
            open_message(
                "c",
                "SQL",
                "ignored",
                json!({"dialect": "sqlite", "path": ":memory:"}),
            ),
            &out,
        );
        assert!(matches!(recv(&mut rx).await, TunnelMessage::Opened { .. }));
        assert_eq!(worker_count(&hub), 1);
        hub.dispatch(
            TunnelMessage::Query {
                channel: "c".into(),
                sql: "SELECT 2".into(),
            },
            &out,
        );
        assert!(matches!(recv(&mut rx).await, TunnelMessage::Result { .. }));
    }

    #[tokio::test]
    async fn close_all_drops_workers_without_panicking() {
        let (hub, out, mut rx) = harness();
        hub.dispatch(
            open_message(
                "c",
                "SQL",
                "ignored",
                json!({"dialect": "sqlite", "path": ":memory:"}),
            ),
            &out,
        );
        assert!(matches!(recv(&mut rx).await, TunnelMessage::Opened { .. }));
        hub.close_all();
        assert_eq!(worker_count(&hub), 0);
        hub.dispatch(
            TunnelMessage::Query {
                channel: "c".into(),
                sql: "SELECT 1".into(),
            },
            &out,
        );
        assert!(expect_error(&mut rx).await.contains("资源通道不存在"));
    }

    #[tokio::test]
    async fn send_errors_tolerate_a_closed_writer() {
        let (dead_out, dead_rx) = mpsc::unbounded_channel();
        drop(dead_rx);
        send_error(&dead_out, "c", "secret", "error".into());
    }

    #[tokio::test]
    async fn run_tunnel_connects_processes_and_cleans_up() {
        let key = KeyPair::from_bytes([1u8; 32]);
        let address = closed_address().await;
        assert!(connect_once(&format!("http://{address}"), &key)
            .await
            .is_err());
        assert!(connect_once("not a url", &key).await.is_err());

        let stub = ssh_stub::start(SshStubOptions::default()).await;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ws_port = listener.local_addr().unwrap().port();
        let open = serde_json::to_string(&open_message(
            "ssh",
            "SSH",
            "127.0.0.1",
            json!({"port": stub.port}),
        ))
        .unwrap();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            socket
                .send(tokio_tungstenite::tungstenite::Message::Text(open.into()))
                .await
                .unwrap();
            socket
                .send(tokio_tungstenite::tungstenite::Message::Text("{bad".into()))
                .await
                .unwrap();
            socket
                .send(tokio_tungstenite::tungstenite::Message::Ping(
                    vec![1].into(),
                ))
                .await
                .unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            let _ = socket.close(None).await;
        });
        connect_once(&format!("http://127.0.0.1:{ws_port}"), &key)
            .await
            .unwrap();

        // The retry loop tolerates a hub that keeps rejecting connections.
        let closed = closed_address().await;
        let handle = tokio::spawn(run_tunnel_loop(format!("http://{closed}"), key.clone()));
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        handle.abort();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            let _ = socket.close(None).await;
        });
        let handle = tokio::spawn(run_tunnel_loop(format!("http://127.0.0.1:{port}"), key));
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        handle.abort();
    }
}
