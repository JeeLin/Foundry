//! Resource workbench connectors shared by the Hub and nodes. The Hub runs
//! them locally for global resources; nodes run them inside the private network
//! for environment-scoped resources. Errors are sanitized before they leave the
//! connector so credentials never reach the browser.

pub mod redis;
pub mod s3;
pub mod sftp;
pub mod sql;
pub mod ssh;
#[cfg(any(test, feature = "test-support"))]
pub mod ssh_stub;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

use base64::Engine;
use protocol::TunnelMessage;
use serde::Deserialize;
use tokio::sync::mpsc;

pub const MAX_TRANSFER_BYTES: usize = 10 * 1024 * 1024;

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
pub async fn read_response_limited(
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

pub fn sanitize(message: &str, secret: &str) -> String {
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
        command: mpsc::UnboundedSender<ssh::SshCommand>,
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
#[derive(Debug)]
pub enum WorkerSpec {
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

/// Builds the connector spec for a resource kind. Shared by the node tunnel
/// and the Hub-local path so both accept exactly the same resource kinds.
pub fn worker_spec(
    kind: &str,
    host: String,
    config: ResourceConfig,
    username: String,
    credential: String,
) -> Result<WorkerSpec, String> {
    match kind.trim() {
        "SQL" => Ok(WorkerSpec::Sql {
            host,
            config,
            username,
            secret: credential,
        }),
        "S3" => Ok(WorkerSpec::S3 {
            host,
            config,
            access_key: username,
            secret: credential,
        }),
        "REDIS" => Ok(WorkerSpec::Redis {
            host,
            config,
            username,
            secret: credential,
        }),
        "SSH" => Ok(WorkerSpec::Ssh {
            host,
            port: config.port_or(22),
            username,
            credential: credential.clone(),
            auth_mode: config.auth_mode,
            host_key_fingerprint: config.host_key_fingerprint,
            secret: credential,
        }),
        "SFTP" => Ok(WorkerSpec::Sftp {
            host,
            port: config.port_or(22),
            username,
            credential: credential.clone(),
            auth_mode: config.auth_mode,
            host_key_fingerprint: config.host_key_fingerprint,
            secret: credential,
        }),
        other => Err(format!("不支持的资源类型: {other}")),
    }
}

/// Requests routed to one channel worker. The channel id is implied by the
/// worker's slot, so workers never need to filter by id.
#[derive(Debug)]
pub enum WorkerMessage {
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

/// Runs one channel worker until it is closed. The caller spawns this task and
/// owns the slot bookkeeping.
pub async fn run_worker(
    spec: WorkerSpec,
    channel: String,
    mut rx: mpsc::UnboundedReceiver<WorkerMessage>,
    out: mpsc::UnboundedSender<TunnelMessage>,
) {
    let secret = spec.secret().to_string();
    let mut active = match open_active(spec, &out, &channel).await {
        Ok(active) => active,
        Err(error) => {
            send_error(&out, &channel, &secret, error);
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
        if let Err(error) = command.send(ssh::SshCommand::Close) {
            tracing::debug!(%error, "failed to send ssh close");
        }
    }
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
                    if let Err(error) = command.send(ssh::SshCommand::Data(bytes)) {
                        tracing::debug!(%error, "failed to send ssh input");
                    }
                }
            }
            true
        }
        WorkerMessage::Resize { cols, rows } => {
            if let ActiveChannel::Ssh { command, .. } = active {
                if let Err(error) = command.send(ssh::SshCommand::Resize(cols, rows)) {
                    tracing::debug!(%error, "failed to send ssh resize");
                }
            }
            true
        }
        WorkerMessage::Close => false,
    }
}

pub fn send_message(out: &mpsc::UnboundedSender<TunnelMessage>, message: TunnelMessage) {
    if let Err(error) = out.send(message) {
        tracing::debug!(%error, "failed to send workbench frame");
    }
}

pub fn send_error(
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
