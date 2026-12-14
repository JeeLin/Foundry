//! Project-scoped environment profile HTTP surface.
//!
//! The router returned here is self-contained so `http::router_with_web_source`
//! can merge it without changing the existing route table. Cookie parsing is
//! installed locally; the Hub-wide router keeps ownership of its fallback and
//! static-asset layers.

use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use storage::{EnvProfile, EnvProfileMcp, EnvProfileSkill, ProfileDeleteOutcome, Session};
use tower_cookies::CookieManagerLayer;

use super::{
    active_project, json_error, now_for, require_session, stage1_id, storage_error, with_storage,
    AppState, AssetSource, HtmlSource, HttpError, MAX_REQUEST_BODY_BYTES,
};

const PROFILE_NOT_FOUND: &str = "环境档不存在";
const PROFILE_NAME_REQUIRED: &str = "环境档名称不能为空";
const PROFILE_AGENT_REQUIRED: &str = "环境档 agent_id 不能为空";
const PROFILE_IN_USE: &str = "环境档已被会话引用，不能删除";
const PROFILE_PRE_ACTIONS_INVALID: &str = "启动前动作必须是 JSON 数组";

/// Build the profile router with its own state and cookie layer. Merge it into
/// the final Hub router with `router.merge(profiles::routes(state.clone()))`.
pub fn routes(_state: AppState) -> Router<(AppState, HtmlSource, AssetSource)> {
    Router::new()
        .route(
            "/api/projects/{project_id}/profiles",
            get(list_profiles).post(create_profile),
        )
        .route(
            "/api/projects/{project_id}/profiles/{profile_id}",
            put(update_profile).delete(delete_profile),
        )
        .layer(DefaultBodyLimit::max(MAX_REQUEST_BODY_BYTES))
        .layer(CookieManagerLayer::new())
}

/// Validate the optional `profile_id` on a session-create request. The
/// reference itself lives in the dedicated `profile_id` column — this stays
/// a blank check (400 for whitespace-only ids) plus [`validate_session_profile`]
/// for existence, with no legacy marker encoding.
pub fn validate_profile_id_blank(profile_id: Option<&str>) -> Result<(), HttpError> {
    match profile_id {
        None => Ok(()),
        Some(value) if value.trim().is_empty() => Err(Box::new(json_error(
            StatusCode::BAD_REQUEST,
            PROFILE_NOT_FOUND,
        ))),
        Some(_) => Ok(()),
    }
}

/// Validate a `profile_id` supplied by the session-create body. The caller
/// stores it in the dedicated `profile_id` column (blank ids are rejected
/// first by [`validate_profile_id_blank`]).
pub fn validate_session_profile(state: &AppState, profile_id: &str) -> Result<(), HttpError> {
    let profile = with_storage(
        state.storage.lock(),
        |storage| storage.get_env_profile(profile_id),
        storage_error,
    )?;
    match profile {
        Some(_) => Ok(()),
        None => Err(Box::new(json_error(
            StatusCode::NOT_FOUND,
            PROFILE_NOT_FOUND,
        ))),
    }
}

#[derive(Debug, Deserialize)]
struct ProfileRequest {
    name: String,
    agent_id: String,
    #[serde(default)]
    provider_id: Option<String>,
    #[serde(default)]
    config_id: Option<String>,
    #[serde(default)]
    pre_actions_json: Option<String>,
    #[serde(default)]
    mcp_ids: Vec<String>,
    #[serde(default)]
    skill_ids: Vec<String>,
}

#[derive(Debug, Serialize)]
struct ProfilePayload {
    profile_id: String,
    project_id: String,
    name: String,
    agent_id: String,
    provider_id: Option<String>,
    config_id: Option<String>,
    pre_actions_json: Option<String>,
    mcp_ids: Vec<String>,
    skill_ids: Vec<String>,
    created_at: i64,
    updated_at: i64,
}

#[derive(Debug, Serialize)]
struct ProfileListPayload {
    profiles: Vec<ProfilePayload>,
}

