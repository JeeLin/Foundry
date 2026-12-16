//! Hub Git HTTP handlers: the web code-area route group. Moved verbatim
//! from the old monolithic `git.rs` (v0.11.1 internal decoupling);
//! behavior is unchanged.

use std::sync::atomic::{AtomicU64, Ordering};

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{routing::get, Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::http::{
    http_try, json_error, now_or_return, require_session, storage_error, AppState, HttpError,
    PROJECT_NOT_FOUND, TASK_NOT_FOUND,
};
use storage;

use super::engine::{credential_fingerprint, TASK_BRANCH_PREFIX};
use super::outbox::{
    divergence_suggestion, invalid_branch_reason, valid_policy, OUTBOX_DONE, OUTBOX_PENDING,
    OUTBOX_SYNC_REMOTE,
};
use super::{DIVERGENCE_DIVERGED, KIND_ACCESS_TOKEN, KIND_BASIC, KIND_SSH_KEY, POLICY_PULL};

/// Monotonic disambiguator for credential ids minted within the same second:
/// `now` alone is second-granular, so two quick creates would collide on the
/// `credential_id` primary key (and the shared secret file) and the second
/// create would fail with a spurious 409.
static CREDENTIAL_SEQ: AtomicU64 = AtomicU64::new(0);

// ---------------------------------------------------------------------------
// HTTP handlers
// ---------------------------------------------------------------------------

/// Route group for the web code area. Registered from `http.rs`; the only
/// canonical path family is `/api/projects/{id}/repo|remotes|credentials`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/projects/{project_id}/repo",
            get(get_repo).post(create_repo).delete(delete_repo),
        )
        .route(
            "/api/projects/{project_id}/remotes",
            get(list_remotes).post(create_remote),
        )
        .route(
            "/api/projects/{project_id}/credentials",
            get(list_credentials).post(create_credential),
        )
        .route(
            "/api/projects/{project_id}/credentials/{credential_id}",
            axum::routing::delete(delete_credential),
        )
        .route(
            "/api/remotes/{remote_id}",
            axum::routing::patch(patch_remote).delete(delete_remote),
        )
        .route(
            "/api/remotes/{remote_id}/fetch",
            axum::routing::post(fetch_remote_handler),
        )
        .route(
            "/api/remotes/{remote_id}/push",
            axum::routing::post(push_remote_handler),
        )
        .route("/api/projects/{project_id}/outbox", get(list_outbox))
        .route(
            "/api/projects/{project_id}/outbox/{outbox_id}/retry",
            axum::routing::post(retry_outbox),
        )
        .route(
            "/api/projects/{project_id}/tasks/{task_id}/diff",
            get(task_diff),
        )
}

