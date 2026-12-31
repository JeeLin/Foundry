use super::state::*;
use crate::api::{AppError, OkResponse};
use crate::attachments::AttachmentInfo;
use acp::RegistryEntry;
use axum::body::Bytes;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::State;
use axum::http::{HeaderMap, Method};
use axum::response::IntoResponse;
use axum::Json;
use protocol::{NODE_KEY_HEADER, NODE_SIGNATURE_HEADER};

/// The exact string a node signs: path plus query, matching the node's
/// `request_target`. Signing only the path would leave the query unsigned and
/// reject every signed URL that carries one.
pub(crate) fn request_target(uri: &axum::http::Uri) -> &str {
    uri.path_and_query()
        .map_or(uri.path(), |target| target.as_str())
}

/// Node requests prove possession of the ed25519 key behind the advertised
/// fingerprint: the key is sent in a header and the signature covers method,
/// request target and body (see `protocol::signing_payload`). POSTs sign the
/// raw body; registry reads have no body, so they sign the empty slice and the
/// request target alone binds the request. The Hub never trusts a fingerprint
/// from the payload.
pub(crate) fn verified_node(
    headers: &HeaderMap,
    method: &Method,
    target: &str,
    body: &[u8],
) -> Result<String, AppError> {
    let payload = protocol::signing_payload(method.as_str(), target, body);
    let key = headers
        .get(NODE_KEY_HEADER)
        .and_then(|value| value.to_str().ok())
        .ok_or(AppError::Unauthorized("node key is required"))?;
    let signature = headers
        .get(NODE_SIGNATURE_HEADER)
        .and_then(|value| value.to_str().ok())
        .ok_or(AppError::Unauthorized("node signature is required"))?;
    let valid = identity::verify(key, &payload, signature)
        .map_err(|_| AppError::Unauthorized("invalid node key or signature"))?;
    if !valid {
        return Err(AppError::Unauthorized("invalid node signature"));
    }
    identity::fingerprint_hex(key).map_err(|_| AppError::Unauthorized("invalid node key"))
}

fn parse_body<T: serde::de::DeserializeOwned>(body: &Bytes) -> Result<T, AppError> {
    serde_json::from_slice(body)
        .map_err(|_| AppError::InvalidRequest("invalid request body".to_string()))
}

/// Verifies the node signature over the raw body and parses it. Every POST
/// report from a node needs both, in this order, so the pair lives here
/// instead of being repeated in each handler.
fn verified_body<T: serde::de::DeserializeOwned>(
    headers: &HeaderMap,
    uri: &axum::http::Uri,
    body: &Bytes,
) -> Result<(String, T), AppError> {
    let fingerprint = verified_node(headers, &Method::POST, request_target(uri), body)?;
    Ok((fingerprint, parse_body(body)?))
}

/// Verifies a signed GET from a joined node: the signature covers the request
/// target and an empty body, and the fingerprint must be a known node.
async fn joined_node_get(
    state: &RuntimeState,
    headers: &HeaderMap,
    uri: &axum::http::Uri,
) -> Result<(), AppError> {
    let fingerprint = verified_node(headers, &Method::GET, request_target(uri), b"")?;
    state.require_joined_node(&fingerprint).await
}
pub async fn nodes(
    State(state): State<RuntimeState>,
) -> Result<Json<Vec<NodeProjection>>, AppError> {
    Ok(Json(state.nodes().await?))
}

#[derive(serde::Deserialize)]
pub struct NodeLogQuery {
    #[serde(default)]
    pub offset: usize,
    #[serde(default)]
    pub limit: usize,
}

pub async fn node_logs(
    State(state): State<RuntimeState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    axum::extract::Query(query): axum::extract::Query<NodeLogQuery>,
) -> Result<Json<NodeLogs>, AppError> {
    Ok(Json(state.node_logs(&id, query.offset, query.limit).await?))
}