#[derive(Debug, Serialize)]
struct DeletedProfilePayload {
    deleted: bool,
}

async fn list_profiles(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    cookies: tower_cookies::Cookies,
    Path(project_id): Path<String>,
) -> Response {
    let now = match now_for(&state) {
        Ok(now) => now,
        Err(response) => return *response,
    };
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    if let Err(response) = active_project(&state, &project_id) {
        return *response;
    }
    match with_storage(
        state.storage.lock(),
        |storage| {
            let profiles = storage.list_env_profiles(&project_id)?;
            profiles
                .into_iter()
                .map(|profile| {
                    let mcp_ids = storage
                        .list_env_profile_mcps(&profile.profile_id)?
                        .into_iter()
                        .map(|link| link.mcp_id)
                        .collect();
                    let skill_ids = storage
                        .list_env_profile_skills(&profile.profile_id)?
                        .into_iter()
                        .map(|link| link.skill_id)
                        .collect();
                    Ok((profile, mcp_ids, skill_ids))
                })
                .collect::<Result<Vec<_>, storage::StorageError>>()
        },
        storage_error,
    ) {
        Ok(rows) => Json(ProfileListPayload {
            profiles: rows
                .into_iter()
                .map(|(profile, mcp_ids, skill_ids)| profile_payload(profile, mcp_ids, skill_ids))
                .collect(),
        })
        .into_response(),
        Err(response) => *response,
    }
}

async fn create_profile(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    cookies: tower_cookies::Cookies,
    Path(project_id): Path<String>,
    Json(request): Json<ProfileRequest>,
) -> Response {
    let now = match now_for(&state) {
        Ok(now) => now,
        Err(response) => return *response,
    };
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    if let Err(response) = active_project(&state, &project_id) {
        return *response;
    }
    let name = request.name.trim();
    if name.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, PROFILE_NAME_REQUIRED);
    }
    if request.agent_id.trim().is_empty() {
        return json_error(StatusCode::BAD_REQUEST, PROFILE_AGENT_REQUIRED);
    }
    if let Err(response) = validate_pre_actions(request.pre_actions_json.as_deref()) {
        return *response;
    }
    let profile = EnvProfile {
        profile_id: stage1_id("profile", now),
        project_id: project_id.clone(),
        name: name.to_owned(),
        agent_id: request.agent_id.trim().to_owned(),
        provider_id: request.provider_id,
        config_id: request.config_id,
        pre_actions_json: request.pre_actions_json,
        created_at: now,
        updated_at: now,
    };
    let result = with_storage(
        state.storage.lock(),
        |storage| {
            storage.insert_env_profile(&profile)?;
            replace_links(
                storage,
                &profile.profile_id,
                &request.mcp_ids,
                &request.skill_ids,
            )
        },
        storage_error,
    );
    match result {
        Ok(()) => (
            StatusCode::CREATED,
            Json(profile_payload(profile, request.mcp_ids, request.skill_ids)),
        )
            .into_response(),
        Err(response) => *response,
    }
}

async fn update_profile(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    cookies: tower_cookies::Cookies,
    Path((project_id, profile_id)): Path<(String, String)>,
    Json(request): Json<ProfileRequest>,
) -> Response {
    let now = match now_for(&state) {
        Ok(now) => now,
        Err(response) => return *response,
    };
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let existing = match load_owned(&state, &project_id, &profile_id) {
        Ok(profile) => profile,
        Err(response) => return *response,
    };
    let name = request.name.trim();
    if name.is_empty() {
        return json_error(StatusCode::BAD_REQUEST, PROFILE_NAME_REQUIRED);
    }
    if request.agent_id.trim().is_empty() {
        return json_error(StatusCode::BAD_REQUEST, PROFILE_AGENT_REQUIRED);
    }
    if let Err(response) = validate_pre_actions(request.pre_actions_json.as_deref()) {
        return *response;
    }
    let profile = EnvProfile {
        profile_id: existing.profile_id,
        project_id: existing.project_id,
        name: name.to_owned(),
        agent_id: request.agent_id.trim().to_owned(),
        provider_id: request.provider_id,
        config_id: request.config_id,
        pre_actions_json: request.pre_actions_json,
        created_at: existing.created_at,
        updated_at: now,
    };
    let result = with_storage(
        state.storage.lock(),
        |storage| {
            if !storage.update_env_profile(&profile)? {
                return Ok(false);
            }
            replace_links(
                storage,
                &profile.profile_id,
                &request.mcp_ids,
                &request.skill_ids,
            )?;
            Ok(true)
        },
        storage_error,
    );
    update_result_response(result, profile, request.mcp_ids, request.skill_ids)
}

