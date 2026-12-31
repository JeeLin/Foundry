//! Resource workbench: browser APIs, node selection and the outbound node
//! tunnel that carries resource channels. Credentials are decrypted only here
//! and forwarded over the node tunnel; they never reach the browser or audit.

use crate::api::AppError;
use crate::auth::unix_seconds;
use crate::environments::{normalize_resource_kind, EnvironmentState};
use crate::history::record_audit;
use crate::runtime::{online, RuntimeState};
use axum::extract::ws::{Message, WebSocket};
use axum::extract::{Query, State, WebSocketUpgrade};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use protocol::TunnelMessage;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Mutex, Notify};

#[cfg(not(test))]
const CHANNEL_OPEN_TIMEOUT: Duration = Duration::from_secs(10);
#[cfg(test)]
const CHANNEL_OPEN_TIMEOUT: Duration = Duration::from_millis(50);
#[cfg(not(test))]
const CHANNEL_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
#[cfg(test)]
const CHANNEL_REQUEST_TIMEOUT: Duration = Duration::from_millis(50);
static NEXT_TUNNEL: AtomicU64 = AtomicU64::new(1);

struct TunnelEntry {
    sender: mpsc::UnboundedSender<TunnelMessage>,
    id: u64,
}

struct ChannelEntry {
    node: String,
    kind: String,
    inbox: Arc<Inbox>,
    local: Option<mpsc::UnboundedSender<fd_workbench::WorkerMessage>>,
}

/// Unbounded message queue for one workbench channel. The node tunnel never
/// blocks on a slow browser request: replies are queued and a waiting request
/// is woken when one arrives. `pop` is cancel-safe because messages stay in
/// the queue until a caller actually takes them.
#[derive(Debug, Default)]
struct Inbox {
    queue: Mutex<VecDeque<TunnelMessage>>,
    notify: Notify,
}

impl Inbox {
    async fn push(&self, message: TunnelMessage) {
        self.queue.lock().await.push_back(message);
        self.notify.notify_one();
    }

    async fn pop(&self) -> TunnelMessage {
        loop {
            let notified = self.notify.notified();
            if let Some(message) = self.queue.lock().await.pop_front() {
                return message;
            }
            notified.await;
        }
    }
}

/// Shared registry of node tunnels and workbench channels. A node opens one
/// outbound WebSocket; channels are multiplexed over it by id.
#[derive(Clone, Default)]
pub struct TunnelHub {
    inner: Arc<Mutex<TunnelInner>>,
}

#[derive(Default)]
struct TunnelInner {
    tunnels: HashMap<String, TunnelEntry>,
    channels: HashMap<String, ChannelEntry>,
}

/// A channel receiver handed to one HTTP request (SQL / S3 / SFTP / Redis) or
/// to the SSH WebSocket bridge.
#[derive(Clone, Debug)]
pub struct ChannelHandle {
    pub node: String,
    pub kind: String,
    inbox: Arc<Inbox>,
    local: Option<mpsc::UnboundedSender<fd_workbench::WorkerMessage>>,
}

impl TunnelHub {
    pub async fn attach(&self, node: String, socket: WebSocket) {
        let (mut sink, mut stream) = socket.split();
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<TunnelMessage>();
        let generation = NEXT_TUNNEL.fetch_add(1, Ordering::SeqCst);
        let stale = {
            let mut inner = self.inner.lock().await;
            inner.tunnels.insert(
                node.clone(),
                TunnelEntry {
                    sender: out_tx,
                    id: generation,
                },
            );
            Self::take_node_channels(&mut inner, &node)
        };
        for (id, channel) in stale {
            channel
                .inbox
                .push(TunnelMessage::Error {
                    channel: id,
                    message: "节点重新连接，通道已关闭".to_string(),
                })
                .await;
        }
        let _writer = tokio::spawn(async move {
            while let Some(message) = out_rx.recv().await {
                let text = serde_json::to_string(&message).unwrap_or_default();
                #[rustfmt::skip]
                if sink.send(Message::Text(text)).await.is_err() { break; };
            }
            #[rustfmt::skip]
            if let Err(error) = sink.close().await { tracing::debug!(%error, "tunnel sink close failed"); };
        });
        let hub = self.clone();
        tokio::spawn(async move {
            while let Some(message) = stream.next().await {
                match message {
                    Ok(Message::Text(text)) => {
                        if let Ok(message) = serde_json::from_str::<TunnelMessage>(&text) {
                            hub.route(message).await;
                        }
                    }
                    Ok(Message::Close(_)) | Err(_) => break,
                    _ => {}
                }
            }
            hub.detach(&node, generation).await;
        });
    }

    fn take_node_channels(inner: &mut TunnelInner, node: &str) -> Vec<(String, ChannelEntry)> {
        let ids: Vec<String> = inner
            .channels
            .iter()
            .filter(|(_, channel)| channel.node == node)
            .map(|(id, _)| id.clone())
            .collect();
        ids.into_iter()
            .filter_map(|id| inner.channels.remove(&id).map(|entry| (id, entry)))
            .collect()
    }

    async fn detach(&self, node: &str, generation: u64) {
        let mut inner = self.inner.lock().await;
        let current = inner.tunnels.get(node).map(|entry| entry.id == generation);
        if current != Some(true) {
            return;
        }
        inner.tunnels.remove(node);
        let stale = Self::take_node_channels(&mut inner, node);
        drop(inner);
        for (id, channel) in stale {
            channel
                .inbox
                .push(TunnelMessage::Error {
                    channel: id,
                    message: "节点隧道已断开".to_string(),
                })
                .await;
        }
    }

    async fn route(&self, message: TunnelMessage) {
        let channel_id = tunnel_channel_id(&message).to_string();
        let sender = {
            let inner = self.inner.lock().await;
            inner
                .channels
                .get(&channel_id)
                .map(|channel| channel.inbox.clone())
        };
        if let Some(sender) = sender {
            sender.push(message).await;
        }
    }

    pub async fn has_tunnel(&self, node: &str) -> bool {
        self.inner.lock().await.tunnels.contains_key(node)
    }

    pub async fn open_local_channel(
        &self,
        kind: String,
        host: String,
        config: serde_json::Value,
        username: String,
        credential: String,
    ) -> Result<(String, ChannelHandle), AppError> {
        let parsed: fd_workbench::ResourceConfig = serde_json::from_value(config)
            .map_err(|error| AppError::InvalidRequest(format!("资源配置无效: {error}")))?;
        let spec = local_worker_spec(kind.trim(), host, parsed, username, credential)?;
        let channel_id = hex::encode(rand::random::<[u8; 12]>());
        let inbox = Arc::new(Inbox::default());
        let (out_tx, mut out_rx) = mpsc::unbounded_channel();
        let forward = inbox.clone();
        tokio::spawn(async move {
            while let Some(message) = out_rx.recv().await {
                forward.push(message).await;
            }
        });
        let (tx, rx) = mpsc::unbounded_channel();
        {
            let mut inner = self.inner.lock().await;
            inner.channels.insert(
                channel_id.clone(),
                ChannelEntry {
                    node: "hub".to_string(),
                    kind: kind.clone(),
                    inbox: inbox.clone(),
                    local: Some(tx.clone()),
                },
            );
        }
        tokio::spawn(fd_workbench::run_worker(
            spec,
            channel_id.clone(),
            rx,
            out_tx,
        ));
        let outcome = tokio::time::timeout(CHANNEL_OPEN_TIMEOUT, inbox.pop()).await;
        let handle = ChannelHandle {
            node: "hub".to_string(),
            kind,
            inbox,
            local: Some(tx),
        };
        match outcome {
            Ok(TunnelMessage::Opened { .. }) => Ok((channel_id, handle)),
            Ok(TunnelMessage::Error { message, .. }) => {
                self.remove_channel(&channel_id).await;
                Err(AppError::InvalidRequest(message))
            }
            Ok(_) | Err(_) => {
                self.remove_channel(&channel_id).await;
                Err(AppError::InvalidRequest("连接器响应超时".to_string()))
            }
        }
    }

    pub async fn send_to_channel(
        &self,
        channel: &ChannelHandle,
        message: TunnelMessage,
    ) -> Result<(), AppError> {
        if let Some(sender) = &channel.local {
            let worker = local_worker_message(message)?;
            sender
                .send(worker)
                .map_err(|_| AppError::InvalidRequest("资源通道已关闭".to_string()))
        } else {
            self.send(&channel.node, message).await
        }
    }

    pub async fn channel(&self, channel_id: &str) -> Option<ChannelHandle> {
        let inner = self.inner.lock().await;
        let channel = inner.channels.get(channel_id)?;
        Some(ChannelHandle {
            node: channel.node.clone(),
            kind: channel.kind.clone(),
            inbox: channel.inbox.clone(),
            local: channel.local.clone(),
        })
    }

    pub async fn send(&self, node: &str, message: TunnelMessage) -> Result<(), AppError> {
        let sender = {
            let inner = self.inner.lock().await;
            inner.tunnels.get(node).map(|entry| entry.sender.clone())
        };
        let Some(sender) = sender else {
            return Err(AppError::InvalidRequest("节点隧道未连接".to_string()));
        };
        sender
            .send(message)
            .map_err(|_| AppError::InvalidRequest("节点隧道已断开".to_string()))
    }

    pub async fn remove_channel(&self, channel_id: &str) {
        let mut inner = self.inner.lock().await;
        inner.channels.remove(channel_id);
    }

