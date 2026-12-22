use super::state::*;
use crate::auth::{AppError, OkResponse};
use acp::{RegistryEntry, SessionSummary};
use axum::extract::State;
use axum::Json;
use std::collections::HashMap;

#[derive(Clone)]
pub struct DecisionState {
    pub runtime: RuntimeState,
    pub projects: crate::projects::ProjectState,
}
pub async fn nodes(
    State(state): State<RuntimeState>,
) -> Result<Json<Vec<NodeProjection>>, AppError> {
    Ok(Json(state.nodes()?))
}

pub async fn join(
    State(state): State<RuntimeState>,
    Json(request): Json<JoinRequest>,
) -> Result<Json<OkResponse>, AppError> {
    Ok(Json(state.join(request)?))
}

pub async fn heartbeat(
    State(state): State<RuntimeState>,
    Json(request): Json<HeartbeatRequest>,
) -> Result<Json<HeartbeatResponse>, AppError> {
    Ok(Json(state.heartbeat(request)?))
}

pub async fn report_agents(
    State(state): State<RuntimeState>,
    Json(request): Json<AgentReportRequest>,
) -> Result<Json<OkResponse>, AppError> {
    Ok(Json(state.report_agents(request)?))
}

pub async fn report_sessions(
    State(state): State<RuntimeState>,
    Json(request): Json<SessionReportRequest>,
) -> Result<Json<OkResponse>, AppError> {
    Ok(Json(state.report_sessions(request)?))
}

pub async fn list_tokens(
    State(state): State<RuntimeState>,
    axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>,
) -> Result<Json<Vec<AdmissionToken>>, AppError> {
    let inner = state.lock()?;
    let rows = inner
        .tokens
        .iter()
        .filter(|token| {
            query
                .get("token")
                .map(|value| value == &token.token)
                .unwrap_or(true)
        })
        .cloned()
        .collect();
    Ok(Json(rows))
}

pub async fn create_token(
    State(state): State<RuntimeState>,
) -> Result<Json<AdmissionToken>, AppError> {
    let token = state.create_token()?;
    Ok(Json(AdmissionToken {
        token,
        revoked: false,
        used: false,
    }))
}

pub async fn revoke_token(
    State(state): State<RuntimeState>,
    Json(request): Json<serde_json::Value>,
) -> Result<Json<OkResponse>, AppError> {
    let token = request
        .get("token")
        .and_then(|value| value.as_str())
        .ok_or(AppError::BadRequest("token is required"))?;
    Ok(Json(state.revoke_token(token)?))
}

pub async fn registry(
    State(state): State<RuntimeState>,
) -> Result<Json<Vec<RegistryEntry>>, AppError> {
    Ok(Json(state.registry()?))
}

pub async fn set_registry(
    State(state): State<RuntimeState>,
    Json(entries): Json<Vec<RegistryEntry>>,
) -> Result<Json<OkResponse>, AppError> {
    state.set_registry(entries)?;
    Ok(Json(OkResponse { ok: true }))
}

pub async fn request_scan(
    State(state): State<RuntimeState>,
) -> Result<Json<serde_json::Value>, AppError> {
    let scan_epoch = state.request_scan()?;
    Ok(Json(serde_json::json!({ "scan_epoch": scan_epoch })))
}

pub async fn add_manual_bin(
    State(state): State<RuntimeState>,
    Json(request): Json<ManualBinRequest>,
) -> Result<Json<OkResponse>, AppError> {
    Ok(Json(state.add_manual_bin(request.bin)?))
}

pub async fn manual_bins(State(state): State<RuntimeState>) -> Result<Json<Vec<String>>, AppError> {
    Ok(Json(state.manual_bins()?))
}

pub async fn sessions(
    State(state): State<RuntimeState>,
) -> Result<Json<Vec<SessionSummary>>, AppError> {
    Ok(Json(state.sessions()?))
}

pub async fn create_session(
    State(state): State<RuntimeState>,
    Json(request): Json<SessionCreateRequest>,
) -> Result<Json<OkResponse>, AppError> {
    Ok(Json(state.create_session(request)?))
}

pub async fn resume_session(
    State(state): State<RuntimeState>,
    Json(request): Json<SessionResumeRequest>,
) -> Result<Json<OkResponse>, AppError> {
    Ok(Json(state.resume_session(request)?))
}

pub async fn notifications(
    State(state): State<RuntimeState>,
) -> Result<Json<Vec<NotificationRecord>>, AppError> {
    Ok(Json(state.notifications()?))
}

pub async fn read_all(State(state): State<RuntimeState>) -> Result<Json<OkResponse>, AppError> {
    Ok(Json(state.read_all()?))
}

pub async fn audit(State(state): State<RuntimeState>) -> Result<Json<Vec<AuditRecord>>, AppError> {
    Ok(Json(state.audit()?))
}

pub async fn decide_task(
    State(state): State<DecisionState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    axum::Json(request): axum::Json<HashMap<String, String>>,
) -> Result<Json<OkResponse>, AppError> {
    let decision = request
        .get("decision")
        .ok_or(AppError::BadRequest("decision is required"))?;
    let reason = request.get("reason").map(String::as_str).unwrap_or("");
    let context = Some(state.projects.task_context(&id)?);
    Ok(Json(
        state.runtime.decide_task(&id, decision, reason, context)?,
    ))
}