fn update_result_response(
    result: Result<bool, HttpError>,
    profile: EnvProfile,
    mcp_ids: Vec<String>,
    skill_ids: Vec<String>,
) -> Response {
    match result {
        Ok(true) => Json(profile_payload(profile, mcp_ids, skill_ids)).into_response(),
        Ok(false) => json_error(StatusCode::NOT_FOUND, PROFILE_NOT_FOUND),
        Err(response) => *response,
    }
}

async fn delete_profile(
    State((state, _, _)): State<(AppState, HtmlSource, AssetSource)>,
    cookies: tower_cookies::Cookies,
    Path((project_id, profile_id)): Path<(String, String)>,
) -> Response {
    let now = match now_for(&state) {
        Ok(now) => now,
        Err(response) => return *response,
    };
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    if let Err(response) = load_owned(&state, &project_id, &profile_id) {
        return *response;
    }
    let result = with_storage(
        state.storage.lock(),
        |storage| storage.delete_env_profile_if_unreferenced(&profile_id),
        storage_error,
    );
    delete_result_response(result)
}

fn delete_result_response(result: Result<ProfileDeleteOutcome, HttpError>) -> Response {
    match result {
        Ok(ProfileDeleteOutcome::Deleted) => {
            Json(DeletedProfilePayload { deleted: true }).into_response()
        }
        Ok(ProfileDeleteOutcome::NotFound) => json_error(StatusCode::NOT_FOUND, PROFILE_NOT_FOUND),
        Ok(ProfileDeleteOutcome::InUse) => json_error(StatusCode::CONFLICT, PROFILE_IN_USE),
        Err(response) => *response,
    }
}

fn load_owned(
    state: &AppState,
    project_id: &str,
    profile_id: &str,
) -> Result<EnvProfile, HttpError> {
    active_project(state, project_id)?;
    let profile = with_storage(
        state.storage.lock(),
        |storage| storage.get_env_profile(profile_id),
        storage_error,
    )?;
    match profile {
        Some(profile) if profile.project_id == project_id => Ok(profile),
        Some(_) | None => Err(Box::new(json_error(
            StatusCode::NOT_FOUND,
            PROFILE_NOT_FOUND,
        ))),
    }
}

fn validate_pre_actions(text: Option<&str>) -> Result<(), HttpError> {
    match text {
        None => Ok(()),
        Some(value) => match serde_json::from_str::<serde_json::Value>(value) {
            Ok(serde_json::Value::Array(_)) => Ok(()),
            Ok(_) | Err(_) => Err(Box::new(json_error(
                StatusCode::BAD_REQUEST,
                PROFILE_PRE_ACTIONS_INVALID,
            ))),
        },
    }
}

fn replace_links(
    storage: &storage::Storage,
    profile_id: &str,
    mcp_ids: &[String],
    skill_ids: &[String],
) -> Result<(), storage::StorageError> {
    for link in storage.list_env_profile_mcps(profile_id)? {
        storage.delete_env_profile_mcp(&link)?;
    }
    for link in storage.list_env_profile_skills(profile_id)? {
        storage.delete_env_profile_skill(&link)?;
    }
    for mcp_id in mcp_ids {
        storage.insert_env_profile_mcp(&EnvProfileMcp {
            profile_id: profile_id.to_owned(),
            mcp_id: mcp_id.clone(),
        })?;
    }
    for skill_id in skill_ids {
        storage.insert_env_profile_skill(&EnvProfileSkill {
            profile_id: profile_id.to_owned(),
            skill_id: skill_id.clone(),
        })?;
    }
    Ok(())
}