    pub async fn open_channel(
        &self,
        node: String,
        kind: String,
        host: String,
        config: serde_json::Value,
        username: String,
        credential: String,
    ) -> Result<(String, ChannelHandle), AppError> {
        let channel_id = hex::encode(rand::random::<[u8; 12]>());
        let inbox = Arc::new(Inbox::default());
        {
            let mut inner = self.inner.lock().await;
            if !inner.tunnels.contains_key(&node) {
                return Err(AppError::InvalidRequest("节点隧道未连接".to_string()));
            }
            inner.channels.insert(
                channel_id.clone(),
                ChannelEntry {
                    node: node.clone(),
                    kind: kind.clone(),
                    inbox: inbox.clone(),
                    local: None,
                },
            );
        }
        let open = TunnelMessage::Open {
            channel: channel_id.clone(),
            kind: kind.clone(),
            host,
            config,
            username,
            credential,
        };
        if let Err(error) = self.send(&node, open).await {
            self.remove_channel(&channel_id).await;
            return Err(error);
        }
        let outcome = tokio::time::timeout(CHANNEL_OPEN_TIMEOUT, inbox.pop()).await;
        let handle = ChannelHandle {
            node,
            kind,
            inbox,
            local: None,
        };
        match outcome {
            Ok(TunnelMessage::Opened { .. }) => Ok((channel_id, handle)),
            Ok(TunnelMessage::Error { message, .. }) => {
                self.remove_channel(&channel_id).await;
                Err(AppError::InvalidRequest(message))
            }
            Ok(_) => {
                self.remove_channel(&channel_id).await;
                Err(AppError::InvalidRequest("节点返回了意外响应".to_string()))
            }
            Err(_) => {
                self.remove_channel(&channel_id).await;
                Err(AppError::InvalidRequest("节点响应超时".to_string()))
            }
        }
    }

    pub async fn request(
        &self,
        channel: &ChannelHandle,
        message: TunnelMessage,
    ) -> Result<TunnelMessage, AppError> {
        self.send_to_channel(channel, message).await?;
        match tokio::time::timeout(CHANNEL_REQUEST_TIMEOUT, channel.inbox.pop()).await {
            Ok(reply) => Ok(reply),
            Err(_) => Err(AppError::InvalidRequest("节点响应超时".to_string())),
        }
    }

    #[cfg(test)]
    pub async fn register_test_tunnel(&self, node: &str) -> mpsc::UnboundedReceiver<TunnelMessage> {
        let (sender, receiver) = mpsc::unbounded_channel();
        let mut inner = self.inner.lock().await;
        inner.tunnels.insert(
            node.to_string(),
            TunnelEntry {
                sender,
                id: NEXT_TUNNEL.fetch_add(1, Ordering::SeqCst),
            },
        );
        receiver
    }
}

fn tunnel_channel_id(message: &TunnelMessage) -> &str {
    match message {
        TunnelMessage::Open { channel, .. }
        | TunnelMessage::Opened { channel }
        | TunnelMessage::Query { channel, .. }
        | TunnelMessage::List { channel, .. }
        | TunnelMessage::Download { channel, .. }
        | TunnelMessage::Upload { channel, .. }
        | TunnelMessage::RedisKeys { channel, .. }
        | TunnelMessage::RedisGet { channel, .. }
        | TunnelMessage::Result { channel, .. }
        | TunnelMessage::Data { channel, .. }
        | TunnelMessage::Resize { channel, .. }
        | TunnelMessage::Close { channel }
        | TunnelMessage::Error { channel, .. } => channel,
    }
}

#[derive(Clone)]
pub struct WorkbenchState {
    runtime: RuntimeState,
    environments: EnvironmentState,
}