pub async fn node_activity(
    State(state): State<RuntimeState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<NodeActivity>, AppError> {
    Ok(Json(state.node_activity(&id).await?))
}

/// Node-initiated outbound tunnel. The node signs a GET and keeps the socket
/// open; resource workbench channels are multiplexed over it. The Hub never
/// dials a node, so this keeps the no-inbound-port decision intact.
pub async fn tunnel(
    ws: WebSocketUpgrade,
    State(state): State<RuntimeState>,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> Result<impl IntoResponse, AppError> {
    let fingerprint = verified_node(&headers, &Method::GET, request_target(&uri), b"")?;
    let name = state
        .node_name_for_fingerprint(&fingerprint)
        .await?
        .ok_or(AppError::Unauthorized("unknown node"))?;
    let tunnels = state.tunnels().clone();
    Ok(ws.on_upgrade(move |socket| async move {
        tunnels.attach(name, socket).await;
    }))
}

pub async fn join(
    State(state): State<RuntimeState>,
    headers: HeaderMap,
    uri: axum::http::Uri,
    body: Bytes,
) -> Result<Json<OkResponse>, AppError> {
    let (fingerprint, request) = verified_body(&headers, &uri, &body)?;
    Ok(Json(state.join(request, &fingerprint).await?))
}

pub async fn heartbeat(
    State(state): State<RuntimeState>,
    headers: HeaderMap,
    uri: axum::http::Uri,
    body: Bytes,
) -> Result<Json<HeartbeatResponse>, AppError> {
    let (fingerprint, request) = verified_body(&headers, &uri, &body)?;
    Ok(Json(state.heartbeat(request, &fingerprint).await?))
}

pub async fn report_commands(
    State(state): State<RuntimeState>,
    headers: HeaderMap,
    uri: axum::http::Uri,
    body: Bytes,
) -> Result<Json<OkResponse>, AppError> {
    let (fingerprint, request) = verified_body(&headers, &uri, &body)?;
    Ok(Json(state.report_commands(request, &fingerprint).await?))
}

pub async fn report_agents(
    State(state): State<RuntimeState>,
    headers: HeaderMap,
    uri: axum::http::Uri,
    body: Bytes,
) -> Result<Json<OkResponse>, AppError> {
    let (fingerprint, request) = verified_body(&headers, &uri, &body)?;
    Ok(Json(state.report_agents(request, &fingerprint).await?))
}

pub async fn report_events(
    State(state): State<RuntimeState>,
    headers: HeaderMap,
    uri: axum::http::Uri,
    body: Bytes,
) -> Result<Json<OkResponse>, AppError> {
    let (fingerprint, request) = verified_body(&headers, &uri, &body)?;
    Ok(Json(state.report_events(request, &fingerprint).await?))
}

pub async fn report_plan(
    State(state): State<RuntimeState>,
    headers: HeaderMap,
    uri: axum::http::Uri,
    body: Bytes,
) -> Result<Json<OkResponse>, AppError> {
    let (fingerprint, request) = verified_body(&headers, &uri, &body)?;
    Ok(Json(state.report_plan(request, &fingerprint).await?))
}

pub async fn report_sessions(
    State(state): State<RuntimeState>,
    headers: HeaderMap,
    uri: axum::http::Uri,
    body: Bytes,
) -> Result<Json<OkResponse>, AppError> {
    let (fingerprint, request) = verified_body(&headers, &uri, &body)?;
    Ok(Json(state.report_sessions(request, &fingerprint).await?))
}

pub async fn list_tokens(
    State(state): State<RuntimeState>,
) -> Result<Json<Vec<TokenView>>, AppError> {
    Ok(Json(state.tokens().await?))
}

pub async fn create_token(
    State(state): State<RuntimeState>,
    Json(request): Json<TokenCreateRequest>,
) -> Result<Json<TokenView>, AppError> {
    Ok(Json(
        state.create_token(&request.environment).await?.revealed(),
    ))
}

pub async fn revoke_token(
    State(state): State<RuntimeState>,
    Json(request): Json<TokenRevokeRequest>,
) -> Result<Json<OkResponse>, AppError> {
    Ok(Json(state.revoke_token(request.id).await?))
}

pub async fn registry(
    State(state): State<RuntimeState>,
) -> Result<Json<Vec<RegistryEntry>>, AppError> {
    Ok(Json(state.registry().await?))
}

/// Registry reads for nodes: a node cannot hold a web cookie, so it signs the
/// request target (path plus query) instead of the (empty) body.
pub async fn node_registry(
    State(state): State<RuntimeState>,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> Result<Json<Vec<RegistryEntry>>, AppError> {
    joined_node_get(&state, &headers, &uri).await?;
    Ok(Json(state.registry().await?))
}

pub async fn node_manual_bins(
    State(state): State<RuntimeState>,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> Result<Json<Vec<String>>, AppError> {
    joined_node_get(&state, &headers, &uri).await?;
    Ok(Json(state.manual_bins().await?))
}

pub async fn refresh_registry(
    State(state): State<RuntimeState>,
) -> Result<Json<serde_json::Value>, AppError> {
    let count = state.refresh_registry().await?;
    Ok(Json(serde_json::json!({ "ok": true, "count": count })))
}

pub async fn request_scan(
    State(state): State<RuntimeState>,
) -> Result<Json<serde_json::Value>, AppError> {
    let scan_epoch = state.request_scan().await?;
    Ok(Json(serde_json::json!({ "scan_epoch": scan_epoch })))
}

pub async fn add_manual_bin(
    State(state): State<RuntimeState>,
    Json(request): Json<ManualBinRequest>,
) -> Result<Json<OkResponse>, AppError> {
    Ok(Json(state.add_manual_bin(request.bin).await?))
}

#[derive(serde::Deserialize)]
pub struct SessionsQuery {
    #[serde(default)]
    pub include_archived: Option<String>,
}

fn query_flag(value: Option<&str>) -> bool {
    matches!(value, Some("1" | "true" | "yes"))
}

pub async fn sessions(
    State(state): State<RuntimeState>,
    axum::extract::Query(query): axum::extract::Query<SessionsQuery>,
) -> Result<Json<Vec<crate::events::ChatSession>>, AppError> {
    let include_archived = query_flag(query.include_archived.as_deref());
    Ok(Json(state.sessions(include_archived).await?))
}

pub async fn archive_session(
    State(state): State<RuntimeState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<crate::events::ChatSession>, AppError> {
    Ok(Json(state.archive_session(&id).await?))
}

pub async fn restore_session(
    State(state): State<RuntimeState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<crate::events::ChatSession>, AppError> {
    Ok(Json(state.restore_session(&id).await?))
}

pub async fn delete_session(
    State(state): State<RuntimeState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<OkResponse>, AppError> {
    state.delete_session(&id).await?;
    Ok(Json(OkResponse { ok: true }))
}

pub async fn importable_sessions(
    State(state): State<RuntimeState>,
) -> Result<Json<Vec<ImportableSession>>, AppError> {
    Ok(Json(state.importable_sessions().await?))
}

pub async fn import_session(
    State(state): State<RuntimeState>,
    Json(request): Json<ImportSessionRequest>,
) -> Result<Json<crate::events::ChatSession>, AppError> {
    Ok(Json(state.import_session(request).await?))
}

pub async fn create_session(
    State(state): State<RuntimeState>,
    Json(request): Json<SessionCreateApiRequest>,
) -> Result<Json<CreatedSession>, AppError> {
    Ok(Json(
        state
            .create_session_with_attachments(request.session, request.attachments)
            .await?,
    ))
}

async fn multipart_upload(
    mut multipart: axum::extract::Multipart,
) -> Result<(String, String, Vec<u8>), AppError> {
    let field = multipart
        .next_field()
        .await
        .map_err(|error| AppError::InvalidRequest(format!("无法读取上传内容：{error}")))?
        .ok_or_else(|| AppError::InvalidRequest("缺少上传文件".to_string()))?;
    if field.name() != Some("file") {
        return Err(AppError::InvalidRequest("上传字段必须是 file".to_string()));
    }
    let name = field.file_name().unwrap_or_default().to_string();
    let mime = field.content_type().unwrap_or_default().to_string();
    let bytes = field
        .bytes()
        .await
        .map_err(|error| AppError::InvalidRequest(format!("无法读取上传文件：{error}")))?
        .to_vec();
    Ok((name, mime, bytes))
}

pub async fn upload_attachment(
    State(state): State<RuntimeState>,
    multipart: axum::extract::Multipart,
) -> Result<Json<AttachmentInfo>, AppError> {
    let (name, mime, bytes) = multipart_upload(multipart).await?;
    Ok(Json(
        crate::attachments::store_upload(
            &state.pool,
            &state.attachments_dir,
            "",
            &name,
            &mime,
            &bytes,
        )
        .await?,
    ))
}

pub async fn upload_session_attachment(
    State(state): State<RuntimeState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    multipart: axum::extract::Multipart,
) -> Result<Json<AttachmentInfo>, AppError> {
    crate::events::fetch_session(&state.pool, &id).await?;
    let (name, mime, bytes) = multipart_upload(multipart).await?;
    Ok(Json(
        crate::attachments::store_upload(
            &state.pool,
            &state.attachments_dir,
            &id,
            &name,
            &mime,
            &bytes,
        )
        .await?,
    ))
}

pub async fn list_project_issues(
    State(state): State<RuntimeState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Vec<crate::git_platforms::GitIssue>>, AppError> {
    Ok(Json(state.list_project_issues(&id).await?))
}

pub async fn complete_session(
    State(state): State<RuntimeState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<crate::events::ChatSession>, AppError> {
    Ok(Json(state.mark_session_done(&id).await?))
}

pub async fn session_events(
    State(state): State<RuntimeState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Vec<crate::events::SessionEvent>>, AppError> {
    Ok(Json(state.session_events(&id).await?))
}

pub async fn handoff_session(
    State(state): State<RuntimeState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(request): Json<HandoffRequest>,
) -> Result<Json<CreatedSession>, AppError> {
    Ok(Json(state.handoff_session(&id, request).await?))
}

pub async fn sync_session_branch(
    State(state): State<RuntimeState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<crate::events::ChatSession>, AppError> {
    Ok(Json(state.sync_session_branch(&id).await?))
}

pub async fn merge_session(
    State(state): State<RuntimeState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(request): Json<MergeRequest>,
) -> Result<Json<crate::events::ChatSession>, AppError> {
    Ok(Json(state.merge_session(&id, request).await?))
}

pub async fn cleanup_worktree(
    State(state): State<RuntimeState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(request): Json<CleanupRequest>,
) -> Result<Json<crate::events::ChatSession>, AppError> {
    Ok(Json(state.cleanup_worktree(&id, request).await?))
}

pub async fn session_steps(
    State(state): State<RuntimeState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Vec<crate::events::SessionStep>>, AppError> {
    Ok(Json(state.session_steps(&id).await?))
}

pub async fn session_options(
    State(state): State<RuntimeState>,
    axum::extract::Query(input): axum::extract::Query<crate::preview::SessionInput>,
) -> Result<Json<SessionOptions>, AppError> {
    Ok(Json(state.session_options(input).await?))
}

pub async fn resume_session(
    State(state): State<RuntimeState>,
    Json(request): Json<SessionResumeApiRequest>,
) -> Result<Json<OkResponse>, AppError> {
    Ok(Json(
        state
            .resume_session_with_attachments(request.session, request.attachments)
            .await?,
    ))
}

pub async fn switch_session_model(
    State(state): State<RuntimeState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(request): Json<SwitchModelRequest>,
) -> Result<Json<OkResponse>, AppError> {
    Ok(Json(state.switch_model(&id, request).await?))
}

pub async fn switch_session_agent(
    State(state): State<RuntimeState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(request): Json<SwitchAgentRequest>,
) -> Result<Json<OkResponse>, AppError> {
    Ok(Json(state.switch_agent(&id, request).await?))
}

pub async fn notifications(
    State(state): State<RuntimeState>,
) -> Result<Json<Vec<NotificationRecord>>, AppError> {
    Ok(Json(state.notifications().await?))
}

pub async fn read_all(State(state): State<RuntimeState>) -> Result<Json<OkResponse>, AppError> {
    Ok(Json(state.read_all().await?))
}

pub async fn audit(State(state): State<RuntimeState>) -> Result<Json<Vec<AuditRecord>>, AppError> {
    Ok(Json(state.audit().await?))
}

pub async fn report_permission(
    State(state): State<RuntimeState>,
    headers: HeaderMap,
    uri: axum::http::Uri,
    body: Bytes,
) -> Result<Json<crate::permissions::PermissionView>, AppError> {
    let (fingerprint, request): (String, protocol::PermissionReport) =
        verified_body(&headers, &uri, &body)?;
    Ok(Json(state.report_permission(request, &fingerprint).await?))
}

pub async fn session_permission(
    State(state): State<RuntimeState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Option<crate::permissions::PermissionView>>, AppError> {
    Ok(Json(state.session_permission(&id).await?))
}

#[derive(serde::Deserialize)]
pub struct PermissionDecisionBody {
    pub decision: String,
    #[serde(default)]
    pub request_id: String,
}

#[derive(serde::Deserialize)]
pub struct BypassBody {
    pub enabled: bool,
}

pub async fn decide_permission(
    State(state): State<RuntimeState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(body): Json<PermissionDecisionBody>,
) -> Result<Json<crate::permissions::PermissionView>, AppError> {
    Ok(Json(
        state
            .decide_permission(&id, &body.request_id, &body.decision)
            .await?,
    ))
}

pub async fn toggle_bypass(
    State(state): State<RuntimeState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(body): Json<BypassBody>,
) -> Result<Json<OkResponse>, AppError> {
    state.set_session_bypass(&id, body.enabled).await?;
    Ok(Json(OkResponse { ok: true }))
}

/// Grants a sensitive resource to the session it belongs to. The session's
/// environment must own the resource; the grant is stored on the resource as
/// a comma-separated session id list.
pub async fn grant_session_resource(
    State(state): State<RuntimeState>,
    axum::extract::Path((session_id, resource_id)): axum::extract::Path<(String, u64)>,
) -> Result<Json<crate::environments::Resource>, AppError> {
    let session = crate::events::get_session(state.pool(), &session_id)
        .await?
        .ok_or_else(|| AppError::InvalidRequest("会话不存在".to_string()))?;
    let environments = crate::environments::EnvironmentState::from_pool(state.pool().clone());
    Ok(Json(
        environments
            .grant_resource(&session.environment, resource_id, &session_id)
            .await?,
    ))
}