fn profile_payload(
    profile: EnvProfile,
    mcp_ids: Vec<String>,
    skill_ids: Vec<String>,
) -> ProfilePayload {
    ProfilePayload {
        profile_id: profile.profile_id,
        project_id: profile.project_id,
        name: profile.name,
        agent_id: profile.agent_id,
        provider_id: profile.provider_id,
        config_id: profile.config_id,
        pre_actions_json: profile.pre_actions_json,
        mcp_ids,
        skill_ids,
        created_at: profile.created_at,
        updated_at: profile.updated_at,
    }
}

/// The environment-profile id a session references: the dedicated
/// `profile_id` column only. The legacy `{"fd_profile_id":…}` marker inside
/// `allowed_agent_ids_json` is backfilled into this column on every storage
/// open (`crates/storage` migrate), so no runtime fallback decodes it.
/// `None` means no profile was selected (or a blank stored value).
pub fn session_profile_id(session: &Session) -> Option<String> {
    session
        .profile_id
        .as_deref()
        .filter(|id| !id.trim().is_empty())
        .map(str::to_owned)
}

#[allow(dead_code)]
fn session_references_profile(session: &Session, profile_id: &str) -> bool {
    session_profile_id(session).is_some_and(|found| found == profile_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::AuthState;
    use axum::body::{to_bytes, Body};
    use axum::http::{header, Method, Request};
    use protocol::vocabulary::PROJECT_STATUS_ACTIVE;
    use std::sync::Arc;
    use storage::{Project, Storage};
    use test_support::TempDb;
    use tower::ServiceExt;

    struct Fixture {
        _db: TempDb,
        app: Router,
        state: AppState,
        cookie: String,
    }

    fn fixture() -> Fixture {
        let db = TempDb::new("fd-hub-profiles", |error| {
            panic!("temp db cleanup failed: {error}")
        })
        .expect("temp db");
        let now = protocol::now_millis().expect("clock");
        let storage = Storage::open(&db.path()).expect("storage");
        let (auth, setup_token) = AuthState::open(&db.path(), now).expect("auth");
        let state = AppState::with_external_access(
            auth,
            storage,
            false,
            Arc::new(crate::git::GitEngine::new(
                &std::env::temp_dir(),
                Arc::new(crate::git::ProcessGitExecutor),
            )),
        );
        let session = {
            let mut guard = state.auth.lock().expect("auth lock");
            guard
                .setup(&setup_token, "pw", now)
                .expect("setup")
                .expect("session token")
        };
        let app = test_router(&state);
        Fixture {
            _db: db,
            app,
            state,
            cookie: format!("fd_session={session}"),
        }
    }

    fn sample_project(project_id: &str) -> Project {
        let now = protocol::now_millis().expect("clock");
        Project {
            project_id: project_id.to_owned(),
            name: "project".to_owned(),
            has_code: false,
            status: PROJECT_STATUS_ACTIVE.to_owned(),
            created_at: now,
            archived_at: None,
        }
    }

    fn insert_project(state: &AppState, project_id: &str) {
        let project = sample_project(project_id);
        let guard = state.storage.lock().expect("storage lock");
        guard.insert_project(&project).expect("insert project");
    }

    fn test_router(state: &AppState) -> Router {
        let html: HtmlSource = Arc::new(|| None);
        let asset: AssetSource = Arc::new(|_| None);
        routes(state.clone()).with_state((state.clone(), html, asset))
    }

    fn failing_clock_state(state: &AppState) -> AppState {
        AppState {
            auth: Arc::clone(&state.auth),
            storage: Arc::clone(&state.storage),
            external_access: state.external_access,
            clock: Arc::new(|| Err(protocol::ClockError::BeforeEpoch)),
            ws_idle_timeout: state.ws_idle_timeout,
            live_txs: Arc::clone(&state.live_txs),
            agent_session_lists: Arc::clone(&state.agent_session_lists),
            git: Arc::clone(&state.git),
        }
    }

    fn sample_profile() -> EnvProfile {
        EnvProfile {
            profile_id: "p1".to_owned(),
            project_id: "proj-1".to_owned(),
            name: "default".to_owned(),
            agent_id: "codex".to_owned(),
            provider_id: None,
            config_id: None,
            pre_actions_json: None,
            created_at: 1,
            updated_at: 2,
        }
    }

    async fn request(
        app: &Router,
        method: Method,
        uri: &str,
        body: &str,
        cookie: Option<&str>,
    ) -> Response {
        let mut builder = Request::builder().method(method).uri(uri);
        if let Some(cookie) = cookie {
            builder = builder.header(header::COOKIE, cookie);
        }
        app.clone()
            .oneshot(
                builder
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(body.to_owned()))
                    .expect("request"),
            )
            .await
            .expect("router")
    }

    async fn body_json(response: Response) -> serde_json::Value {
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        serde_json::from_slice(&bytes).expect("json body")
    }

    #[tokio::test]
    async fn profile_routes_cover_crud_auth_ownership_and_conflict() {
        let fixture = fixture();
        let uri = "/api/projects/proj-1/profiles";
        let body = serde_json::json!({
            "name": "default",
            "agent_id": "codex",
            "provider_id": "provider-1",
            "config_id": "config-1",
            "pre_actions_json": "[]",
            "mcp_ids": ["mcp-1"],
            "skill_ids": ["skill-1"],
        })
        .to_string();
        let unauth = request(&fixture.app, Method::GET, uri, "", None).await;
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);
        let missing = request(&fixture.app, Method::GET, uri, "", Some(&fixture.cookie)).await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        insert_project(&fixture.state, "proj-1");
        insert_project(&fixture.state, "proj-2");
        let empty = request(
            &fixture.app,
            Method::POST,
            uri,
            &serde_json::json!({"name":" ","agent_id":"codex"}).to_string(),
            Some(&fixture.cookie),
        )
        .await;
        assert_eq!(empty.status(), StatusCode::BAD_REQUEST);
        let bad_agent = request(
            &fixture.app,
            Method::POST,
            uri,
            &serde_json::json!({"name":"x","agent_id":" "}).to_string(),
            Some(&fixture.cookie),
        )
        .await;
        assert_eq!(bad_agent.status(), StatusCode::BAD_REQUEST);
        let bad_actions = request(
            &fixture.app,
            Method::POST,
            uri,
            &serde_json::json!({"name":"x","agent_id":"codex","pre_actions_json":"{}"}).to_string(),
            Some(&fixture.cookie),
        )
        .await;
        assert_eq!(bad_actions.status(), StatusCode::BAD_REQUEST);
        let invalid_actions = request(
            &fixture.app,
            Method::POST,
            uri,
            &serde_json::json!({"name":"x","agent_id":"codex","pre_actions_json":"oops"})
                .to_string(),
            Some(&fixture.cookie),
        )
        .await;
        assert_eq!(invalid_actions.status(), StatusCode::BAD_REQUEST);
        let created = request(
            &fixture.app,
            Method::POST,
            uri,
            &body,
            Some(&fixture.cookie),
        )
        .await;
        assert_eq!(created.status(), StatusCode::CREATED);
        let created = body_json(created).await;
        let profile_id = created["profile_id"]
            .as_str()
            .expect("profile id")
            .to_owned();
        assert_eq!(created["mcp_ids"][0], "mcp-1");
        let listed =
            body_json(request(&fixture.app, Method::GET, uri, "", Some(&fixture.cookie)).await)
                .await;
        assert_eq!(listed["profiles"][0]["profile_id"], profile_id);
        assert_eq!(listed["profiles"][0]["skill_ids"][0], "skill-1");
        let update_uri = format!("{uri}/{profile_id}");
        let wrong_project = format!("/api/projects/proj-2/profiles/{profile_id}");
        let wrong = request(
            &fixture.app,
            Method::PUT,
            &wrong_project,
            &body,
            Some(&fixture.cookie),
        )
        .await;
        assert_eq!(wrong.status(), StatusCode::NOT_FOUND);
        let update_body = serde_json::json!({
            "name": "updated",
            "agent_id": "claude",
            "pre_actions_json": null,
            "mcp_ids": [],
            "skill_ids": ["skill-2"],
        })
        .to_string();
        let updated = request(
            &fixture.app,
            Method::PUT,
            &update_uri,
            &update_body,
            Some(&fixture.cookie),
        )
        .await;
        assert_eq!(updated.status(), StatusCode::OK);
        let updated = body_json(updated).await;
        assert_eq!(updated["name"], "updated");
        assert_eq!(updated["skill_ids"][0], "skill-2");
        validate_profile_id_blank(Some(&profile_id)).expect("non-blank id accepted");
        validate_session_profile(&fixture.state, &profile_id).expect("profile exists");
        let now = protocol::now_millis().expect("clock");
        let session = Session {
            session_id: "session-1".to_owned(),
            node_id: "node-1".to_owned(),
            agent_id: "claude".to_owned(),
            origin: "fd_created".to_owned(),
            title: None,
            cwd: "/tmp/worktree".to_owned(),
            state: None,
            created_at: now,
            last_seq: 0,
            project_id: Some("proj-1".to_owned()),
            prompt: None,
            done_when_criteria: None,
            done_when_description: None,
            needs_human_acceptance: false,
            failure_reason: None,
            allowed_node_ids_json: None,
            allowed_agent_ids_json: None,
            profile_id: Some(profile_id.clone()),
            current_execution_id: None,
            updated_at: None,
        };
        fixture
            .state
            .storage
            .lock()
            .expect("storage lock")
            .create_session(&session)
            .expect("create session");
        let conflict = request(
            &fixture.app,
            Method::DELETE,
            &update_uri,
            "",
            Some(&fixture.cookie),
        )
        .await;
        assert_eq!(conflict.status(), StatusCode::CONFLICT);
        fixture
            .state
            .storage
            .lock()
            .expect("storage lock")
            .delete_session("session-1")
            .expect("delete session");
        let deleted = request(
            &fixture.app,
            Method::DELETE,
            &update_uri,
            "",
            Some(&fixture.cookie),
        )
        .await;
        assert_eq!(deleted.status(), StatusCode::OK);
        assert_eq!(body_json(deleted).await["deleted"], true);
        let deleted_again = request(
            &fixture.app,
            Method::DELETE,
            &update_uri,
            "",
            Some(&fixture.cookie),
        )
        .await;
        assert_eq!(deleted_again.status(), StatusCode::NOT_FOUND);
        let missing_profile = "/api/projects/proj-1/profiles/missing".to_owned();
        let missing_update = request(
            &fixture.app,
            Method::PUT,
            &missing_profile,
            &update_body,
            Some(&fixture.cookie),
        )
        .await;
        assert_eq!(missing_update.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn session_profile_id_covers_blank_missing_and_references() {
        validate_profile_id_blank(None).expect("none accepted");
        let blank = validate_profile_id_blank(Some(" ")).expect_err("blank rejected");
        assert_eq!(blank.status(), StatusCode::BAD_REQUEST);
        let fixture = fixture();
        let missing = validate_session_profile(&fixture.state, "missing").expect_err("missing");
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        let now = protocol::now_millis().expect("clock");
        let mut session = Session {
            session_id: "s".to_owned(),
            node_id: "n".to_owned(),
            agent_id: "a".to_owned(),
            origin: "fd_created".to_owned(),
            title: None,
            cwd: "/tmp".to_owned(),
            state: None,
            created_at: now,
            last_seq: 0,
            project_id: None,
            prompt: None,
            done_when_criteria: None,
            done_when_description: None,
            needs_human_acceptance: false,
            failure_reason: None,
            allowed_node_ids_json: None,
            allowed_agent_ids_json: None,
            profile_id: None,
            current_execution_id: None,
            updated_at: None,
        };
        assert!(!session_references_profile(&session, "p1"));
        session.allowed_agent_ids_json = Some("bad json".to_owned());
        assert!(!session_references_profile(&session, "p1"));
        session.allowed_agent_ids_json =
            Some(serde_json::json!({"fd_profile_id":"p1"}).to_string());
        assert!(!session_references_profile(&session, "p1"));
        session.profile_id = Some("p1".to_owned());
        assert!(session_references_profile(&session, "p1"));
        assert!(!session_references_profile(&session, "p2"));
    }

    #[tokio::test]
    async fn profile_update_runs_when_storage_reports_no_row() {
        let mut fixture = fixture();
        insert_project(&fixture.state, "proj-1");
        let body = serde_json::json!({"name":"x","agent_id":"a"}).to_string();
        let response = request(
            &fixture.app,
            Method::PUT,
            "/api/projects/proj-1/profiles/ghost",
            &body,
            Some(&fixture.cookie),
        )
        .await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        fixture.app = test_router(&fixture.state);
    }

    #[tokio::test]
    async fn profile_create_list_and_update_propagate_storage_errors() {
        let mut fixture = fixture();
        insert_project(&fixture.state, "proj-1");
        fixture
            .state
            .storage
            .lock()
            .expect("storage lock")
            .storage_conn()
            .execute_batch("DROP TABLE env_profile")
            .expect("drop table");
        let body = serde_json::json!({"name":"x","agent_id":"a"}).to_string();
        let uri = "/api/projects/proj-1/profiles";
        for method in [Method::GET, Method::POST] {
            let response = request(&fixture.app, method, uri, &body, Some(&fixture.cookie)).await;
            assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        }
        let response = request(
            &fixture.app,
            Method::PUT,
            "/api/projects/proj-1/profiles/ghost",
            &body,
            Some(&fixture.cookie),
        )
        .await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let response = request(
            &fixture.app,
            Method::DELETE,
            "/api/projects/proj-1/profiles/ghost",
            "",
            Some(&fixture.cookie),
        )
        .await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        fixture.app = test_router(&fixture.state);
    }

    #[test]
    fn result_helpers_cover_success_missing_and_error() {
        assert_eq!(
            update_result_response(Ok(true), sample_profile(), vec![], vec![]).status(),
            StatusCode::OK
        );
        assert_eq!(
            update_result_response(Ok(false), sample_profile(), vec![], vec![]).status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            update_result_response(
                Err(Box::new(json_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "storage"
                ))),
                sample_profile(),
                vec![],
                vec![],
            )
            .status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
        assert_eq!(
            delete_result_response(Ok(ProfileDeleteOutcome::Deleted)).status(),
            StatusCode::OK
        );
        assert_eq!(
            delete_result_response(Ok(ProfileDeleteOutcome::NotFound)).status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            delete_result_response(Ok(ProfileDeleteOutcome::InUse)).status(),
            StatusCode::CONFLICT
        );
        assert_eq!(
            delete_result_response(Err(Box::new(json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "storage"
            ))))
            .status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }

    #[tokio::test]
    async fn profile_routes_report_clock_failure_before_auth() {
        let mut fixture = fixture();
        let failing = failing_clock_state(&fixture.state);
        fixture.app = test_router(&failing);
        let body = serde_json::json!({"name":"x","agent_id":"a"}).to_string();
        let list = request(
            &fixture.app,
            Method::GET,
            "/api/projects/proj-1/profiles",
            "",
            Some(&fixture.cookie),
        )
        .await;
        assert_eq!(list.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let create = request(
            &fixture.app,
            Method::POST,
            "/api/projects/proj-1/profiles",
            &body,
            Some(&fixture.cookie),
        )
        .await;
        assert_eq!(create.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let update = request(
            &fixture.app,
            Method::PUT,
            "/api/projects/proj-1/profiles/p1",
            &body,
            Some(&fixture.cookie),
        )
        .await;
        assert_eq!(update.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let delete = request(
            &fixture.app,
            Method::DELETE,
            "/api/projects/proj-1/profiles/p1",
            "",
            Some(&fixture.cookie),
        )
        .await;
        assert_eq!(delete.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }
}