impl WorkbenchState {
    pub fn new(runtime: RuntimeState, environments: EnvironmentState) -> Self {
        Self {
            runtime,
            environments,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct OpenRequest {
    pub environment: String,
    pub resource_id: u64,
    #[serde(default)]
    pub node: String,
    #[serde(default)]
    pub session_id: String,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct OpenResponse {
    pub channel_id: String,
    pub kind: String,
    pub node: String,
}

#[derive(Debug, Deserialize)]
pub struct QueryRequest {
    pub channel_id: String,
    pub sql: String,
}

#[derive(Debug, Deserialize)]
pub struct ChannelRequest {
    pub channel_id: String,
}

#[derive(Debug, Deserialize)]
pub struct ListRequest {
    pub channel_id: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub prefix: String,
}

#[derive(Debug, Deserialize)]
pub struct PathRequest {
    pub channel_id: String,
    pub path: String,
}

#[derive(Debug, Deserialize)]
pub struct UploadRequest {
    pub channel_id: String,
    pub path: String,
    pub data: String,
}

#[derive(Debug, Deserialize)]
pub struct RedisKeysRequest {
    pub channel_id: String,
    #[serde(default)]
    pub pattern: String,
}

#[derive(Debug, Deserialize)]
pub struct RedisGetRequest {
    pub channel_id: String,
    pub key: String,
}

fn external_error(error: impl std::fmt::Display) -> AppError {
    AppError::InvalidRequest(error.to_string())
}

fn reply_result(reply: TunnelMessage) -> Result<serde_json::Value, AppError> {
    match reply {
        TunnelMessage::Result { data, .. } => Ok(data),
        TunnelMessage::Error { message, .. } => Err(AppError::InvalidRequest(message)),
        _ => Err(AppError::InvalidRequest("节点返回了意外响应".to_string())),
    }
}

fn reply_data(reply: TunnelMessage) -> Result<String, AppError> {
    match reply {
        TunnelMessage::Data { data, .. } => Ok(data),
        TunnelMessage::Error { message, .. } => Err(AppError::InvalidRequest(message)),
        _ => Err(AppError::InvalidRequest("节点返回了意外响应".to_string())),
    }
}

async fn audit(state: &WorkbenchState, object: &str, action: &str, result: &str, detail: &str) {
    let mut connection = match state.runtime.pool().acquire().await {
        Ok(connection) => connection,
        Err(error) => {
            tracing::warn!(%error, "workbench audit connection failed");
            return;
        }
    };
    if let Err(error) = record_audit(&mut connection, object, action, "页面", result, detail).await
    {
        tracing::warn!(%error, "workbench audit write failed");
    }
}

async fn node_online_in_environment(
    state: &WorkbenchState,
    environment: &str,
    node: &str,
) -> Result<(), AppError> {
    let row: Option<(i64, String)> =
        sqlx::query_as("SELECT last_seen, environment FROM nodes WHERE name = ?1")
            .bind(node)
            .fetch_optional(state.runtime.pool())
            .await?;
    let Some((last_seen, node_environment)) = row else {
        return Err(AppError::InvalidRequest(format!("节点 {node} 不存在")));
    };
    if node_environment != environment {
        return Err(AppError::InvalidRequest(format!(
            "节点 {node} 不属于该环境"
        )));
    }
    if !online(last_seen.max(0) as u64, unix_seconds() as u64) {
        return Err(AppError::InvalidRequest(format!("节点 {node} 不在线")));
    }
    Ok(())
}

async fn select_node(
    state: &WorkbenchState,
    environment: &str,
    bound_node: &str,
    requested_node: &str,
    session_id: &str,
) -> Result<String, AppError> {
    if !bound_node.trim().is_empty() {
        let node = bound_node.trim().to_string();
        node_online_in_environment(state, environment, &node).await?;
        return Ok(node);
    }
    if !requested_node.trim().is_empty() {
        let node = requested_node.trim().to_string();
        node_online_in_environment(state, environment, &node).await?;
        return Ok(node);
    }
    if !session_id.trim().is_empty() {
        let row: Option<(String, String, String)> =
            sqlx::query_as("SELECT environment, fd_node_id, node FROM chat_sessions WHERE id = ?1")
                .bind(session_id)
                .fetch_optional(state.runtime.pool())
                .await?;
        let Some((session_environment, fd_node_id, node)) = row else {
            return Err(AppError::InvalidRequest("会话不存在".to_string()));
        };
        if session_environment != environment {
            return Err(AppError::InvalidRequest(
                "会话与资源不在同一环境".to_string(),
            ));
        }
        let node = if fd_node_id.trim().is_empty() {
            node.trim().to_string()
        } else {
            fd_node_id.trim().to_string()
        };
        if node.is_empty() {
            return Err(AppError::InvalidRequest("会话没有执行节点".to_string()));
        }
        node_online_in_environment(state, environment, &node).await?;
        return Ok(node);
    }
    let rows: Vec<(String, i64)> =
        sqlx::query_as("SELECT name, last_seen FROM nodes WHERE environment = ?1 ORDER BY name")
            .bind(environment)
            .fetch_all(state.runtime.pool())
            .await?;
    let now = unix_seconds() as u64;
    let mut any_online = false;
    for (name, last_seen) in rows {
        if !online(last_seen.max(0) as u64, now) {
            continue;
        }
        any_online = true;
        if state.runtime.tunnels().has_tunnel(&name).await {
            return Ok(name);
        }
    }
    if any_online {
        Err(AppError::InvalidRequest("节点隧道未连接".to_string()))
    } else {
        Err(AppError::InvalidRequest("环境内没有在线节点".to_string()))
    }
}

const LOCAL_NODE: &str = "hub";

fn local_worker_spec(
    kind: &str,
    host: String,
    config: fd_workbench::ResourceConfig,
    username: String,
    credential: String,
) -> Result<fd_workbench::WorkerSpec, AppError> {
    fd_workbench::worker_spec(kind, host, config, username, credential)
        .map_err(AppError::InvalidRequest)
}

fn local_worker_message(message: TunnelMessage) -> Result<fd_workbench::WorkerMessage, AppError> {
    match message {
        TunnelMessage::Query { sql, .. } => Ok(fd_workbench::WorkerMessage::Query { sql }),
        TunnelMessage::List { path, token, .. } => {
            Ok(fd_workbench::WorkerMessage::List { path, token })
        }
        TunnelMessage::Download { path, .. } => Ok(fd_workbench::WorkerMessage::Download { path }),
        TunnelMessage::Upload { path, data, .. } => {
            Ok(fd_workbench::WorkerMessage::Upload { path, data })
        }
        TunnelMessage::RedisKeys { pattern, .. } => {
            Ok(fd_workbench::WorkerMessage::RedisKeys { pattern })
        }
        TunnelMessage::RedisGet { key, .. } => Ok(fd_workbench::WorkerMessage::RedisGet { key }),
        TunnelMessage::Data { data, .. } => Ok(fd_workbench::WorkerMessage::Data { data }),
        TunnelMessage::Resize { cols, rows, .. } => {
            Ok(fd_workbench::WorkerMessage::Resize { cols, rows })
        }
        TunnelMessage::Close { .. } => Ok(fd_workbench::WorkerMessage::Close),
        _ => Err(AppError::InvalidRequest("不支持的工作台请求".to_string())),
    }
}

pub async fn open(
    State(state): State<WorkbenchState>,
    Json(request): Json<OpenRequest>,
) -> Result<Json<OpenResponse>, AppError> {
    let (resource, credential) = state
        .environments
        .workbench_resource(&request.environment, request.resource_id)
        .await?;
    let mut config = resource.fd_config.clone();
    let kind = normalize_resource_kind(&resource.fd_kind, &mut config)?;
    let (channel_id, node) = if request.environment.is_empty() {
        let (channel_id, _) = state
            .runtime
            .tunnels()
            .open_local_channel(
                kind.clone(),
                resource.address.clone(),
                config,
                resource.fd_username.clone(),
                credential,
            )
            .await
            .map_err(|error| {
                tracing::debug!(%error, "workbench local open failed");
                error
            })?;
        (channel_id, LOCAL_NODE.to_string())
    } else {
        let node = select_node(
            &state,
            &request.environment,
            &resource.fd_node,
            &request.node,
            &request.session_id,
        )
        .await?;
        let (channel_id, _) = state
            .runtime
            .tunnels()
            .open_channel(
                node.clone(),
                kind.clone(),
                resource.address.clone(),
                config,
                resource.fd_username.clone(),
                credential,
            )
            .await
            .map_err(|error| {
                tracing::debug!(%error, "workbench open failed");
                error
            })?;
        (channel_id, node)
    };
    audit(
        &state,
        &resource.name,
        "workbench/open",
        "成功",
        &format!("channel={channel_id} node={node}"),
    )
    .await;
    Ok(Json(OpenResponse {
        channel_id,
        kind,
        node,
    }))
}

pub async fn channel_for(
    state: &WorkbenchState,
    channel_id: &str,
    expected: &str,
) -> Result<ChannelHandle, AppError> {
    let channel = state
        .runtime
        .tunnels()
        .channel(channel_id)
        .await
        .ok_or_else(|| AppError::InvalidRequest("工作台通道不存在".to_string()))?;
    if channel.kind != expected {
        return Err(AppError::InvalidRequest(format!(
            "该通道不是 {expected} 资源"
        )));
    }
    Ok(channel)
}

pub async fn sql_query(
    State(state): State<WorkbenchState>,
    Json(request): Json<QueryRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    let channel = channel_for(&state, &request.channel_id, protocol::RESOURCE_KIND_SQL).await?;
    let data = reply_result(
        state
            .runtime
            .tunnels()
            .request(
                &channel,
                TunnelMessage::Query {
                    channel: request.channel_id.clone(),
                    sql: request.sql.clone(),
                },
            )
            .await?,
    )?;
    audit(
        &state,
        &request.channel_id,
        "workbench/sql",
        "成功",
        &format!("sql_len={}", request.sql.len()),
    )
    .await;
    Ok(Json(data))
}

pub async fn s3_objects(
    State(state): State<WorkbenchState>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<serde_json::Value>, AppError> {
    let channel_id = query
        .get("channel_id")
        .cloned()
        .ok_or_else(|| AppError::InvalidRequest("channel_id is required".to_string()))?;
    let channel = channel_for(&state, &channel_id, protocol::RESOURCE_KIND_S3).await?;
    let prefix = query.get("prefix").cloned().unwrap_or_default();
    let token = query.get("token").cloned().unwrap_or_default();
    let data = reply_result(
        state
            .runtime
            .tunnels()
            .request(
                &channel,
                TunnelMessage::List {
                    channel: channel_id.clone(),
                    path: prefix,
                    token,
                },
            )
            .await?,
    )?;
    audit(&state, &channel_id, "workbench/s3", "成功", "list").await;
    Ok(Json(data))
}

pub async fn s3_download(
    State(state): State<WorkbenchState>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, AppError> {
    let channel_id = query
        .get("channel_id")
        .cloned()
        .ok_or_else(|| AppError::InvalidRequest("channel_id is required".to_string()))?;
    let key = query
        .get("key")
        .cloned()
        .ok_or_else(|| AppError::InvalidRequest("key is required".to_string()))?;
    let channel = channel_for(&state, &channel_id, protocol::RESOURCE_KIND_S3).await?;
    let data = reply_data(
        state
            .runtime
            .tunnels()
            .request(
                &channel,
                TunnelMessage::Download {
                    channel: channel_id.clone(),
                    path: key,
                },
            )
            .await?,
    )?;
    audit(&state, &channel_id, "workbench/s3", "成功", "download").await;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.as_bytes())
        .map_err(external_error)?;
    Response::builder()
        .header("content-type", "application/octet-stream")
        .body(axum::body::Body::from(bytes))
        .map_err(external_error)
}

async fn path_op(
    state: &WorkbenchState,
    request: PathRequest,
    expected: &str,
    action: &str,
    download: bool,
) -> Result<serde_json::Value, AppError> {
    let channel = channel_for(state, &request.channel_id, expected).await?;
    let reply = state
        .runtime
        .tunnels()
        .request(
            &channel,
            if download {
                TunnelMessage::Download {
                    channel: request.channel_id.clone(),
                    path: request.path.clone(),
                }
            } else {
                TunnelMessage::List {
                    channel: request.channel_id.clone(),
                    path: request.path.clone(),
                    token: String::new(),
                }
            },
        )
        .await?;
    if download {
        let data = reply_data(reply)?;
        audit(state, &request.channel_id, action, "成功", "download").await;
        Ok(serde_json::json!({ "data": data }))
    } else {
        let data = reply_result(reply)?;
        audit(state, &request.channel_id, action, "成功", "list").await;
        Ok(data)
    }
}

pub async fn sftp_list(
    State(state): State<WorkbenchState>,
    Json(request): Json<ListRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    let path = if request.path.is_empty() {
        request.prefix
    } else {
        request.path
    };
    let data = path_op(
        &state,
        PathRequest {
            channel_id: request.channel_id,
            path,
        },
        protocol::RESOURCE_KIND_SFTP,
        "workbench/sftp",
        false,
    )
    .await?;
    Ok(Json(data))
}

pub async fn sftp_download(
    State(state): State<WorkbenchState>,
    Json(request): Json<PathRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    let data = path_op(
        &state,
        request,
        protocol::RESOURCE_KIND_SFTP,
        "workbench/sftp",
        true,
    )
    .await?;
    Ok(Json(data))
}

pub async fn sftp_upload(
    State(state): State<WorkbenchState>,
    Json(request): Json<UploadRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    let channel = channel_for(&state, &request.channel_id, protocol::RESOURCE_KIND_SFTP).await?;
    let data = reply_result(
        state
            .runtime
            .tunnels()
            .request(
                &channel,
                TunnelMessage::Upload {
                    channel: request.channel_id.clone(),
                    path: request.path.clone(),
                    data: request.data,
                },
            )
            .await?,
    )?;
    audit(
        &state,
        &request.channel_id,
        "workbench/sftp",
        "成功",
        "upload",
    )
    .await;
    Ok(Json(data))
}

pub async fn redis_keys(
    State(state): State<WorkbenchState>,
    Json(request): Json<RedisKeysRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    let channel = channel_for(&state, &request.channel_id, protocol::RESOURCE_KIND_REDIS).await?;
    let data = reply_result(
        state
            .runtime
            .tunnels()
            .request(
                &channel,
                TunnelMessage::RedisKeys {
                    channel: request.channel_id.clone(),
                    pattern: request.pattern,
                },
            )
            .await?,
    )?;
    audit(
        &state,
        &request.channel_id,
        "workbench/redis",
        "成功",
        "keys",
    )
    .await;
    Ok(Json(data))
}

pub async fn redis_get(
    State(state): State<WorkbenchState>,
    Json(request): Json<RedisGetRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    let channel = channel_for(&state, &request.channel_id, protocol::RESOURCE_KIND_REDIS).await?;
    let data = reply_result(
        state
            .runtime
            .tunnels()
            .request(
                &channel,
                TunnelMessage::RedisGet {
                    channel: request.channel_id.clone(),
                    key: request.key,
                },
            )
            .await?,
    )?;
    audit(
        &state,
        &request.channel_id,
        "workbench/redis",
        "成功",
        "get",
    )
    .await;
    Ok(Json(data))
}

pub async fn close(
    State(state): State<WorkbenchState>,
    Json(request): Json<ChannelRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    if let Some(channel) = state.runtime.tunnels().channel(&request.channel_id).await {
        if let Err(error) = state
            .runtime
            .tunnels()
            .send_to_channel(
                &channel,
                TunnelMessage::Close {
                    channel: request.channel_id.clone(),
                },
            )
            .await
        {
            tracing::debug!(%error, "closing workbench channel failed");
        }
    }
    state
        .runtime
        .tunnels()
        .remove_channel(&request.channel_id)
        .await;
    audit(&state, &request.channel_id, "workbench/close", "成功", "").await;
    Ok(Json(serde_json::json!({ "ok": true })))
}

pub async fn ssh_ws(
    ws: WebSocketUpgrade,
    State(state): State<WorkbenchState>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<impl IntoResponse, AppError> {
    let channel_id = query
        .get("channel_id")
        .cloned()
        .ok_or_else(|| AppError::InvalidRequest("channel_id is required".to_string()))?;
    let channel = channel_for(&state, &channel_id, protocol::RESOURCE_KIND_SSH).await?;
    Ok(ws.on_upgrade(move |socket| async move {
        bridge_ssh(state, channel_id, channel, socket).await;
    }))
}

async fn bridge_ssh(
    state: WorkbenchState,
    channel_id: String,
    channel: ChannelHandle,
    socket: WebSocket,
) {
    let (mut sink, mut stream) = socket.split();
    let tunnels = state.runtime.tunnels().clone();
    let channel_handle = channel.clone();
    loop {
        tokio::select! {
            message = stream.next() => {
                match message {
                    Some(Ok(Message::Binary(data))) => {
                        let encoded = base64::engine::general_purpose::STANDARD.encode(data);
                        let sent = tunnels
                            .send_to_channel(
                                &channel_handle,
                                TunnelMessage::Data {
                                    channel: channel_id.clone(),
                                    data: encoded,
                                },
                            )
                            .await;
                        if sent.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(command) = serde_json::from_str::<SshInput>(&text) {
                            let (message, closing) = match command {
                                SshInput::Resize { cols, rows } => (
                                    TunnelMessage::Resize {
                                        channel: channel_id.clone(),
                                        cols,
                                        rows,
                                    },
                                    false,
                                ),
                                SshInput::Close => (
                                    TunnelMessage::Close {
                                        channel: channel_id.clone(),
                                    },
                                    true,
                                ),
                            };
                            if tunnels.send_to_channel(&channel_handle, message).await.is_err() {
                                break;
                            }
                            if closing {
                                break;
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    _ => {}
                }
            }
            reply = channel.inbox.pop() => {
                match reply {
                    TunnelMessage::Data { data, .. } => {
                        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data.as_bytes())
                        else {
                            continue;
                        };
                        if sink.send(Message::Binary(bytes)).await.is_err() { break; }
                    }
                    TunnelMessage::Error { message, .. } => {
                        let payload = serde_json::json!({ "type": "error", "message": message });
                        if sink.send(Message::Text(payload.to_string())).await.is_err() { break; }
                        break;
                    }
                    TunnelMessage::Close { .. } => break,
                    _ => {}
                }
            }
        }
    }
    if let Err(error) = tunnels
        .send_to_channel(
            &channel_handle,
            TunnelMessage::Close {
                channel: channel_id.clone(),
            },
        )
        .await
    {
        tracing::debug!(%error, "sending workbench close failed");
    }
    state.runtime.tunnels().remove_channel(&channel_id).await;
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum SshInput {
    Resize { cols: u16, rows: u16 },
    Close,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::{EnvironmentState, ResourceRequest};
    use crate::runtime::RuntimeState;
    use serde_json::json;
    use std::time::Duration;
    use tokio::net::TcpListener;
    use tokio::time::timeout;

    const WAIT: Duration = Duration::from_secs(5);

    fn spawn_server(
        app: axum::Router,
        listener: TcpListener,
    ) -> tokio::task::JoinHandle<Result<(), std::io::Error>> {
        use std::future::IntoFuture;
        tokio::spawn(axum::serve(listener, app).into_future())
    }

    fn frame(value: &TunnelMessage) -> serde_json::Value {
        serde_json::to_value(value).unwrap()
    }

    async fn recv_frame(rx: &mut mpsc::UnboundedReceiver<TunnelMessage>) -> serde_json::Value {
        frame(&timeout(WAIT, rx.recv()).await.unwrap().unwrap())
    }

    async fn inbox_frame(inbox: &Inbox) -> serde_json::Value {
        frame(&timeout(WAIT, inbox.pop()).await.unwrap())
    }

    async fn runtime() -> (RuntimeState, EnvironmentState) {
        let pool = crate::db::open_in_memory().await.unwrap();
        let objects = crate::objects::ObjectStore::with_cipher(
            pool.clone(),
            crate::crypto::CredentialCipher::new(&[9u8; 32]).unwrap(),
        );
        let environments = EnvironmentState::from_pool(pool.clone()).with_cipher(objects.cipher());
        (
            RuntimeState::from_pool(pool).with_cipher(objects.cipher()),
            environments,
        )
    }

    async fn state() -> (WorkbenchState, RuntimeState, EnvironmentState) {
        let (runtime, environments) = runtime().await;
        (
            WorkbenchState::new(runtime.clone(), environments.clone()),
            runtime,
            environments,
        )
    }

    async fn add_node(state: &RuntimeState, name: &str, environment: &str, online: bool) {
        let last_seen = if online {
            unix_seconds()
        } else {
            unix_seconds() - 3600
        };
        sqlx::query(
            "INSERT INTO nodes (name, fingerprint, environment, last_seen) VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(name)
        .bind(format!("fp-{name}"))
        .bind(environment)
        .bind(last_seen)
        .execute(state.pool())
        .await
        .unwrap();
    }

    async fn add_resource(
        environments: &EnvironmentState,
        environment: &str,
        name: &str,
        fd_kind: &str,
        fd_node: &str,
        fd_config: serde_json::Value,
    ) -> u64 {
        environments
            .add_resource(ResourceRequest {
                environment: environment.to_string(),
                name: name.to_string(),
                address: "host".to_string(),
                mcp: false,
                mode: "只读".to_string(),
                fd_sensitive: false,
                fd_session_grants: String::new(),
                fd_kind: fd_kind.to_string(),
                fd_username: "user".to_string(),
                fd_credential_ref: "secret".to_string(),
                fd_config,
                fd_node: fd_node.to_string(),
            })
            .await
            .unwrap()
            .id
    }

    async fn add_session(
        state: &RuntimeState,
        id: &str,
        environment: &str,
        node: &str,
        fd_node_id: &str,
    ) {
        sqlx::query(
            "INSERT INTO chat_sessions (id, title, environment, node, fd_node_id, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, 1, 1)",
        )
        .bind(id)
        .bind(id)
        .bind(environment)
        .bind(node)
        .bind(fd_node_id)
        .execute(state.pool())
        .await
        .unwrap();
    }

    fn open_request(environment: &str, resource_id: u64) -> OpenRequest {
        OpenRequest {
            environment: environment.to_string(),
            resource_id,
            node: String::new(),
            session_id: String::new(),
        }
    }

    async fn audit_entries(state: &WorkbenchState, action: &str) -> Vec<(String, String, String)> {
        sqlx::query_as("SELECT object, action, detail FROM audit WHERE action = ?1 ORDER BY id")
            .bind(action)
            .fetch_all(state.runtime.pool())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn tunnel_hub_tracks_attach_route_and_detach() {
        let hub = TunnelHub::default();
        assert!(!hub.has_tunnel("node").await);
        let mut rx = hub.register_test_tunnel("node").await;
        assert!(hub.has_tunnel("node").await);
        hub.send(
            "node",
            TunnelMessage::Close {
                channel: "c".into(),
            },
        )
        .await
        .unwrap();
        let frame = recv_frame(&mut rx).await;
        assert_eq!(frame["type"], "close");
        assert_eq!(frame["channel"], "c");
        hub.send(
            "missing",
            TunnelMessage::Close {
                channel: "c".into(),
            },
        )
        .await
        .unwrap_err();
        hub.remove_channel("c").await;
        assert!(hub.channel("c").await.is_none());
    }

    #[tokio::test]
    async fn tunnel_hub_open_request_and_timeouts() {
        let hub = TunnelHub::default();
        let mut rx = hub.register_test_tunnel("node").await;
        assert!(hub.has_tunnel("node").await);

        let responder_hub = hub.clone();
        let responder = tokio::spawn(async move {
            let first = recv_frame(&mut rx).await;
            assert_eq!(first["type"], "open");
            assert_eq!(first["kind"], "SQL");
            let channel = first["channel"].as_str().unwrap().to_string();
            responder_hub
                .route(TunnelMessage::Opened {
                    channel: channel.clone(),
                })
                .await;
            let message = recv_frame(&mut rx).await;
            assert_eq!(message["type"], "query");
            responder_hub
                .route(TunnelMessage::Result {
                    channel,
                    data: json!({"ok": true}),
                })
                .await;
            let message = recv_frame(&mut rx).await;
            assert_eq!(message["type"], "close");
        });
        let (channel_id, handle) = hub
            .open_channel(
                "node".to_string(),
                "SQL".to_string(),
                "host".to_string(),
                json!({}),
                "user".to_string(),
                "secret".to_string(),
            )
            .await
            .unwrap();
        assert_eq!(handle.kind, "SQL");
        assert!(hub.channel(&channel_id).await.is_some());
        let reply = hub
            .request(
                &handle,
                TunnelMessage::Query {
                    channel: channel_id.clone(),
                    sql: "SELECT 1".into(),
                },
            )
            .await
            .unwrap();
        assert!(matches!(reply, TunnelMessage::Result { .. }));
        hub.send(
            "node",
            TunnelMessage::Close {
                channel: channel_id.clone(),
            },
        )
        .await
        .unwrap();
        responder.await.unwrap();
        hub.remove_channel(&channel_id).await;
        assert!(hub.channel(&channel_id).await.is_none());
    }

    #[tokio::test]
    async fn tunnel_hub_open_errors_and_timeouts() {
        let hub = TunnelHub::default();
        assert!(hub
            .open_channel(
                "missing".to_string(),
                "SQL".to_string(),
                "host".to_string(),
                json!({}),
                "u".to_string(),
                "s".to_string(),
            )
            .await
            .is_err());

        let mut rx = hub.register_test_tunnel("node").await;
        let responder_hub = hub.clone();
        let responder = tokio::spawn(async move {
            let first = recv_frame(&mut rx).await;
            assert_eq!(first["type"], "open");
            responder_hub
                .route(TunnelMessage::Error {
                    channel: first["channel"].as_str().unwrap().to_string(),
                    message: "boom".to_string(),
                })
                .await;
            let second = recv_frame(&mut rx).await;
            assert_eq!(second["type"], "open");
            responder_hub
                .route(TunnelMessage::Result {
                    channel: second["channel"].as_str().unwrap().to_string(),
                    data: json!({}),
                })
                .await;
            // Third open times out: send nothing.
            let _ = timeout(WAIT, rx.recv()).await.unwrap();
        });
        let error = hub
            .open_channel(
                "node".to_string(),
                "SQL".to_string(),
                "host".to_string(),
                json!({}),
                "u".to_string(),
                "s".to_string(),
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("boom"), "{error}");
        let unexpected = hub
            .open_channel(
                "node".to_string(),
                "SQL".to_string(),
                "host".to_string(),
                json!({}),
                "u".to_string(),
                "s".to_string(),
            )
            .await
            .unwrap_err();
        assert!(unexpected.to_string().contains("意外响应"), "{unexpected}");
        let timeout_error = hub
            .open_channel(
                "node".to_string(),
                "SQL".to_string(),
                "host".to_string(),
                json!({}),
                "u".to_string(),
                "s".to_string(),
            )
            .await
            .unwrap_err();
        assert!(
            timeout_error.to_string().contains("超时"),
            "{timeout_error}"
        );
        responder.await.unwrap();
    }

    #[tokio::test]
    async fn tunnel_hub_request_times_out_and_detach_closes_channels() {
        let hub = TunnelHub::default();
        let _rx = hub.register_test_tunnel("node").await;
        let channel_id = "manual".to_string();
        let handle = ChannelHandle {
            node: "node".to_string(),
            kind: "SQL".to_string(),
            inbox: Arc::new(Inbox::default()),
            local: None,
        };
        let timeout_error = hub
            .request(
                &handle,
                TunnelMessage::Query {
                    channel: channel_id.clone(),
                    sql: "SELECT 1".into(),
                },
            )
            .await
            .unwrap_err();
        assert!(
            timeout_error.to_string().contains("超时"),
            "{timeout_error}"
        );

        hub.detach("node", 0).await;
        assert!(hub.has_tunnel("node").await);
        hub.remove_channel(&channel_id).await;
        assert!(hub.channel(&channel_id).await.is_none());
    }

    #[tokio::test]
    async fn reply_helpers_cover_all_shapes() {
        let data = json!({"rows": [[1]]});
        assert_eq!(
            reply_result(TunnelMessage::Result {
                channel: "c".into(),
                data: data.clone(),
            })
            .unwrap(),
            data
        );
        assert!(reply_result(TunnelMessage::Error {
            channel: "c".into(),
            message: "bad".into(),
        })
        .unwrap_err()
        .to_string()
        .contains("bad"));
        assert!(reply_result(TunnelMessage::Opened {
            channel: "c".into()
        })
        .is_err());
        assert_eq!(
            reply_data(TunnelMessage::Data {
                channel: "c".into(),
                data: "aGk=".into(),
            })
            .unwrap(),
            "aGk="
        );
        assert!(reply_data(TunnelMessage::Error {
            channel: "c".into(),
            message: "bad".into(),
        })
        .is_err());
        assert!(reply_data(TunnelMessage::Opened {
            channel: "c".into()
        })
        .is_err());
    }

    #[tokio::test]
    async fn node_selection_follows_priority_and_reports_errors() {
        let (state, runtime, _environments) = state().await;
        add_node(&runtime, "a", "env", true).await;
        add_node(&runtime, "b", "env", true).await;
        add_node(&runtime, "offline", "env", false).await;
        add_node(&runtime, "other", "other", true).await;
        let rx_a = runtime.tunnels().register_test_tunnel("a").await;
        let rx_b = runtime.tunnels().register_test_tunnel("b").await;

        // Bound node wins over requested node and session.
        assert_eq!(select_node(&state, "env", "a", "b", "").await.unwrap(), "a");
        // Explicit node wins over session.
        add_session(&runtime, "s1", "env", "b", "").await;
        assert_eq!(
            select_node(&state, "env", "", "a", "s1").await.unwrap(),
            "a"
        );
        // Session node is used when nothing else is set.
        assert_eq!(select_node(&state, "env", "", "", "s1").await.unwrap(), "b");
        // fd_node_id overrides node on the session.
        add_session(&runtime, "s2", "env", "b", "a").await;
        assert_eq!(select_node(&state, "env", "", "", "s2").await.unwrap(), "a");
        // Environment default picks the first online node with a tunnel.
        let _ = rx_a;
        let _ = rx_b;
        runtime.tunnels().inner.lock().await.tunnels.remove("a");
        assert_eq!(select_node(&state, "env", "", "", "").await.unwrap(), "b");
        runtime.tunnels().inner.lock().await.tunnels.remove("b");

        assert!(select_node(&state, "env", "offline", "", "")
            .await
            .unwrap_err()
            .to_string()
            .contains("不在线"));
        assert!(select_node(&state, "env", "other", "", "")
            .await
            .unwrap_err()
            .to_string()
            .contains("不属于"));
        assert!(select_node(&state, "env", "missing", "", "")
            .await
            .unwrap_err()
            .to_string()
            .contains("不存在"));
        assert_eq!(select_node(&state, "env", "", "", "s1").await.unwrap(), "b");
        assert!(select_node(&state, "other", "", "", "s1")
            .await
            .unwrap_err()
            .to_string()
            .contains("同一环境"));
        assert!(select_node(&state, "env", "", "", "missing")
            .await
            .unwrap_err()
            .to_string()
            .contains("会话不存在"));
        add_session(&runtime, "s3", "env", "", "").await;
        assert!(select_node(&state, "env", "", "", "s3")
            .await
            .unwrap_err()
            .to_string()
            .contains("没有执行节点"));
        assert!(select_node(&state, "empty", "", "", "")
            .await
            .unwrap_err()
            .to_string()
            .contains("没有在线节点"));
    }

    #[tokio::test]
    async fn channel_for_checks_existence_and_kind() {
        let (state, runtime, _environments) = state().await;
        let mut rx = runtime.tunnels().register_test_tunnel("node").await;
        let responder_runtime = runtime.clone();
        let responder = tokio::spawn(async move {
            let first = recv_frame(&mut rx).await;
            assert_eq!(first["type"], "open");
            responder_runtime
                .tunnels()
                .route(TunnelMessage::Opened {
                    channel: first["channel"].as_str().unwrap().to_string(),
                })
                .await;
        });
        let (channel_id, _) = state
            .runtime
            .tunnels()
            .open_channel(
                "node".to_string(),
                protocol::RESOURCE_KIND_SQL.to_string(),
                "host".to_string(),
                json!({}),
                "u".to_string(),
                "s".to_string(),
            )
            .await
            .unwrap();
        responder.await.unwrap();
        assert!(
            channel_for(&state, &channel_id, protocol::RESOURCE_KIND_SQL)
                .await
                .is_ok()
        );
        assert!(channel_for(&state, &channel_id, protocol::RESOURCE_KIND_S3)
            .await
            .unwrap_err()
            .to_string()
            .contains("不是 S3"));
        assert!(channel_for(&state, "missing", protocol::RESOURCE_KIND_SQL)
            .await
            .unwrap_err()
            .to_string()
            .contains("通道不存在"));
    }

    async fn connect_hub(
        hub: TunnelHub,
    ) -> (
        tokio::task::JoinHandle<Result<(), std::io::Error>>,
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
    ) {
        use axum::routing::get;
        let app = axum::Router::new().route(
            "/attach",
            get({
                let hub = hub.clone();
                move |ws: WebSocketUpgrade| {
                    let hub = hub.clone();
                    async move {
                        ws.on_upgrade(move |socket| async move {
                            hub.attach("node".into(), socket).await
                        })
                    }
                }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = spawn_server(app, listener);
        let (socket, _) = tokio_tungstenite::connect_async(format!("ws://{address}/attach"))
            .await
            .unwrap();
        (server, socket)
    }

    #[tokio::test]
    async fn tunnel_attach_routes_frames_reconnects_and_detaches() {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message as WsMessage;
        let hub = TunnelHub::default();
        let inbox = Arc::new(Inbox::default());
        let stale_id = "stale".to_string();
        {
            let mut inner = hub.inner.lock().await;
            inner.channels.insert(
                stale_id.clone(),
                ChannelEntry {
                    node: "node".to_string(),
                    kind: "SQL".to_string(),
                    inbox: inbox.clone(),
                    local: None,
                },
            );
        }
        let (server, mut socket) = connect_hub(hub.clone()).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(hub.has_tunnel("node").await);
        // Reconnecting closes channels left from the previous tunnel.
        let stale = inbox_frame(&inbox).await;
        assert_eq!(stale["type"], "error");
        assert_eq!(stale["channel"], stale_id);
        assert!(stale["message"].as_str().unwrap().contains("重新连接"));

        // Frames from the node are routed to the matching channel inbox.
        let reply_inbox = Arc::new(Inbox::default());
        {
            let mut inner = hub.inner.lock().await;
            inner.channels.insert(
                "c1".to_string(),
                ChannelEntry {
                    node: "node".to_string(),
                    kind: "SQL".to_string(),
                    inbox: reply_inbox.clone(),
                    local: None,
                },
            );
        }
        socket
            .send(WsMessage::Text(
                serde_json::to_string(&TunnelMessage::Result {
                    channel: "c1".into(),
                    data: json!({"ok": true}),
                })
                .unwrap()
                .into(),
            ))
            .await
            .unwrap();
        let reply = inbox_frame(&reply_inbox).await;
        assert_eq!(reply["type"], "result");
        assert_eq!(reply["channel"], "c1");
        assert_eq!(reply["data"], json!({"ok": true}));
        // Invalid JSON, binary frames and unknown channels are ignored.
        socket
            .send(WsMessage::Text("not json".into()))
            .await
            .unwrap();
        socket
            .send(WsMessage::Binary(vec![1, 2, 3].into()))
            .await
            .unwrap();
        socket.send(WsMessage::Ping(vec![7].into())).await.unwrap();
        let pong = timeout(WAIT, socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(matches!(pong, WsMessage::Pong(_)));
        socket
            .send(WsMessage::Text(
                serde_json::to_string(&TunnelMessage::Result {
                    channel: "unknown".into(),
                    data: json!({}),
                })
                .unwrap()
                .into(),
            ))
            .await
            .unwrap();

        // Messages sent by the Hub arrive at the node socket.
        hub.send(
            "node",
            TunnelMessage::Close {
                channel: "c1".into(),
            },
        )
        .await
        .unwrap();
        let msg = timeout(WAIT, socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(matches!(msg, WsMessage::Text(_)));
        let text = msg.into_text().unwrap();
        let message: TunnelMessage = serde_json::from_str(&text).unwrap();
        assert_eq!(
            message,
            TunnelMessage::Close {
                channel: "c1".into()
            }
        );

        socket.close(None).await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!hub.has_tunnel("node").await);
        // Channels owned by the disconnected node receive an error.
        let disconnected = inbox_frame(&reply_inbox).await;
        assert_eq!(disconnected["type"], "error");
        assert_eq!(disconnected["channel"], "c1");
        assert!(disconnected["message"].as_str().unwrap().contains("断开"));
        server.abort();
    }

    #[tokio::test]
    async fn tunnel_attach_closes_writer_when_node_socket_drops() {
        let hub = TunnelHub::default();
        let (server, socket) = connect_hub(hub.clone()).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        drop(socket);
        for _ in 0..10 {
            if hub
                .send(
                    "node",
                    TunnelMessage::Close {
                        channel: "x".into(),
                    },
                )
                .await
                .is_err()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!hub.has_tunnel("node").await);
        assert!(hub
            .send(
                "node",
                TunnelMessage::Close {
                    channel: "x".into()
                }
            )
            .await
            .is_err());
        server.abort();
    }

    #[tokio::test]
    async fn tunnel_send_open_and_close_handle_dropped_receivers() {
        let hub = TunnelHub::default();
        let rx = hub.register_test_tunnel("node").await;
        drop(rx);
        let error = hub
            .send(
                "node",
                TunnelMessage::Close {
                    channel: "c".into(),
                },
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("已断开"), "{error}");
        let open_error = hub
            .open_channel(
                "node".to_string(),
                "SQL".to_string(),
                "host".to_string(),
                json!({}),
                "u".to_string(),
                "s".to_string(),
            )
            .await
            .unwrap_err();
        assert!(open_error.to_string().contains("已断开"), "{open_error}");
        assert!(hub.inner.lock().await.channels.is_empty());
    }

    #[tokio::test]
    async fn audit_failures_are_swallowed_and_reported() {
        let (state, runtime, _environments) = state().await;
        sqlx::query("DROP TABLE audit")
            .execute(runtime.pool())
            .await
            .unwrap();
        audit(&state, "o", "a", "成功", "d").await;
        runtime.pool().close().await;
        audit(&state, "o", "a", "成功", "d").await;
    }

    #[tokio::test]
    async fn open_reports_tunnel_send_failure() {
        let (state, runtime, environments) = state().await;
        environments
            .create(crate::environments::EnvironmentCreateRequest {
                name: "env".to_string(),
                purpose: String::new(),
                admission: "一次性令牌".to_string(),
            })
            .await
            .unwrap();
        add_node(&runtime, "node", "env", true).await;
        let id = add_resource(
            &environments,
            "env",
            "db",
            "SQL",
            "",
            json!({"dialect": "sqlite", "path": ":memory:"}),
        )
        .await;
        let rx = runtime.tunnels().register_test_tunnel("node").await;
        drop(rx);
        let error = open(State(state.clone()), Json(open_request("env", id)))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("已断开"), "{error}");
    }

    #[tokio::test]
    async fn select_node_skips_offline_and_requires_a_tunnel() {
        let (state, runtime, _environments) = state().await;
        add_node(&runtime, "a-offline", "env", false).await;
        add_node(&runtime, "b-online", "env", true).await;
        let error = select_node(&state, "env", "", "", "").await.unwrap_err();
        assert!(error.to_string().contains("隧道未连接"), "{error}");
        let _rx = runtime.tunnels().register_test_tunnel("b-online").await;
        assert_eq!(
            select_node(&state, "env", "", "", "").await.unwrap(),
            "b-online"
        );
    }

    #[tokio::test]
    async fn close_handles_tunnel_send_failure() {
        let (state, runtime, _environments) = state().await;
        let inbox = Arc::new(Inbox::default());
        let mut inner = runtime.tunnels().inner.lock().await;
        inner.channels.insert(
            "c1".to_string(),
            ChannelEntry {
                node: "node".to_string(),
                kind: "SQL".to_string(),
                inbox,
                local: None,
            },
        );
        drop(inner);
        let result = close(
            State(state.clone()),
            Json(ChannelRequest {
                channel_id: "c1".into(),
            }),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(result["ok"], json!(true));
        assert!(runtime.tunnels().channel("c1").await.is_none());
    }

    #[tokio::test]
    async fn handlers_propagate_node_errors() {
        let (state, runtime, _environments) = state().await;
        let mut rx = runtime.tunnels().register_test_tunnel("node").await;
        let runtime_responder = runtime.clone();
        let responder = tokio::spawn(async move {
            while let Some(message) = rx.recv().await {
                let channel = tunnel_channel_id(&message).to_string();
                let reply = match message {
                    TunnelMessage::Open { .. } => TunnelMessage::Opened { channel },
                    _ => TunnelMessage::Error {
                        channel,
                        message: "node failed".to_string(),
                    },
                };
                runtime_responder.tunnels().route(reply).await;
            }
        });
        let open_channel = |kind: &str| {
            let runtime = runtime.clone();
            let kind = kind.to_string();
            async move {
                runtime
                    .tunnels()
                    .open_channel(
                        "node".to_string(),
                        kind,
                        "host".to_string(),
                        json!({}),
                        "u".to_string(),
                        "s".to_string(),
                    )
                    .await
                    .unwrap()
                    .0
            }
        };
        let sql = open_channel("SQL").await;
        assert!(sql_query(
            State(state.clone()),
            Json(QueryRequest {
                channel_id: sql,
                sql: "SELECT 1".into(),
            })
        )
        .await
        .unwrap_err()
        .to_string()
        .contains("node failed"));
        let s3 = open_channel("S3").await;
        let mut query = HashMap::new();
        query.insert("channel_id".to_string(), s3.clone());
        assert!(s3_objects(State(state.clone()), Query(query))
            .await
            .unwrap_err()
            .to_string()
            .contains("node failed"));
        let mut download = HashMap::new();
        download.insert("channel_id".to_string(), s3);
        download.insert("key".to_string(), "k".to_string());
        assert!(s3_download(State(state.clone()), Query(download))
            .await
            .unwrap_err()
            .to_string()
            .contains("node failed"));
        let sftp = open_channel("SFTP").await;
        assert!(sftp_list(
            State(state.clone()),
            Json(ListRequest {
                channel_id: sftp.clone(),
                path: String::new(),
                prefix: String::new(),
            })
        )
        .await
        .unwrap_err()
        .to_string()
        .contains("node failed"));
        assert!(sftp_download(
            State(state.clone()),
            Json(PathRequest {
                channel_id: sftp.clone(),
                path: "a".into(),
            })
        )
        .await
        .unwrap_err()
        .to_string()
        .contains("node failed"));
        assert!(sftp_upload(
            State(state.clone()),
            Json(UploadRequest {
                channel_id: sftp,
                path: "a".into(),
                data: "aGk=".into(),
            })
        )
        .await
        .unwrap_err()
        .to_string()
        .contains("node failed"));
        let redis = open_channel("REDIS").await;
        assert!(redis_keys(
            State(state.clone()),
            Json(RedisKeysRequest {
                channel_id: redis.clone(),
                pattern: "*".into(),
            })
        )
        .await
        .unwrap_err()
        .to_string()
        .contains("node failed"));
        assert!(redis_get(
            State(state.clone()),
            Json(RedisGetRequest {
                channel_id: redis,
                key: "k".into(),
            })
        )
        .await
        .unwrap_err()
        .to_string()
        .contains("node failed"));
        runtime.tunnels().inner.lock().await.tunnels.remove("node");
        responder.await.unwrap();
    }

    #[tokio::test]
    async fn s3_download_rejects_invalid_base64() {
        let (state, runtime, _environments) = state().await;
        let _tunnel = runtime.tunnels().register_test_tunnel("node").await;
        let inbox = Arc::new(Inbox::default());
        inbox
            .push(TunnelMessage::Data {
                channel: "s3".into(),
                data: "!!!".into(),
            })
            .await;
        runtime.tunnels().inner.lock().await.channels.insert(
            "s3".to_string(),
            ChannelEntry {
                node: "node".to_string(),
                kind: "S3".to_string(),
                inbox,
                local: None,
            },
        );
        let mut query = HashMap::new();
        query.insert("channel_id".to_string(), "s3".to_string());
        query.insert("key".to_string(), "k".to_string());
        let error = s3_download(State(state.clone()), Query(query))
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("Invalid"), "{error}");
    }

    #[tokio::test]
    async fn ssh_bridge_covers_browser_and_node_frames() {
        use axum::routing::get;
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message as WsMessage;
        let (state, runtime, _environments) = state().await;
        let mut tunnel = runtime.tunnels().register_test_tunnel("node").await;
        let inbox = Arc::new(Inbox::default());
        runtime.tunnels().inner.lock().await.channels.insert(
            "ssh-1".to_string(),
            ChannelEntry {
                node: "node".to_string(),
                kind: "SSH".to_string(),
                inbox: inbox.clone(),
                local: None,
            },
        );
        let app = axum::Router::new()
            .route("/api/workbench/ssh/ws", get(ssh_ws))
            .with_state(state.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = spawn_server(app, listener);
        let (mut browser, _) = tokio_tungstenite::connect_async(format!(
            "ws://{address}/api/workbench/ssh/ws?channel_id=ssh-1"
        ))
        .await
        .unwrap();
        // Browser binary input becomes base64 Data on the node tunnel.
        browser
            .send(WsMessage::Binary(vec![b'a', b'b'].into()))
            .await
            .unwrap();
        let data = recv_frame(&mut tunnel).await;
        assert_eq!(data["type"], "data");
        assert_eq!(data["channel"], "ssh-1");
        assert_eq!(data["data"], "YWI=");
        // Resize is forwarded.
        browser
            .send(WsMessage::Text(
                json!({"type":"resize","cols":80,"rows":24})
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
        let resized = recv_frame(&mut tunnel).await;
        assert_eq!(resized["type"], "resize");
        assert_eq!(resized["cols"], 80);
        assert_eq!(resized["rows"], 24);
        // Invalid text is ignored; node Data reaches the browser as Binary.
        browser
            .send(WsMessage::Text("not json".into()))
            .await
            .unwrap();
        browser.send(WsMessage::Ping(vec![1].into())).await.unwrap();
        let pong = timeout(WAIT, browser.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(matches!(pong, WsMessage::Pong(_)));
        runtime
            .tunnels()
            .route(TunnelMessage::Data {
                channel: "ssh-1".into(),
                data: "aGk=".into(),
            })
            .await;
        let binary = timeout(WAIT, browser.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(matches!(binary, WsMessage::Binary(_)));
        assert_eq!(binary.into_data().as_ref(), b"hi");
        // Invalid base64 from the node is skipped, then Error reaches the browser.
        runtime
            .tunnels()
            .route(TunnelMessage::Data {
                channel: "ssh-1".into(),
                data: "!!!".into(),
            })
            .await;
        runtime
            .tunnels()
            .route(TunnelMessage::Error {
                channel: "ssh-1".into(),
                message: "boom".into(),
            })
            .await;
        let text = timeout(WAIT, browser.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(matches!(text, WsMessage::Text(_)));
        let payload: serde_json::Value = serde_json::from_str(&text.into_text().unwrap()).unwrap();
        assert_eq!(payload["type"], "error");
        assert_eq!(payload["message"], "boom");
        // The bridge's cleanup Close must be drained before the next case.
        let cleanup = recv_frame(&mut tunnel).await;
        assert_eq!(cleanup["type"], "close");
        assert_eq!(cleanup["channel"], "ssh-1");
        // The first bridge removed its channel; register a fresh one for the
        // browser-driven close path.
        runtime.tunnels().inner.lock().await.channels.insert(
            "ssh-1".to_string(),
            ChannelEntry {
                node: "node".to_string(),
                kind: "SSH".to_string(),
                inbox: Arc::new(Inbox::default()),
                local: None,
            },
        );
        let (mut browser2, _) = tokio_tungstenite::connect_async(format!(
            "ws://{address}/api/workbench/ssh/ws?channel_id=ssh-1"
        ))
        .await
        .unwrap();
        browser2
            .send(WsMessage::Text(json!({"type":"close"}).to_string().into()))
            .await
            .unwrap();
        let closing = recv_frame(&mut tunnel).await;
        assert_eq!(closing["type"], "close");
        assert_eq!(closing["channel"], "ssh-1");
        server.abort();
        let _ = browser.close(None).await;
        let _ = browser2.close(None).await;
    }

    #[tokio::test]
    async fn ssh_bridge_handles_node_and_tunnel_failures() {
        use axum::routing::get;
        use futures_util::SinkExt;
        use tokio_tungstenite::tungstenite::Message as WsMessage;
        let (state, runtime, _environments) = state().await;
        let mut tunnel = runtime.tunnels().register_test_tunnel("node").await;
        let inbox = Arc::new(Inbox::default());
        runtime.tunnels().inner.lock().await.channels.insert(
            "ssh-1".to_string(),
            ChannelEntry {
                node: "node".to_string(),
                kind: "SSH".to_string(),
                inbox: inbox.clone(),
                local: None,
            },
        );
        let app = axum::Router::new()
            .route("/api/workbench/ssh/ws", get(ssh_ws))
            .with_state(state.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = spawn_server(app, listener);

        // An unrelated node frame is ignored; a node Close ends the bridge.
        let (mut browser, _) = tokio_tungstenite::connect_async(format!(
            "ws://{address}/api/workbench/ssh/ws?channel_id=ssh-1"
        ))
        .await
        .unwrap();
        runtime
            .tunnels()
            .route(TunnelMessage::Opened {
                channel: "ssh-1".into(),
            })
            .await;
        runtime
            .tunnels()
            .route(TunnelMessage::Close {
                channel: "ssh-1".into(),
            })
            .await;
        let closing = recv_frame(&mut tunnel).await;
        assert_eq!(closing["type"], "close");
        assert_eq!(closing["channel"], "ssh-1");
        assert!(state.runtime.tunnels().channel("ssh-1").await.is_none());

        // Browser disconnect ends the bridge and closes the node channel.
        runtime.tunnels().inner.lock().await.channels.insert(
            "ssh-1".to_string(),
            ChannelEntry {
                node: "node".to_string(),
                kind: "SSH".to_string(),
                inbox: Arc::new(Inbox::default()),
                local: None,
            },
        );
        let (mut browser2, _) = tokio_tungstenite::connect_async(format!(
            "ws://{address}/api/workbench/ssh/ws?channel_id=ssh-1"
        ))
        .await
        .unwrap();
        let _ = browser2.close(None).await;
        let closing = recv_frame(&mut tunnel).await;
        assert_eq!(closing["type"], "close");

        // A missing tunnel makes browser input break the bridge cleanly.
        runtime.tunnels().inner.lock().await.channels.insert(
            "ssh-1".to_string(),
            ChannelEntry {
                node: "node".to_string(),
                kind: "SSH".to_string(),
                inbox: Arc::new(Inbox::default()),
                local: None,
            },
        );
        let (mut browser3, _) = tokio_tungstenite::connect_async(format!(
            "ws://{address}/api/workbench/ssh/ws?channel_id=ssh-1"
        ))
        .await
        .unwrap();
        runtime.tunnels().inner.lock().await.tunnels.remove("node");
        browser3
            .send(WsMessage::Binary(vec![b'x'].into()))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(state.runtime.tunnels().channel("ssh-1").await.is_none());

        // A missing tunnel also fails text commands without panicking.
        runtime.tunnels().inner.lock().await.channels.insert(
            "ssh-1".to_string(),
            ChannelEntry {
                node: "node".to_string(),
                kind: "SSH".to_string(),
                inbox: Arc::new(Inbox::default()),
                local: None,
            },
        );
        let (mut browser4, _) = tokio_tungstenite::connect_async(format!(
            "ws://{address}/api/workbench/ssh/ws?channel_id=ssh-1"
        ))
        .await
        .unwrap();
        browser4
            .send(WsMessage::Text(
                json!({"type":"resize","cols":1,"rows":1})
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(state.runtime.tunnels().channel("ssh-1").await.is_none());
        server.abort();
        let _ = browser.close(None).await;
    }

    #[tokio::test]
    async fn ssh_ws_rejects_missing_and_wrong_kind_channels() {
        use axum::routing::get;
        let (state, runtime, _environments) = state().await;
        runtime.tunnels().inner.lock().await.channels.insert(
            "sql-1".to_string(),
            ChannelEntry {
                node: "node".to_string(),
                kind: "SQL".to_string(),
                inbox: Arc::new(Inbox::default()),
                local: None,
            },
        );
        let app = axum::Router::new()
            .route("/api/workbench/ssh/ws", get(ssh_ws))
            .with_state(state.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = spawn_server(app, listener);
        let missing =
            tokio_tungstenite::connect_async(format!("ws://{address}/api/workbench/ssh/ws"))
                .await
                .unwrap_err();
        assert!(missing.to_string().contains("400"), "{missing}");
        let wrong = tokio_tungstenite::connect_async(format!(
            "ws://{address}/api/workbench/ssh/ws?channel_id=sql-1"
        ))
        .await
        .unwrap_err();
        assert!(wrong.to_string().contains("400"), "{wrong}");
        let absent = tokio_tungstenite::connect_async(format!(
            "ws://{address}/api/workbench/ssh/ws?channel_id=nope"
        ))
        .await
        .unwrap_err();
        assert!(absent.to_string().contains("400"), "{absent}");
        server.abort();
    }

    #[tokio::test]
    async fn handlers_run_every_workbench_operation_and_audit() {
        let (state, runtime, environments) = state().await;
        environments
            .create(crate::environments::EnvironmentCreateRequest {
                name: "env".to_string(),
                purpose: String::new(),
                admission: "一次性令牌".to_string(),
            })
            .await
            .unwrap();
        add_node(&runtime, "node", "env", true).await;
        let sql_id = add_resource(
            &environments,
            "env",
            "db",
            "SQL",
            "",
            json!({"dialect": "sqlite", "path": ":memory:"}),
        )
        .await;
        let s3_id = add_resource(
            &environments,
            "env",
            "bucket",
            "S3",
            "",
            json!({"bucket": "b", "region": "us-east-1", "endpoint": "http://127.0.0.1:1"}),
        )
        .await;
        let sftp_id = add_resource(&environments, "env", "files", "SFTP", "", json!({})).await;
        let redis_id = add_resource(&environments, "env", "cache", "REDIS", "", json!({})).await;
        let ssh_id = add_resource(&environments, "env", "shell", "SSH", "", json!({})).await;
        let mut tunnel = runtime.tunnels().register_test_tunnel("node").await;

        let responder_runtime = runtime.clone();
        let responder = tokio::spawn(async move {
            while let Some(message) = tunnel.recv().await {
                match message {
                    TunnelMessage::Open { channel, kind, .. } => {
                        responder_runtime
                            .tunnels()
                            .route(TunnelMessage::Opened { channel })
                            .await;
                        let _ = kind;
                    }
                    TunnelMessage::Query { channel, .. } => {
                        responder_runtime
                            .tunnels()
                            .route(TunnelMessage::Result {
                                channel,
                                data: json!({"rows": [[1]]}),
                            })
                            .await;
                    }
                    TunnelMessage::List { channel, .. } => {
                        responder_runtime
                            .tunnels()
                            .route(TunnelMessage::Result {
                                channel,
                                data: json!({"objects": []}),
                            })
                            .await;
                    }
                    TunnelMessage::Download { channel, .. } => {
                        responder_runtime
                            .tunnels()
                            .route(TunnelMessage::Data {
                                channel,
                                data: "aGk=".to_string(),
                            })
                            .await;
                    }
                    TunnelMessage::Upload { channel, .. } => {
                        responder_runtime
                            .tunnels()
                            .route(TunnelMessage::Result {
                                channel,
                                data: json!({"ok": true}),
                            })
                            .await;
                    }
                    TunnelMessage::RedisKeys { channel, .. } => {
                        responder_runtime
                            .tunnels()
                            .route(TunnelMessage::Result {
                                channel,
                                data: json!({"keys": []}),
                            })
                            .await;
                    }
                    TunnelMessage::RedisGet { channel, .. } => {
                        responder_runtime
                            .tunnels()
                            .route(TunnelMessage::Result {
                                channel,
                                data: json!({"value": "v"}),
                            })
                            .await;
                    }
                    TunnelMessage::Close { .. } => break,
                    _ => {}
                }
            }
        });

        // open
        let opened = open(State(state.clone()), Json(open_request("env", sql_id)))
            .await
            .unwrap()
            .0;
        assert_eq!(opened.kind, "SQL");
        assert_eq!(opened.node, "node");
        assert!(!opened.channel_id.is_empty());

        // sql_query
        let value = sql_query(
            State(state.clone()),
            Json(QueryRequest {
                channel_id: opened.channel_id.clone(),
                sql: "SELECT 1".into(),
            }),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(value["rows"], json!([[1]]));

        // S3
        let opened_s3 = open(State(state.clone()), Json(open_request("env", s3_id)))
            .await
            .unwrap()
            .0;
        let mut query = HashMap::new();
        query.insert("channel_id".to_string(), opened_s3.channel_id.clone());
        query.insert("prefix".to_string(), "pre".to_string());
        query.insert("token".to_string(), "next".to_string());
        assert_eq!(
            s3_objects(State(state.clone()), Query(query.clone()))
                .await
                .unwrap()
                .0["objects"],
            json!([])
        );
        let mut download_query = HashMap::new();
        download_query.insert("channel_id".to_string(), opened_s3.channel_id.clone());
        download_query.insert("key".to_string(), "k".to_string());
        let response = s3_download(State(state.clone()), Query(download_query))
            .await
            .unwrap();
        assert_eq!(
            axum::body::to_bytes(response.into_body(), 1024)
                .await
                .unwrap(),
            &b"hi"[..]
        );
        assert!(s3_objects(State(state.clone()), Query(HashMap::new()))
            .await
            .unwrap_err()
            .to_string()
            .contains("channel_id"));
        assert!(s3_download(State(state.clone()), Query(HashMap::new()))
            .await
            .unwrap_err()
            .to_string()
            .contains("channel_id"));
        let mut missing_key = HashMap::new();
        missing_key.insert("channel_id".to_string(), opened_s3.channel_id.clone());
        assert!(s3_download(State(state.clone()), Query(missing_key))
            .await
            .unwrap_err()
            .to_string()
            .contains("key"));

        // SFTP
        let opened_sftp = open(State(state.clone()), Json(open_request("env", sftp_id)))
            .await
            .unwrap()
            .0;
        assert_eq!(
            sftp_list(
                State(state.clone()),
                Json(ListRequest {
                    channel_id: opened_sftp.channel_id.clone(),
                    path: String::new(),
                    prefix: "/pre".into(),
                })
            )
            .await
            .unwrap()
            .0["objects"],
            json!([])
        );
        assert_eq!(
            sftp_list(
                State(state.clone()),
                Json(ListRequest {
                    channel_id: opened_sftp.channel_id.clone(),
                    path: "explicit".into(),
                    prefix: "/pre".into(),
                })
            )
            .await
            .unwrap()
            .0["objects"],
            json!([])
        );
        assert_eq!(
            sftp_download(
                State(state.clone()),
                Json(PathRequest {
                    channel_id: opened_sftp.channel_id.clone(),
                    path: "a".into(),
                })
            )
            .await
            .unwrap()
            .0["data"],
            json!("aGk=")
        );
        assert_eq!(
            sftp_upload(
                State(state.clone()),
                Json(UploadRequest {
                    channel_id: opened_sftp.channel_id.clone(),
                    path: "a".into(),
                    data: "aGk=".into(),
                })
            )
            .await
            .unwrap()
            .0["ok"],
            json!(true)
        );

        // Redis
        let opened_redis = open(State(state.clone()), Json(open_request("env", redis_id)))
            .await
            .unwrap()
            .0;
        assert_eq!(
            redis_keys(
                State(state.clone()),
                Json(RedisKeysRequest {
                    channel_id: opened_redis.channel_id.clone(),
                    pattern: "*".into(),
                })
            )
            .await
            .unwrap()
            .0["keys"],
            json!([])
        );
        assert_eq!(
            redis_get(
                State(state.clone()),
                Json(RedisGetRequest {
                    channel_id: opened_redis.channel_id.clone(),
                    key: "k".into(),
                })
            )
            .await
            .unwrap()
            .0["value"],
            json!("v")
        );

        // Frames the responder does not expect are ignored.
        runtime
            .tunnels()
            .send(
                "node",
                TunnelMessage::Opened {
                    channel: "ignored".into(),
                },
            )
            .await
            .unwrap();

        // close
        let closed = close(
            State(state.clone()),
            Json(ChannelRequest {
                channel_id: opened.channel_id.clone(),
            }),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(closed["ok"], json!(true));
        assert!(runtime
            .tunnels()
            .channel(&opened.channel_id)
            .await
            .is_none());
        // Closing a missing channel is still a success.
        let _ = close(
            State(state.clone()),
            Json(ChannelRequest {
                channel_id: "missing".into(),
            }),
        )
        .await
        .unwrap();

        let _ = ssh_id;
        responder.abort();

        let entries = audit_entries(&state, "workbench/open").await;
        assert!(!entries.is_empty());
        let text = format!("{entries:?}");
        assert!(!text.contains("secret"), "{text}");
        for action in [
            "workbench/sql",
            "workbench/s3",
            "workbench/sftp",
            "workbench/redis",
            "workbench/close",
        ] {
            assert!(!audit_entries(&state, action).await.is_empty(), "{action}");
        }
    }
    #[tokio::test]
    async fn global_resources_open_and_query_inside_the_hub() {
        let (state, _runtime, environments) = state().await;
        let id = add_resource(
            &environments,
            "",
            "local-db",
            "SQL",
            "",
            json!({"dialect": "sqlite", "path": ":memory:"}),
        )
        .await;
        let opened = open(State(state.clone()), Json(open_request("", id)))
            .await
            .unwrap()
            .0;
        assert_eq!(opened.node, "hub");
        assert_eq!(opened.kind, "SQL");
        let result = sql_query(
            State(state.clone()),
            Json(QueryRequest {
                channel_id: opened.channel_id.clone(),
                sql: "SELECT 1".into(),
            }),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(result["rows"], json!([[1]]));
        let closed = close(
            State(state.clone()),
            Json(ChannelRequest {
                channel_id: opened.channel_id.clone(),
            }),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(closed["ok"], json!(true));
        assert!(state
            .runtime
            .tunnels()
            .channel(&opened.channel_id)
            .await
            .is_none());
    }

    #[tokio::test]
    async fn local_channel_errors_timeouts_and_frames_are_covered() {
        let (state, _runtime, environments) = state().await;
        let id = add_resource(
            &environments,
            "",
            "bad-ssh",
            "SSH",
            "",
            json!({"port": 1, "auth_mode": "password"}),
        )
        .await;
        sqlx::query("UPDATE resources SET address = ?1 WHERE id = ?2")
            .bind("127.0.0.1")
            .bind(id as i64)
            .execute(state.runtime.pool())
            .await
            .unwrap();
        let error = open(State(state.clone()), Json(open_request("", id)))
            .await
            .unwrap_err();
        assert!(format!("{error:?}").contains("SSH"), "{error:?}");

        for kind in ["SQL", "S3", "REDIS", "SSH", "SFTP"] {
            assert!(local_worker_spec(
                kind,
                "h".into(),
                fd_workbench::ResourceConfig::default(),
                "u".into(),
                "p".into(),
            )
            .is_ok());
        }
        assert!(format!(
            "{:?}",
            local_worker_spec(
                "FTP",
                "h".into(),
                fd_workbench::ResourceConfig::default(),
                "u".into(),
                "p".into(),
            )
            .unwrap_err()
        )
        .contains("不支持的资源类型"));
        for message in [
            TunnelMessage::Query {
                channel: "c".into(),
                sql: "SELECT 1".into(),
            },
            TunnelMessage::List {
                channel: "c".into(),
                path: "/".into(),
                token: String::new(),
            },
            TunnelMessage::Download {
                channel: "c".into(),
                path: "a".into(),
            },
            TunnelMessage::Upload {
                channel: "c".into(),
                path: "a".into(),
                data: "aGk=".into(),
            },
            TunnelMessage::RedisKeys {
                channel: "c".into(),
                pattern: "*".into(),
            },
            TunnelMessage::RedisGet {
                channel: "c".into(),
                key: "k".into(),
            },
            TunnelMessage::Data {
                channel: "c".into(),
                data: "aGk=".into(),
            },
            TunnelMessage::Resize {
                channel: "c".into(),
                cols: 80,
                rows: 24,
            },
            TunnelMessage::Close {
                channel: "c".into(),
            },
        ] {
            assert!(local_worker_message(message).is_ok());
        }
        assert!(format!(
            "{:?}",
            local_worker_message(TunnelMessage::Opened {
                channel: "c".into(),
            })
            .unwrap_err()
        )
        .contains("不支持的工作台请求"));

        let invalid = state
            .runtime
            .tunnels()
            .open_local_channel(
                "SQL".into(),
                "h".into(),
                json!("bad"),
                "u".into(),
                "p".into(),
            )
            .await
            .unwrap_err();
        assert!(format!("{invalid:?}").contains("资源配置无效"));

        let (closed_tx, closed_rx) = mpsc::unbounded_channel();
        drop(closed_rx);
        let closed = ChannelHandle {
            node: "hub".to_string(),
            kind: "SQL".to_string(),
            inbox: Arc::new(Inbox::default()),
            local: Some(closed_tx),
        };
        let closed_error = state
            .runtime
            .tunnels()
            .send_to_channel(
                &closed,
                TunnelMessage::Close {
                    channel: "c".into(),
                },
            )
            .await
            .unwrap_err();
        assert!(format!("{closed_error:?}").contains("资源通道已关闭"));

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let timeout_error = state
            .runtime
            .tunnels()
            .open_local_channel(
                "SSH".into(),
                "127.0.0.1".into(),
                json!({"port": port, "auth_mode": "password", "host_key_fingerprint": "SHA256:test"}),
                "user".into(),
                "secret".into(),
            )
            .await
            .unwrap_err();
        assert!(
            format!("{timeout_error:?}").contains("连接器响应超时"),
            "{timeout_error:?}"
        );
    }
}