#[derive(Debug, Deserialize)]
struct RepoCreateRequest {
    #[serde(default)]
    default_branch: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RemoteCreateRequest {
    name: String,
    url: String,
    #[serde(default)]
    policy: Option<String>,
    #[serde(default)]
    is_push_default: bool,
    #[serde(default)]
    is_pull_default: bool,
    #[serde(default)]
    credential_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RemotePatchRequest {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    policy: Option<String>,
    #[serde(default)]
    is_push_default: Option<bool>,
    #[serde(default)]
    is_pull_default: Option<bool>,
    #[serde(default)]
    credential_ids: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
struct CredentialCreateRequest {
    kind: String,
    #[serde(default)]
    username: Option<String>,
    secret: String,
    #[serde(default)]
    remote_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RemotePushRequest {
    #[serde(default)]
    branch_name: Option<String>,
    #[serde(default)]
    head_sha: Option<String>,
}

#[derive(Debug, Serialize)]
struct RepoPayload {
    repo_id: String,
    project_id: String,
    storage_path: String,
    default_branch: String,
    created_at: i64,
}

impl From<storage::ProjectRepo> for RepoPayload {
    fn from(repo: storage::ProjectRepo) -> Self {
        Self {
            repo_id: repo.repo_id,
            project_id: repo.project_id,
            storage_path: repo.storage_path,
            default_branch: repo.default_branch,
            created_at: repo.created_at,
        }
    }
}

#[derive(Debug, Serialize)]
struct RemotePayload {
    remote_id: String,
    repo_id: String,
    name: String,
    url: String,
    policy: String,
    is_push_default: bool,
    is_pull_default: bool,
    last_fetched_sha: Option<String>,
    divergence: Option<String>,
    suggestion: Option<String>,
    created_at: i64,
    updated_at: i64,
}

impl From<storage::RepoRemote> for RemotePayload {
    fn from(remote: storage::RepoRemote) -> Self {
        let suggestion = if remote.divergence.as_deref() == Some(DIVERGENCE_DIVERGED) {
            Some(divergence_suggestion(
                &remote.name,
                storage::ProjectRepo::default_branch_name(),
            ))
        } else {
            None
        };
        Self {
            remote_id: remote.remote_id,
            repo_id: remote.repo_id,
            name: remote.name,
            url: remote.url,
            policy: remote.policy,
            is_push_default: remote.is_push_default,
            is_pull_default: remote.is_pull_default,
            last_fetched_sha: remote.last_fetched_sha,
            divergence: remote.divergence,
            suggestion,
            created_at: remote.created_at,
            updated_at: remote.updated_at,
        }
    }
}

#[derive(Debug, Serialize)]
struct CredentialPayload {
    credential_id: String,
    repo_id: String,
    kind: String,
    username: Option<String>,
    fingerprint: String,
    created_at: i64,
}

impl From<storage::RepoCredential> for CredentialPayload {
    fn from(credential: storage::RepoCredential) -> Self {
        Self {
            credential_id: credential.credential_id,
            repo_id: credential.repo_id,
            kind: credential.kind,
            username: credential.username,
            fingerprint: credential.fingerprint,
            created_at: credential.created_at,
        }
    }
}

#[derive(Debug, Serialize)]
struct OutboxPayload {
    outbox_id: String,
    kind: String,
    project_id: String,
    session_id: Option<String>,
    execution_id: Option<String>,
    state: String,
    attempts: i64,
    last_error: Option<String>,
    next_attempt_at: Option<i64>,
    idempotency_key: String,
    payload_json: String,
}

impl From<storage::GitOutbox> for OutboxPayload {
    fn from(entry: storage::GitOutbox) -> Self {
        Self {
            outbox_id: entry.outbox_id,
            kind: entry.kind,
            project_id: entry.project_id,
            session_id: entry.session_id,
            execution_id: entry.execution_id,
            payload_json: redact_payload(&entry.payload_json),
            state: entry.state,
            attempts: entry.attempts,
            last_error: entry.last_error,
            next_attempt_at: entry.next_attempt_at,
            idempotency_key: entry.idempotency_key,
        }
    }
}

fn redact_payload(payload_json: &str) -> String {
    // The outbox payload never carries a secret by construction; this pass
    // only strips any accidental credential-shaped keys before a row is
    // served to the web UI.
    match serde_json::from_str::<Value>(payload_json) {
        Ok(Value::Object(mut object)) => {
            object.retain(|key, _| !key.contains("secret"));
            Value::Object(object).to_string()
        }
        _ => payload_json.to_owned(),
    }
}

#[derive(Debug, Serialize)]
struct DiffPayload {
    diff_text: String,
    base_sha: String,
    head_sha: String,
    branch_name: Option<String>,
    divergence: Option<String>,
}

fn bad_request(message: &str) -> HttpError {
    Box::new(json_error(StatusCode::BAD_REQUEST, message))
}

fn conflict(message: &str) -> HttpError {
    Box::new(json_error(StatusCode::CONFLICT, message))
}

fn not_found(message: &str) -> HttpError {
    Box::new(json_error(StatusCode::NOT_FOUND, message))
}

fn json<T: Serialize>(payload: &T) -> Response {
    Json(payload).into_response()
}

fn load_project(
    storage: &storage::Storage,
    project_id: &str,
) -> Result<storage::Project, HttpError> {
    storage
        .get_project(project_id)
        .map_err(storage_error)?
        .ok_or_else(|| not_found(PROJECT_NOT_FOUND))
}

/// Validate a remote URL shape at the HTTP boundary (detail for 400 hints).
async fn get_repo(
    State(state): State<AppState>,
    cookies: tower_cookies::Cookies,
    AxumPath(project_id): AxumPath<String>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let repo: Option<storage::ProjectRepo> = {
        let storage = http_try!(state.storage_guard());
        http_try!(storage.get_project_repo(&project_id).map_err(storage_error))
    };
    match repo {
        Some(repo) => json(&RepoPayload::from(repo)),
        None => not_json_not_found(),
    }
}

fn not_json_not_found() -> Response {
    json_error(StatusCode::NOT_FOUND, PROJECT_NOT_FOUND)
}

async fn create_repo(
    State(state): State<AppState>,
    cookies: tower_cookies::Cookies,
    AxumPath(project_id): AxumPath<String>,
    Json(request): Json<RepoCreateRequest>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    http_try!(create_repo_impl(
        &state,
        &project_id,
        request.default_branch.as_deref(),
        now
    ));
    let repo = {
        let storage = http_try!(state.storage_guard());
        match http_try!(storage.get_project_repo(&project_id).map_err(storage_error)) {
            Some(repo) => repo,
            None => return not_json_not_found(),
        }
    };
    (StatusCode::CREATED, Json(RepoPayload::from(repo))).into_response()
}

pub(crate) fn create_repo_impl(
    state: &AppState,
    project_id: &str,
    default_branch: Option<&str>,
    now: i64,
) -> Result<(), HttpError> {
    if let Some(branch) = default_branch {
        if branch != storage::ProjectRepo::default_branch_name() {
            return Err(bad_request("default_branch must be main"));
        }
    }
    let engine = state.git_engine();
    // Decide under the lock, mutate the filesystem without holding it:
    // `create_bare_repo` spawns git and must never run while the storage
    // mutex is held, or every other request blocks behind slow git I/O.
    // A bare repo is created *before* its row is inserted so a failed
    // creation never leaves a `project_repo` row pointing at a path that
    // does not exist; the row is then inserted once, with its real path.
    let pending: Option<String> = {
        let storage = state.storage_guard().map_err(|e| *e)?;
        let project = load_project(&storage, project_id)?;
        if !project.has_code {
            return Err(conflict(
                "project has_code is off; enable the code area first",
            ));
        }
        match storage
            .get_project_repo(project_id)
            .map_err(storage_error)?
        {
            Some(existing) if !existing.storage_path.is_empty() => return Ok(()),
            Some(existing) => Some(existing.repo_id.clone()),
            None => None,
        }
    };
    let repo_id = pending.unwrap_or_else(|| format!("fd-repo-{now}"));
    let path = engine
        .create_bare_repo(&repo_id)
        .map_err(|error| server_git_error(&error))?;
    let storage_path = path.to_string_lossy().into_owned();
    let storage = state.storage_guard().map_err(|e| *e)?;
    match storage
        .get_project_repo(project_id)
        .map_err(storage_error)?
    {
        Some(existing) if !existing.storage_path.is_empty() => Ok(()),
        Some(_) => storage
            .update_project_repo_path(project_id, &storage_path)
            .map(|_| ())
            .map_err(storage_error),
        None => storage
            .insert_project_repo(&storage::ProjectRepo {
                repo_id: repo_id.clone(),
                project_id: project_id.to_owned(),
                storage_path,
                default_branch: storage::ProjectRepo::default_branch_name().to_owned(),
                created_at: now,
            })
            .map_err(storage_error),
    }
}

fn server_git_error(message: &str) -> HttpError {
    Box::new(json_error(
        StatusCode::INTERNAL_SERVER_ERROR,
        &format!("git operation failed: {message}"),
    ))
}

async fn delete_repo(
    State(state): State<AppState>,
    cookies: tower_cookies::Cookies,
    AxumPath(project_id): AxumPath<String>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    http_try!(delete_repo_impl(&state, &project_id));
    json(&json!({ "ok": true }))
}

fn delete_repo_impl(state: &AppState, project_id: &str) -> Result<(), HttpError> {
    let engine = state.git_engine();
    let (repo_id, owned) = {
        let storage = state.storage_guard().map_err(|e| *e)?;
        let repo = match storage
            .get_project_repo(project_id)
            .map_err(storage_error)?
        {
            Some(repo) => repo,
            None => return Err(not_found(PROJECT_NOT_FOUND)),
        };
        let outbox = storage.list_git_outbox(project_id).map_err(storage_error)?;
        if outbox.iter().any(|entry| entry.state != OUTBOX_DONE) {
            return Err(conflict("repository has unfinished git actions"));
        }
        // Capture owned credentials before the cascade delete removes the
        // rows they are read from; secret files are removed afterwards.
        let owned = storage
            .repo_credential_ids(&repo.repo_id)
            .map_err(storage_error)?;
        let removed = storage
            .delete_project_repo(project_id)
            .map_err(storage_error)?;
        if !removed {
            return Err(not_found(PROJECT_NOT_FOUND));
        }
        (repo.repo_id, owned)
    };
    engine
        .remove_bare_repo(&repo_id)
        .map_err(|error| server_git_error(&error))?;
    for credential_id in owned {
        if let Err(error) = engine.remove_secret(&credential_id) {
            eprintln!(
                "hub: removing credential {} after repo delete failed: {error}",
                credential_id
            );
        }
    }
    Ok(())
}

async fn list_remotes(
    State(state): State<AppState>,
    cookies: tower_cookies::Cookies,
    AxumPath(project_id): AxumPath<String>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let remotes = {
        let storage = http_try!(state.storage_guard());
        let repo = match http_try!(storage.get_project_repo(&project_id).map_err(storage_error)) {
            Some(repo) => repo,
            None => return not_json_not_found(),
        };
        http_try!(storage
            .list_repo_remotes(&repo.repo_id)
            .map_err(storage_error))
    };
    json(
        &remotes
            .into_iter()
            .map(RemotePayload::from)
            .collect::<Vec<_>>(),
    )
}

async fn create_remote(
    State(state): State<AppState>,
    cookies: tower_cookies::Cookies,
    AxumPath(project_id): AxumPath<String>,
    Json(request): Json<RemoteCreateRequest>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let remote = http_try!(create_remote_impl(&state, &project_id, request, now));
    (StatusCode::CREATED, Json(RemotePayload::from(remote))).into_response()
}

fn create_remote_impl(
    state: &AppState,
    project_id: &str,
    request: RemoteCreateRequest,
    now: i64,
) -> Result<storage::RepoRemote, HttpError> {
    let policy = request.policy.as_deref().unwrap_or(POLICY_PULL);
    if !valid_policy(policy) {
        return Err(bad_request("policy must be pull, push or push_pull"));
    }
    if request.name.trim().is_empty() {
        return Err(bad_request("remote name must not be empty"));
    }
    let url = request.url.trim();
    if url.is_empty() {
        return Err(bad_request("remote url must not be empty"));
    }
    if !valid_remote_url(url) {
        return Err(bad_request(&format!("invalid remote url {url}")));
    }
    let storage = state.storage_guard().map_err(|e| *e)?;
    let repo = storage
        .get_project_repo(project_id)
        .map_err(storage_error)?
        .ok_or_else(|| not_found(PROJECT_NOT_FOUND))?;
    let remote_id = format!("fd-remote-{now}");
    let remote = storage::RepoRemote {
        remote_id: remote_id.clone(),
        repo_id: repo.repo_id.clone(),
        name: request.name.clone(),
        url: url.to_owned(),
        policy: policy.to_owned(),
        is_push_default: request.is_push_default,
        is_pull_default: request.is_pull_default,
        last_fetched_sha: None,
        divergence: None,
        created_at: now,
        updated_at: now,
    };
    storage
        .insert_repo_remote_with_credentials(&remote, &request.credential_ids)
        .map_err(|error| storage_client_error(&error))?;
    clear_default_flags(
        &storage,
        &repo.repo_id,
        &remote.remote_id,
        remote.is_push_default,
        remote.is_pull_default,
        now,
    )?;
    Ok(remote)
}

fn valid_remote_url(url: &str) -> bool {
    // Mirrors `storage::validate_remote_url` for the HTTP boundary so an
    // invalid shape is a 400 here, not a 500 from the storage layer.
    storage::validate_remote_url_pub(url).is_ok()
}

/// Map a storage validation rejection to a 400; genuine failures stay 500.
fn storage_client_error(error: &storage::StorageError) -> HttpError {
    if error.is_invalid() {
        match error.invalid_reason() {
            Some(reason) => bad_request(reason),
            None => bad_request(&error.to_string()),
        }
    } else {
        Box::new(json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &error.to_string(),
        ))
    }
}

fn clear_default_flags(
    storage: &storage::Storage,
    repo_id: &str,
    except_remote_id: &str,
    push_default: bool,
    pull_default: bool,
    now: i64,
) -> Result<(), HttpError> {
    let remotes = storage.list_repo_remotes(repo_id).map_err(storage_error)?;
    for mut remote in remotes {
        if remote.remote_id == except_remote_id {
            continue;
        }
        let mut changed = false;
        if push_default && remote.is_push_default {
            remote.is_push_default = false;
            changed = true;
        }
        if pull_default && remote.is_pull_default {
            remote.is_pull_default = false;
            changed = true;
        }
        if changed {
            remote.updated_at = now;
            storage.update_repo_remote(&remote).map_err(storage_error)?;
        }
    }
    Ok(())
}

async fn patch_remote(
    State(state): State<AppState>,
    cookies: tower_cookies::Cookies,
    AxumPath(remote_id): AxumPath<String>,
    Json(request): Json<RemotePatchRequest>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let remote = http_try!(patch_remote_impl(&state, &remote_id, request, now));
    json(&RemotePayload::from(remote))
}

fn patch_remote_impl(
    state: &AppState,
    remote_id: &str,
    request: RemotePatchRequest,
    now: i64,
) -> Result<storage::RepoRemote, HttpError> {
    if let Some(policy) = request.policy.as_deref() {
        if !valid_policy(policy) {
            return Err(bad_request("policy must be pull, push or push_pull"));
        }
    }
    let storage = state.storage_guard().map_err(|e| *e)?;
    let mut remote = storage
        .get_repo_remote(remote_id)
        .map_err(storage_error)?
        .ok_or_else(|| not_found("remote not found"))?;
    if let Some(name) = request.name {
        if name.trim().is_empty() {
            return Err(bad_request("remote name must not be empty"));
        }
        remote.name = name;
    }
    if let Some(url) = request.url {
        let trimmed = url.trim();
        if trimmed.is_empty() {
            return Err(bad_request("remote url must not be empty"));
        }
        if !valid_remote_url(trimmed) {
            return Err(bad_request(&format!("invalid remote url {trimmed}")));
        }
        remote.url = trimmed.to_owned();
    }
    if let Some(policy) = request.policy {
        remote.policy = policy;
    }
    if let Some(value) = request.is_push_default {
        remote.is_push_default = value;
    }
    if let Some(value) = request.is_pull_default {
        remote.is_pull_default = value;
    }
    remote.updated_at = now;
    storage.update_repo_remote(&remote).map_err(storage_error)?;
    if let Some(wanted) = request.credential_ids {
        reconcile_remote_credentials(&storage, &remote, &wanted)?;
    }
    clear_default_flags(
        &storage,
        &remote.repo_id,
        &remote.remote_id,
        remote.is_push_default,
        remote.is_pull_default,
        now,
    )?;
    Ok(remote)
}

/// Make the remote's credential links exactly the requested set: unlink
/// what is no longer listed and link what is new. Every requested id must
/// exist and belong to the remote's repository. Duplicate ids in the
/// request collapse to one link each.
fn reconcile_remote_credentials(
    storage: &storage::Storage,
    remote: &storage::RepoRemote,
    wanted: &[String],
) -> Result<(), HttpError> {
    let mut wanted_set: Vec<&str> = Vec::new();
    for credential_id in wanted {
        let credential = storage
            .get_repo_credential(credential_id)
            .map_err(storage_error)?
            .ok_or_else(|| {
                bad_request(&format!(
                    "credential {credential_id} does not exist in this repository"
                ))
            })?;
        if credential.repo_id != remote.repo_id {
            return Err(bad_request(&format!(
                "credential {credential_id} does not exist in this repository"
            )));
        }
        if !wanted_set.contains(&credential_id.as_str()) {
            wanted_set.push(credential_id.as_str());
        }
    }
    let current = storage
        .list_remote_credentials(&remote.remote_id)
        .map_err(storage_error)?;
    for link in &current {
        if !wanted_set.contains(&link.credential_id.as_str()) {
            storage
                .delete_remote_credential(link)
                .map_err(storage_error)?;
        }
    }
    for credential_id in &wanted_set {
        if !current
            .iter()
            .any(|link| link.credential_id == *credential_id)
        {
            storage
                .insert_remote_credential(&storage::RemoteCredential {
                    remote_id: remote.remote_id.clone(),
                    credential_id: (*credential_id).to_owned(),
                })
                .map_err(storage_error)?;
        }
    }
    Ok(())
}

async fn delete_credential(
    State(state): State<AppState>,
    cookies: tower_cookies::Cookies,
    AxumPath((project_id, credential_id)): AxumPath<(String, String)>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    http_try!(delete_credential_impl(&state, &project_id, &credential_id));
    json(&json!({ "ok": true }))
}

fn delete_credential_impl(
    state: &AppState,
    project_id: &str,
    credential_id: &str,
) -> Result<(), HttpError> {
    let engine = state.git_engine();
    let storage = state.storage_guard().map_err(|e| *e)?;
    let repo = storage
        .get_project_repo(project_id)
        .map_err(storage_error)?
        .ok_or_else(|| not_found(PROJECT_NOT_FOUND))?;
    let credential = storage
        .get_repo_credential(credential_id)
        .map_err(storage_error)?
        .ok_or_else(|| not_found("credential not found"))?;
    if credential.repo_id != repo.repo_id {
        return Err(not_found("credential not found"));
    }
    // Remove the plaintext secret first: if that fails the row stays and the
    // client can retry. Deleting the row first would turn a failed file
    // removal into an orphan plaintext secret no row points at, and the
    // retry would answer 404. A missing file is fine (the earlier run may
    // already have removed it).
    drop(storage);
    engine
        .remove_secret(credential_id)
        .map_err(|error| server_git_error(&error))?;
    let storage = state.storage_guard().map_err(|e| *e)?;
    let removed = storage
        .delete_repo_credential(credential_id)
        .map_err(storage_error)?;
    if !removed {
        return Err(not_found("credential not found"));
    }
    Ok(())
}

async fn retry_outbox(
    State(state): State<AppState>,
    cookies: tower_cookies::Cookies,
    AxumPath((project_id, outbox_id)): AxumPath<(String, String)>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let entry = http_try!(retry_outbox_impl(&state, &project_id, &outbox_id, now));
    json(&OutboxPayload::from(entry))
}

fn retry_outbox_impl(
    state: &AppState,
    project_id: &str,
    outbox_id: &str,
    now: i64,
) -> Result<storage::GitOutbox, HttpError> {
    let storage = state.storage_guard().map_err(|e| *e)?;
    storage
        .get_project(project_id)
        .map_err(storage_error)?
        .ok_or_else(|| not_found(PROJECT_NOT_FOUND))?;
    let entries = storage.list_git_outbox(project_id).map_err(storage_error)?;
    let entry = entries
        .into_iter()
        .find(|entry| entry.outbox_id == outbox_id)
        .ok_or_else(|| not_found("outbox entry not found"))?;
    if entry.state != "failed" {
        return Err(conflict("only a failed outbox entry can be retried"));
    }
    let requeued = storage
        .requeue_git_outbox(outbox_id, now)
        .map_err(storage_error)?;
    if !requeued {
        return Err(conflict("only a failed outbox entry can be retried"));
    }
    let refreshed = storage
        .list_git_outbox(project_id)
        .map_err(storage_error)?
        .into_iter()
        .find(|entry| entry.outbox_id == outbox_id)
        .ok_or_else(|| not_found("outbox entry not found"))?;
    Ok(refreshed)
}

async fn delete_remote(
    State(state): State<AppState>,
    cookies: tower_cookies::Cookies,
    AxumPath(remote_id): AxumPath<String>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    http_try!(delete_remote_impl(&state, &remote_id));
    json(&json!({ "ok": true }))
}

fn delete_remote_impl(state: &AppState, remote_id: &str) -> Result<(), HttpError> {
    let storage = state.storage_guard().map_err(|e| *e)?;
    let removed = storage
        .delete_repo_remote(remote_id)
        .map_err(storage_error)?;
    if !removed {
        return Err(not_found("remote not found"));
    }
    Ok(())
}

async fn list_credentials(
    State(state): State<AppState>,
    cookies: tower_cookies::Cookies,
    AxumPath(project_id): AxumPath<String>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let credentials = {
        let storage = http_try!(state.storage_guard());
        let repo = match http_try!(storage.get_project_repo(&project_id).map_err(storage_error)) {
            Some(repo) => repo,
            None => return not_json_not_found(),
        };
        http_try!(storage
            .list_repo_credentials(&repo.repo_id)
            .map_err(storage_error))
    };
    json(
        &credentials
            .into_iter()
            .map(CredentialPayload::from)
            .collect::<Vec<_>>(),
    )
}

async fn create_credential(
    State(state): State<AppState>,
    cookies: tower_cookies::Cookies,
    AxumPath(project_id): AxumPath<String>,
    Json(request): Json<CredentialCreateRequest>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let credential = http_try!(create_credential_impl(&state, &project_id, request, now));
    (
        StatusCode::CREATED,
        Json(CredentialPayload::from(credential)),
    )
        .into_response()
}

fn create_credential_impl(
    state: &AppState,
    project_id: &str,
    request: CredentialCreateRequest,
    now: i64,
) -> Result<storage::RepoCredential, HttpError> {
    if request.kind != KIND_SSH_KEY
        && request.kind != KIND_ACCESS_TOKEN
        && request.kind != KIND_BASIC
    {
        return Err(bad_request("kind must be ssh_key, token or basic"));
    }
    if request.secret.is_empty() {
        return Err(bad_request("secret must not be empty"));
    }
    let engine = state.git_engine();
    let storage = state.storage_guard().map_err(|e| *e)?;
    let repo = storage
        .get_project_repo(project_id)
        .map_err(storage_error)?
        .ok_or_else(|| not_found(PROJECT_NOT_FOUND))?;
    let credential_id = format!(
        "fd-credential-{now}-{}",
        CREDENTIAL_SEQ.fetch_add(1, Ordering::Relaxed)
    );
    let credential = storage::RepoCredential {
        credential_id: credential_id.clone(),
        repo_id: repo.repo_id.clone(),
        kind: request.kind.clone(),
        username: request.username.clone(),
        secret_ref: credential_id.clone(),
        fingerprint: credential_fingerprint(&request.secret),
        created_at: now,
    };
    engine
        .write_secret(&credential_id, &request.secret)
        .map_err(|error| server_git_error(&error))?;
    if let Err(error) =
        storage.insert_repo_credential_with_remote(&credential, request.remote_id.as_deref())
    {
        if let Err(cleanup) = engine.remove_secret(&credential_id) {
            eprintln!(
                "hub: removing orphaned credential {} failed: {cleanup}",
                credential_id
            );
        }
        return Err(storage_client_error(&error));
    }
    Ok(credential)
}

async fn fetch_remote_handler(
    State(state): State<AppState>,
    cookies: tower_cookies::Cookies,
    AxumPath(remote_id): AxumPath<String>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let entry = http_try!(enqueue_fetch(&state, &remote_id, now));
    json(&json!({ "outbox_id": entry.outbox_id, "state": entry.state }))
}

fn enqueue_fetch(
    state: &AppState,
    remote_id: &str,
    now: i64,
) -> Result<storage::GitOutbox, HttpError> {
    let storage = state.storage_guard().map_err(|e| *e)?;
    let remote = storage
        .get_repo_remote(remote_id)
        .map_err(storage_error)?
        .ok_or_else(|| not_found("remote not found"))?;
    let repo = storage
        .get_project_repo_by_id(&remote.repo_id)
        .map_err(storage_error)?
        .ok_or_else(|| not_found(PROJECT_NOT_FOUND))?;
    // One fetch per request: the key carries the request timestamp so a
    // fetch issued after the previous row reached `done` still enqueues
    // new work. The outbox idempotency key is UNIQUE across all rows, so a
    // remote-only key would turn every later fetch into a silent no-op.
    let key = format!("{OUTBOX_SYNC_REMOTE}:fetch:{remote_id}:{now}");
    let entry = storage::GitOutbox {
        outbox_id: format!("fd-outbox-{now}"),
        kind: OUTBOX_SYNC_REMOTE.to_owned(),
        project_id: repo.project_id.clone(),
        session_id: None,
        execution_id: None,
        payload_json: json!({ "remote_id": remote_id }).to_string(),
        idempotency_key: key,
        state: OUTBOX_PENDING.to_owned(),
        attempts: 0,
        last_error: None,
        next_attempt_at: None,
    };
    storage.insert_git_outbox(&entry).map_err(storage_error)
}

async fn push_remote_handler(
    State(state): State<AppState>,
    cookies: tower_cookies::Cookies,
    AxumPath(remote_id): AxumPath<String>,
    Json(request): Json<RemotePushRequest>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let entry = http_try!(enqueue_push(&state, &remote_id, request, now));
    json(&json!({ "outbox_id": entry.outbox_id, "state": entry.state }))
}

fn enqueue_push(
    state: &AppState,
    remote_id: &str,
    request: RemotePushRequest,
    now: i64,
) -> Result<storage::GitOutbox, HttpError> {
    let storage = state.storage_guard().map_err(|e| *e)?;
    let remote = storage
        .get_repo_remote(remote_id)
        .map_err(storage_error)?
        .ok_or_else(|| not_found("remote not found"))?;
    let repo = storage
        .get_project_repo_by_id(&remote.repo_id)
        .map_err(storage_error)?
        .ok_or_else(|| not_found(PROJECT_NOT_FOUND))?;
    let branch_name = request
        .branch_name
        .clone()
        .ok_or_else(|| bad_request("branch_name must not be empty"))?;
    if branch_name.trim().is_empty() {
        return Err(bad_request("branch_name must not be empty"));
    }
    if !branch_name.starts_with(TASK_BRANCH_PREFIX) {
        return Err(bad_request(&invalid_branch_reason(&branch_name)));
    }
    let head_sha = request
        .head_sha
        .clone()
        .ok_or_else(|| bad_request("head_sha must not be empty"))?;
    if head_sha.trim().is_empty() {
        return Err(bad_request("head_sha must not be empty"));
    }
    let key = format!("{OUTBOX_SYNC_REMOTE}:push:{remote_id}:{head_sha}");
    let entry = storage::GitOutbox {
        outbox_id: format!("fd-outbox-{now}"),
        kind: OUTBOX_SYNC_REMOTE.to_owned(),
        project_id: repo.project_id.clone(),
        session_id: None,
        execution_id: None,
        payload_json: json!({
            "remote_id": remote_id,
            "branch_name": branch_name,
            "head_sha": head_sha,
        })
        .to_string(),
        idempotency_key: key,
        state: OUTBOX_PENDING.to_owned(),
        attempts: 0,
        last_error: None,
        next_attempt_at: None,
    };
    storage.insert_git_outbox(&entry).map_err(storage_error)
}

async fn list_outbox(
    State(state): State<AppState>,
    cookies: tower_cookies::Cookies,
    AxumPath(project_id): AxumPath<String>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let entries = {
        let storage = http_try!(state.storage_guard());
        http_try!(storage.list_git_outbox(&project_id).map_err(storage_error))
    };
    json(
        &entries
            .into_iter()
            .map(OutboxPayload::from)
            .collect::<Vec<_>>(),
    )
}

async fn task_diff(
    State(state): State<AppState>,
    cookies: tower_cookies::Cookies,
    AxumPath((project_id, task_id)): AxumPath<(String, String)>,
) -> Response {
    let now = now_or_return!(&state);
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let payload = http_try!(task_diff_impl(&state, &project_id, &task_id));
    json(&payload)
}

fn task_diff_impl(
    state: &AppState,
    project_id: &str,
    task_id: &str,
) -> Result<DiffPayload, HttpError> {
    let engine = state.git_engine();
    let storage = state.storage_guard().map_err(|e| *e)?;
    let repo = storage
        .get_project_repo(project_id)
        .map_err(storage_error)?
        .ok_or_else(|| not_found(PROJECT_NOT_FOUND))?;
    let task = storage
        .get_session(task_id)
        .map_err(storage_error)?
        .ok_or_else(|| not_found(TASK_NOT_FOUND))?;
    if task.project_id.as_deref() != Some(project_id) {
        return Err(not_found(TASK_NOT_FOUND));
    }
    let branch = storage
        .get_task_branch(task_id)
        .map_err(storage_error)?
        .ok_or_else(|| not_found("task has no code branch"))?;
    // The diff range comes only from the recorded task_branch row:
    // `?base=` / `?head=` overrides were removed so a caller cannot widen
    // the range beyond what the dispatch actually recorded.
    let base_sha = branch.base_sha.clone();
    let head_sha = branch
        .head_sha
        .clone()
        .unwrap_or_else(|| branch.base_sha.clone());
    if base_sha.trim().is_empty() || head_sha.trim().is_empty() {
        return Err(bad_request("base and head must not be empty"));
    }
    let diff_text = engine
        .diff_range(&repo.storage_path, &base_sha, &head_sha)
        .map_err(|error| server_git_error(&error))?;
    let divergence = if branch.head_sha.is_none() {
        None
    } else {
        Some(
            match engine.is_ancestor(&repo.storage_path, &base_sha, &head_sha) {
                Ok(true) => "ok".to_owned(),
                Ok(false) => DIVERGENCE_DIVERGED.to_owned(),
                Err(_) => DIVERGENCE_DIVERGED.to_owned(),
            },
        )
    };
    Ok(DiffPayload {
        diff_text,
        base_sha,
        head_sha,
        branch_name: Some(branch.branch_name.clone()),
        divergence,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_payload_strips_secret_shaped_keys_from_objects_only() {
        let redacted = redact_payload(r#"{"branch":1,"secret_token":"x","keep":"y"}"#);
        assert!(!redacted.contains("secret_token"));
        assert!(!redacted.contains("\"x\""));
        assert!(redacted.contains("\"branch\""));
        assert!(redacted.contains("\"keep\""));
        assert_eq!(redact_payload("not json"), "not json");
        assert_eq!(redact_payload("[1,2]"), "[1,2]");
    }

    #[test]
    fn valid_remote_url_mirrors_storage_validation() {
        assert!(valid_remote_url("https://example.com/repo.git"));
        assert!(valid_remote_url("git@github.com:acme/repo.git"));
        assert!(!valid_remote_url(""));
        assert!(!valid_remote_url("ftp://example.com/repo"));
    }

    /// `storage::invalid` business rejections map to 400 with the reason in
    /// the body; genuine storage failures stay 500.
    #[tokio::test]
    async fn storage_client_error_maps_invalid_to_400_and_leaves_500() {
        use axum::body::to_bytes;

        let client_error = storage_client_error(&storage::invalid("bad remote url"));
        assert_eq!(client_error.status(), StatusCode::BAD_REQUEST);
        let body = to_bytes((*client_error).into_response().into_body(), usize::MAX)
            .await
            .expect("error body collects");
        assert!(
            String::from_utf8_lossy(&body).contains("bad remote url"),
            "400 body must carry the storage reason"
        );

        // The 500 branch needs a genuine (non-`invalid`) StorageError. The
        // hub crate has no direct `rusqlite` dependency, so produce one the
        // same way `http.rs` tests do: open a corrupt database file. The
        // storage layer raises `StorageError::Open` from the SQLite open,
        // which `is_invalid` rejects, exercising the 500 mapping.
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let corrupt =
            std::env::temp_dir().join(format!("fd-git-http-test-{stamp}-{}", std::process::id()));
        std::fs::create_dir_all(&corrupt).expect("create corrupt db dir");
        let db_path = corrupt.join("db.sqlite");
        std::fs::write(&db_path, b"not a sqlite database").expect("write corrupt database");
        let genuine_error = storage::Storage::open(&db_path)
            .err()
            .expect("open corrupt storage must fail");
        let _ = std::fs::remove_dir_all(&corrupt);
        let server_error = storage_client_error(&genuine_error);
        assert_eq!(server_error.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = to_bytes((*server_error).into_response().into_body(), usize::MAX)
            .await
            .expect("error body collects");
        // The corrupt-file open fails at schema init, not at
        // `Connection::open`, so the storage layer surfaces a Query error.
        assert!(
            String::from_utf8_lossy(&body).contains("storage query failed"),
            "500 body was: {}",
            String::from_utf8_lossy(&body)
        );
    }
}
