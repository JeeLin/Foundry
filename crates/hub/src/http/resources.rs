//! Resource library HTTP surface: provider / MCP / skill / config CRUD.
//!
//! Plaintext secrets never enter this module's responses, audit events or
//! database rows. A secret supplied on create is written once to
//! `<data_dir>/secrets/<credential_id>` (directory `0700`, file `0600`);
//! every projection carries only the `sha256[:12]` fingerprint.

use super::*;

use axum::body::Bytes;
use axum::extract::Path as AxumPath;
use std::fs::OpenOptions;
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use storage::{Credential, NewEvent, ResourceConfig, ResourceMcp, ResourceProvider, ResourceSkill};

const RESOURCE_SESSION: &str = "hub-resources";
const AUDIT_KIND: &str = "resource_credential_created";
const AUDIT_UPDATED_KIND: &str = "resource_credential_updated";
const SECRET_DIR: &str = "secrets";
const KIND_ERROR: &str = "未知资源类型；允许 provider、mcp、skill、config";
const CREDENTIAL_NOT_FOUND: &str = "引用的凭证不存在";
const CREDENTIAL_CONFLICT: &str = "凭证指纹冲突：同名密钥文件已存在";
const RESOURCE_NOT_FOUND: &str = "资源不存在";
const INVALID_BODY: &str = "请求体不是合法的 JSON";

/// The four closed resource kinds. Anything else is a 400, never a silent
/// empty list or an accidental fall-through to another storage table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResourceKind {
    Provider,
    Mcp,
    Skill,
    Config,
}

impl ResourceKind {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "provider" => Some(Self::Provider),
            "mcp" => Some(Self::Mcp),
            "skill" => Some(Self::Skill),
            "config" => Some(Self::Config),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Provider => "provider",
            Self::Mcp => "mcp",
            Self::Skill => "skill",
            Self::Config => "config",
        }
    }
}

// ---- Request DTOs (module-local; protocol is untouched) --------------------

#[derive(Debug, Deserialize)]
struct CredentialInput {
    #[serde(default)]
    credential_id: Option<String>,
    #[serde(default)]
    secret: Option<String>,
    #[serde(default)]
    credential_name: Option<String>,
    #[serde(default)]
    credential_kind: Option<String>,
    #[serde(default)]
    credential_username: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ProviderCreate {
    name: String,
    kind: String,
    base_url: String,
    #[serde(default)]
    default_model: Option<String>,
    #[serde(flatten)]
    credential: CredentialInput,
}

#[derive(Debug, Deserialize)]
struct McpCreate {
    name: String,
    transport: String,
    #[serde(default)]
    command: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_json_string")]
    args_json: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_json_string")]
    env_json: Option<String>,
    #[serde(flatten)]
    credential: CredentialInput,
}

#[derive(Debug, Deserialize)]
struct SkillCreate {
    name: String,
    description: String,
    #[serde(deserialize_with = "deserialize_json_string")]
    files_json: String,
    builtin: bool,
    #[serde(flatten)]
    credential: CredentialInput,
}

#[derive(Debug, Deserialize)]
struct ConfigCreate {
    agent_kind: String,
    format: String,
    body: String,
    #[serde(flatten)]
    credential: CredentialInput,
}

// ---- Deserialization helpers ------------------------------------------------

fn deserialize_json_string<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    serde_json::to_string(&value).map_err(serde::de::Error::custom)
}

fn deserialize_optional_json_string<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    value
        .map(|value| serde_json::to_string(&value).map_err(serde::de::Error::custom))
        .transpose()
}

// ---- Response DTOs (only fingerprint for credentials) ----------------------

#[derive(Debug, Serialize)]
struct CredentialView {
    fingerprint: String,
}

#[derive(Debug, Serialize)]
struct ProviderView {
    provider_id: String,
    name: String,
    kind: String,
    base_url: String,
    default_model: Option<String>,
    credential: Option<CredentialView>,
}

#[derive(Debug, Serialize)]
struct McpView {
    mcp_id: String,
    name: String,
    transport: String,
    command: Option<String>,
    args_json: Option<String>,
    url: Option<String>,
    env_json: Option<String>,
    credential: Option<CredentialView>,
}

#[derive(Debug, Serialize)]
struct SkillView {
    skill_id: String,
    name: String,
    description: String,
    files_json: String,
    builtin: bool,
    credential: Option<CredentialView>,
}

#[derive(Debug, Serialize)]
struct ConfigView {
    config_id: String,
    agent_kind: String,
    format: String,
    body: String,
    credential: Option<CredentialView>,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
enum ResourceView {
    Provider(ProviderView),
    Mcp(McpView),
    Skill(SkillView),
    Config(ConfigView),
}

#[derive(Debug, Serialize)]
struct ResourceList {
    resources: Vec<ResourceView>,
}

/// Standalone router for the resource library. The lead merges this into the
/// main HTTP router with `merge(resources::routes(state.clone()))`; the cookie
/// layer is repeated here so the module can also be exercised on its own.
pub fn routes(state: AppState) -> Router {
    Router::new()
        .route(
            "/api/resources/{kind}",
            get(list_resources).post(create_resource),
        )
        .route(
            "/api/resources/{kind}/{resource_id}",
            put(update_resource).delete(delete_resource),
        )
        .layer(CookieManagerLayer::new())
        .with_state(state)
}

fn invalid_kind(raw: &str) -> Response {
    json_error(StatusCode::BAD_REQUEST, &format!("{KIND_ERROR}：{raw}"))
}

/// Resolve the base data directory the same way `main.rs` resolves the
/// database location. Secrets live beside the database, never inside a
/// project's `.foundry/` or an agent configuration directory.
fn secret_dir() -> PathBuf {
    match std::env::var_os("FDHUB_DB") {
        Some(db) => {
            let path = PathBuf::from(db);
            path.parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(std::env::temp_dir)
        }
        None => match std::env::var_os("FDHUB_DATA_DIR") {
            Some(dir) => PathBuf::from(dir),
            None => std::env::temp_dir(),
        },
    }
    .join(SECRET_DIR)
}

/// `sha256[:12]`: the digest is hex-encoded and the 12 leading characters are
/// kept. `chars().take()` avoids a raw string slice in production code.
fn fingerprint_of(secret: &str) -> String {
    let digest = Sha256::digest(secret.as_bytes());
    let encoded = hex::encode(digest);
    let short: String = encoded.chars().take(12).collect();
    format!("sha256:{short}")
}

/// Create the secret directory atomically at mode `0700` where the
/// platform supports it, so it never exists (even briefly) at the umask
/// default. An already-existing directory is tightened to `0700` when a
/// permission repair is needed.
fn ensure_secret_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = std::fs::DirBuilder::new();
        builder.mode(0o700).recursive(true);
        match builder.create(dir) {
            Ok(()) => Ok(()),
            // Already exists (race or prior run): fall through to the
            // permission repair below instead of surfacing AlreadyExists.
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            }
            Err(error) => Err(error),
        }
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)
    }
}

/// Write the plaintext secret exactly once. The directory is created with
/// mode `0700` and the new file with `0600` before any byte is written.
fn write_secret(dir: &Path, credential_id: &str, secret: &str) -> Result<(), HttpError> {
    let map = |step: &'static str, path: PathBuf| {
        move |error: std::io::Error| server_error(step, format!("{}: {error}", path.display()))
    };
    ensure_secret_dir(dir).map_err(map("secret directory", dir.to_path_buf()))?;
    let path = dir.join(credential_id);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            Box::new(json_error(StatusCode::CONFLICT, CREDENTIAL_CONFLICT))
        } else {
            map("secret file", path.clone())(error)
        }
    })?;
    #[cfg(unix)]
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
        .map_err(map("secret file permissions", path.clone()))?;
    file.write_all(secret.as_bytes())
        .map_err(map("secret file", path))
}

/// Replace an existing secret file in place (PUT credential rotation). The
/// directory keeps mode `0700` and the file mode `0600`; truncation creates
/// the file if a dangling credential row had no file yet.
fn overwrite_secret(dir: &Path, credential_id: &str, secret: &str) -> Result<(), HttpError> {
    let map = |step: &'static str, path: PathBuf| {
        move |error: std::io::Error| server_error(step, format!("{}: {error}", path.display()))
    };
    ensure_secret_dir(dir).map_err(map("secret directory", dir.to_path_buf()))?;
    let path = dir.join(credential_id);
    #[cfg(unix)]
    if path.exists() {
        // Tighten before truncate so a stale loose-mode file never widens
        // past the open below (open keeps an existing file's mode).
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .map_err(map("secret file permissions", path.clone()))?;
    }
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&path)
        .map_err(map("secret file", path.clone()))?;
    #[cfg(unix)]
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
        .map_err(map("secret file permissions", path.clone()))?;
    file.write_all(secret.as_bytes())
        .map_err(map("secret file", path))
}

/// Read back a plaintext secret written by [`write_secret`] for in-memory
/// dispatch expansion. Errors stay server-side; secrets are never logged.
pub(crate) fn read_secret(credential_id: &str) -> Result<String, HttpError> {
    let path = secret_dir().join(credential_id);
    std::fs::read_to_string(&path)
        .map_err(|error| server_error("secret file", format!("{}: {error}", path.display())))
}

/// Resolve a credential for a resource. A newly supplied secret is persisted
/// first; an existing `credential_id` is verified. The returned id is the
/// only thing stored on the resource row — never the secret itself.
fn prepare_credential(
    state: &AppState,
    now: i64,
    kind: ResourceKind,
    resource_id: &str,
    input: &CredentialInput,
) -> Result<Option<String>, HttpError> {
    if let Some(secret) = input.secret.as_deref() {
        let credential_id = stage1_id("cred", now);
        write_secret(&secret_dir(), &credential_id, secret)?;
        let fingerprint = fingerprint_of(secret);
        let credential = Credential {
            credential_id: credential_id.clone(),
            name: input
                .credential_name
                .clone()
                .unwrap_or_else(|| "resource credential".to_owned()),
            kind: input
                .credential_kind
                .clone()
                .unwrap_or_else(|| "api_key".to_owned()),
            username: input.credential_username.clone(),
            secret_ref: credential_id.clone(),
            fingerprint: fingerprint.clone(),
            created_at: now,
        };
        with_storage(
            state.storage.lock(),
            |storage| storage.insert_credential(&credential),
            storage_error,
        )?;
        let payload = serde_json::json!({
            "kind": kind.as_str(),
            "resource_id": resource_id,
            "credential_id": credential_id,
            "fingerprint": fingerprint,
        })
        .to_string();
        with_storage(
            state.storage.lock(),
            |storage| {
                storage
                    .append_event(&NewEvent {
                        session_id: RESOURCE_SESSION.to_owned(),
                        node_id: "hub".to_owned(),
                        kind: AUDIT_KIND.to_owned(),
                        payload_json: payload,
                        fd_started_at: None,
                        fd_finished_at: None,
                    })
                    .map(|_| ())
            },
            storage_error,
        )?;
        Ok(Some(credential_id))
    } else {
        match input.credential_id.as_deref() {
            Some(id) => {
                let found = with_storage(
                    state.storage.lock(),
                    |storage| storage.get_credential(id).map(|row| row.is_some()),
                    storage_error,
                )?;
                if !found {
                    return Err(Box::new(json_error(
                        StatusCode::BAD_REQUEST,
                        CREDENTIAL_NOT_FOUND,
                    )));
                }
                Ok(Some(id.to_owned()))
            }
            None => Ok(None),
        }
    }
}

fn credential_view(
    storage: &Storage,
    credential_id: Option<&str>,
) -> Result<Option<CredentialView>, storage::StorageError> {
    match credential_id {
        Some(id) => Ok(storage.get_credential(id)?.map(|row| CredentialView {
            fingerprint: row.fingerprint,
        })),
        None => Ok(None),
    }
}

fn append_credential_audit(
    state: &AppState,
    audit_kind: &str,
    kind: ResourceKind,
    resource_id: &str,
    credential_id: &str,
    fingerprint: &str,
) -> Result<(), HttpError> {
    let payload = serde_json::json!({
        "kind": kind.as_str(),
        "resource_id": resource_id,
        "credential_id": credential_id,
        "fingerprint": fingerprint,
    })
    .to_string();
    with_storage(
        state.storage.lock(),
        |storage| {
            storage
                .append_event(&NewEvent {
                    session_id: RESOURCE_SESSION.to_owned(),
                    node_id: "hub".to_owned(),
                    kind: audit_kind.to_owned(),
                    payload_json: payload,
                    fd_started_at: None,
                    fd_finished_at: None,
                })
                .map(|_| ())
        },
        storage_error,
    )
}

/// Resolve the credential for a PUT update:
/// - a non-empty `secret` rotates the target credential in place (the input
///   `credential_id` when given, otherwise the resource's current credential)
///   or creates a fresh credential when the resource had none;
/// - an empty/absent `secret` never touches any secret file: an explicit
///   `credential_id` rebinds (verified to exist), otherwise the current
///   credential is preserved.
fn resolve_update_credential(
    state: &AppState,
    now: i64,
    kind: ResourceKind,
    resource_id: &str,
    input: &CredentialInput,
    existing_credential_id: Option<&str>,
) -> Result<Option<String>, HttpError> {
    let secret = input.secret.as_deref().filter(|secret| !secret.is_empty());
    if let Some(secret) = secret {
        let target_id = input.credential_id.as_deref().or(existing_credential_id);
        if let Some(target_id) = target_id {
            let credential = with_storage(
                state.storage.lock(),
                |storage| storage.get_credential(target_id),
                storage_error,
            )?;
            match credential {
                Some(mut row) => {
                    overwrite_secret(&secret_dir(), &row.secret_ref, secret)?;
                    row.fingerprint = fingerprint_of(secret);
                    if let Some(name) = &input.credential_name {
                        row.name = name.clone();
                    }
                    if let Some(credential_kind) = &input.credential_kind {
                        row.kind = credential_kind.clone();
                    }
                    if let Some(username) = &input.credential_username {
                        row.username = Some(username.clone());
                    }
                    let fingerprint = row.fingerprint.clone();
                    with_storage(
                        state.storage.lock(),
                        |storage| storage.update_credential(&row).map(|_| ()),
                        storage_error,
                    )?;
                    append_credential_audit(
                        state,
                        AUDIT_UPDATED_KIND,
                        kind,
                        resource_id,
                        target_id,
                        &fingerprint,
                    )?;
                    return Ok(Some(target_id.to_owned()));
                }
                None => {
                    // An explicitly named credential must exist; a dangling
                    // existing reference falls through to creating a fresh one.
                    if input.credential_id.is_some() {
                        return Err(Box::new(json_error(
                            StatusCode::BAD_REQUEST,
                            CREDENTIAL_NOT_FOUND,
                        )));
                    }
                }
            }
        }
        prepare_credential(state, now, kind, resource_id, input)
    } else {
        match input.credential_id.as_deref() {
            Some(id) => {
                let found = with_storage(
                    state.storage.lock(),
                    |storage| storage.get_credential(id).map(|row| row.is_some()),
                    storage_error,
                )?;
                if !found {
                    return Err(Box::new(json_error(
                        StatusCode::BAD_REQUEST,
                        CREDENTIAL_NOT_FOUND,
                    )));
                }
                Ok(Some(id.to_owned()))
            }
            None => Ok(existing_credential_id.map(str::to_owned)),
        }
    }
}

/// The credential a resource currently references: outer `None` means the
/// resource itself does not exist.
fn resource_credential_id(
    storage: &Storage,
    kind: ResourceKind,
    resource_id: &str,
) -> Result<Option<Option<String>>, storage::StorageError> {
    match kind {
        ResourceKind::Provider => Ok(storage
            .list_providers()?
            .into_iter()
            .find(|row| row.provider_id == resource_id)
            .map(|row| row.credential_id)),
        ResourceKind::Mcp => Ok(storage
            .list_mcps()?
            .into_iter()
            .find(|row| row.mcp_id == resource_id)
            .map(|row| row.credential_id)),
        ResourceKind::Skill => Ok(storage
            .list_skills()?
            .into_iter()
            .find(|row| row.skill_id == resource_id)
            .map(|row| row.credential_id)),
        ResourceKind::Config => Ok(storage
            .list_configs()?
            .into_iter()
            .find(|row| row.config_id == resource_id)
            .map(|row| row.credential_id)),
    }
}

/// Whether any resource other than `(exclude_kind, exclude_id)` still
/// references the credential. Shared credentials are never deleted from
/// under a remaining owner.
fn credential_in_use_excluding(
    storage: &Storage,
    credential_id: &str,
    exclude_kind: ResourceKind,
    exclude_id: &str,
) -> Result<bool, storage::StorageError> {
    for row in storage.list_providers()? {
        if row.credential_id.as_deref() == Some(credential_id)
            && !(exclude_kind == ResourceKind::Provider && row.provider_id == exclude_id)
        {
            return Ok(true);
        }
    }
    for row in storage.list_mcps()? {
        if row.credential_id.as_deref() == Some(credential_id)
            && !(exclude_kind == ResourceKind::Mcp && row.mcp_id == exclude_id)
        {
            return Ok(true);
        }
    }
    for row in storage.list_skills()? {
        if row.credential_id.as_deref() == Some(credential_id)
            && !(exclude_kind == ResourceKind::Skill && row.skill_id == exclude_id)
        {
            return Ok(true);
        }
    }
    for row in storage.list_configs()? {
        if row.credential_id.as_deref() == Some(credential_id)
            && !(exclude_kind == ResourceKind::Config && row.config_id == exclude_id)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Delete a credential's secret file and then its row. A missing file is
/// already the desired end state; any other removal failure is returned as
/// a visible server error, never swallowed.
fn delete_credential_files(state: &AppState, credential_id: &str) -> Result<(), HttpError> {
    let credential = with_storage(
        state.storage.lock(),
        |storage| storage.get_credential(credential_id),
        storage_error,
    )?;
    if let Some(credential) = credential {
        let path = secret_dir().join(&credential.secret_ref);
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(server_error(
                    "secret file delete",
                    format!("{}: {error}", path.display()),
                ));
            }
        }
    }
    with_storage(
        state.storage.lock(),
        |storage| storage.delete_credential(credential_id).map(|_| ()),
        storage_error,
    )
}

/// After a PUT rebind, remove the superseded credential once no other
/// resource references it.
fn cleanup_superseded_credential(
    state: &AppState,
    kind: ResourceKind,
    resource_id: &str,
    old: Option<&str>,
    new: Option<&str>,
) -> Result<(), HttpError> {
    let Some(old) = old else {
        return Ok(());
    };
    if new == Some(old) {
        return Ok(());
    }
    let in_use = with_storage(
        state.storage.lock(),
        |storage| credential_in_use_excluding(storage, old, kind, resource_id),
        storage_error,
    )?;
    if !in_use {
        delete_credential_files(state, old)?;
    }
    Ok(())
}

// ---- Handlers --------------------------------------------------------------

async fn list_resources(
    State(state): State<AppState>,
    AxumPath(raw_kind): AxumPath<String>,
    cookies: Cookies,
) -> Response {
    let kind = match ResourceKind::parse(&raw_kind) {
        Some(kind) => kind,
        None => return invalid_kind(&raw_kind),
    };
    let now = match now_for(&state) {
        Ok(now) => now,
        Err(response) => return *response,
    };
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let result = with_storage(
        state.storage.lock(),
        |storage| -> Result<Vec<ResourceView>, storage::StorageError> {
            let mut resources = Vec::new();
            match kind {
                ResourceKind::Provider => {
                    for row in storage.list_providers()? {
                        let credential = credential_view(storage, row.credential_id.as_deref())?;
                        resources.push(ResourceView::Provider(ProviderView {
                            provider_id: row.provider_id,
                            name: row.name,
                            kind: row.kind,
                            base_url: row.base_url,
                            default_model: row.default_model,
                            credential,
                        }));
                    }
                }
                ResourceKind::Mcp => {
                    for row in storage.list_mcps()? {
                        let credential = credential_view(storage, row.credential_id.as_deref())?;
                        resources.push(ResourceView::Mcp(McpView {
                            mcp_id: row.mcp_id,
                            name: row.name,
                            transport: row.transport,
                            command: row.command,
                            args_json: row.args_json,
                            url: row.url,
                            env_json: row.env_json,
                            credential,
                        }));
                    }
                }
                ResourceKind::Skill => {
                    for row in storage.list_skills()? {
                        let credential = credential_view(storage, row.credential_id.as_deref())?;
                        resources.push(ResourceView::Skill(SkillView {
                            skill_id: row.skill_id,
                            name: row.name,
                            description: row.description,
                            files_json: row.files_json,
                            builtin: row.builtin,
                            credential,
                        }));
                    }
                }
                ResourceKind::Config => {
                    for row in storage.list_configs()? {
                        let credential = credential_view(storage, row.credential_id.as_deref())?;
                        resources.push(ResourceView::Config(ConfigView {
                            config_id: row.config_id,
                            agent_kind: row.agent_kind,
                            format: row.format,
                            body: row.body,
                            credential,
                        }));
                    }
                }
            }
            Ok(resources)
        },
        storage_error,
    );
    match result {
        Ok(resources) => Json(ResourceList { resources }).into_response(),
        Err(response) => *response,
    }
}

async fn create_resource(
    State(state): State<AppState>,
    AxumPath(raw_kind): AxumPath<String>,
    cookies: Cookies,
    body: Bytes,
) -> Response {
    let kind = match ResourceKind::parse(&raw_kind) {
        Some(kind) => kind,
        None => return invalid_kind(&raw_kind),
    };
    let now = match now_for(&state) {
        Ok(now) => now,
        Err(response) => return *response,
    };
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let text = match String::from_utf8(body.to_vec()) {
        Ok(text) => text,
        Err(_) => return json_error(StatusCode::BAD_REQUEST, INVALID_BODY),
    };
    let view = match kind {
        ResourceKind::Provider => match serde_json::from_str::<ProviderCreate>(&text) {
            Ok(request) => match create_provider(&state, now, request) {
                Ok(view) => view,
                Err(response) => return *response,
            },
            Err(_) => return json_error(StatusCode::BAD_REQUEST, INVALID_BODY),
        },
        ResourceKind::Mcp => match serde_json::from_str::<McpCreate>(&text) {
            Ok(request) => match create_mcp(&state, now, request) {
                Ok(view) => view,
                Err(response) => return *response,
            },
            Err(_) => return json_error(StatusCode::BAD_REQUEST, INVALID_BODY),
        },
        ResourceKind::Skill => match serde_json::from_str::<SkillCreate>(&text) {
            Ok(request) => match create_skill(&state, now, request) {
                Ok(view) => view,
                Err(response) => return *response,
            },
            Err(_) => return json_error(StatusCode::BAD_REQUEST, INVALID_BODY),
        },
        ResourceKind::Config => match serde_json::from_str::<ConfigCreate>(&text) {
            Ok(request) => match create_config(&state, now, request) {
                Ok(view) => view,
                Err(response) => return *response,
            },
            Err(_) => return json_error(StatusCode::BAD_REQUEST, INVALID_BODY),
        },
    };
    (StatusCode::CREATED, Json(view)).into_response()
}

fn create_provider(
    state: &AppState,
    now: i64,
    request: ProviderCreate,
) -> Result<ResourceView, HttpError> {
    let provider_id = stage1_id("provider", now);
    let credential_id = prepare_credential(
        state,
        now,
        ResourceKind::Provider,
        &provider_id,
        &request.credential,
    )?;
    let row = ResourceProvider {
        provider_id: provider_id.clone(),
        name: request.name,
        kind: request.kind,
        base_url: request.base_url,
        credential_id: credential_id.clone(),
        default_model: request.default_model,
    };
    with_storage(
        state.storage.lock(),
        |storage| storage.insert_provider(&row),
        storage_error,
    )?;
    let credential = with_storage(
        state.storage.lock(),
        |storage| credential_view(storage, credential_id.as_deref()),
        storage_error,
    )?;
    Ok(ResourceView::Provider(ProviderView {
        provider_id,
        name: row.name,
        kind: row.kind,
        base_url: row.base_url,
        default_model: row.default_model,
        credential,
    }))
}

fn create_mcp(state: &AppState, now: i64, request: McpCreate) -> Result<ResourceView, HttpError> {
    let mcp_id = stage1_id("mcp", now);
    let credential_id =
        prepare_credential(state, now, ResourceKind::Mcp, &mcp_id, &request.credential)?;
    let row = ResourceMcp {
        mcp_id: mcp_id.clone(),
        name: request.name,
        transport: request.transport,
        command: request.command,
        args_json: request.args_json,
        url: request.url,
        credential_id: credential_id.clone(),
        env_json: request.env_json,
    };
    with_storage(
        state.storage.lock(),
        |storage| storage.insert_mcp(&row),
        storage_error,
    )?;
    let credential = with_storage(
        state.storage.lock(),
        |storage| credential_view(storage, credential_id.as_deref()),
        storage_error,
    )?;
    Ok(ResourceView::Mcp(McpView {
        mcp_id,
        name: row.name,
        transport: row.transport,
        command: row.command,
        args_json: row.args_json,
        url: row.url,
        env_json: row.env_json,
        credential,
    }))
}

fn create_skill(
    state: &AppState,
    now: i64,
    request: SkillCreate,
) -> Result<ResourceView, HttpError> {
    let skill_id = stage1_id("skill", now);
    let credential_id = prepare_credential(
        state,
        now,
        ResourceKind::Skill,
        &skill_id,
        &request.credential,
    )?;
    let row = ResourceSkill {
        skill_id: skill_id.clone(),
        name: request.name,
        description: request.description,
        files_json: request.files_json,
        builtin: request.builtin,
        credential_id: credential_id.clone(),
    };
    with_storage(
        state.storage.lock(),
        |storage| storage.insert_skill(&row),
        storage_error,
    )?;
    let credential = with_storage(
        state.storage.lock(),
        |storage| credential_view(storage, credential_id.as_deref()),
        storage_error,
    )?;
    Ok(ResourceView::Skill(SkillView {
        skill_id,
        name: row.name,
        description: row.description,
        files_json: row.files_json,
        builtin: row.builtin,
        credential,
    }))
}

fn create_config(
    state: &AppState,
    now: i64,
    request: ConfigCreate,
) -> Result<ResourceView, HttpError> {
    let config_id = stage1_id("config", now);
    let credential_id = prepare_credential(
        state,
        now,
        ResourceKind::Config,
        &config_id,
        &request.credential,
    )?;
    let row = ResourceConfig {
        config_id: config_id.clone(),
        agent_kind: request.agent_kind,
        format: request.format,
        body: request.body,
        credential_id: credential_id.clone(),
    };
    with_storage(
        state.storage.lock(),
        |storage| storage.insert_config(&row),
        storage_error,
    )?;
    let credential = with_storage(
        state.storage.lock(),
        |storage| credential_view(storage, credential_id.as_deref()),
        storage_error,
    )?;
    Ok(ResourceView::Config(ConfigView {
        config_id,
        agent_kind: row.agent_kind,
        format: row.format,
        body: row.body,
        credential,
    }))
}

async fn update_resource(
    State(state): State<AppState>,
    AxumPath((raw_kind, resource_id)): AxumPath<(String, String)>,
    cookies: Cookies,
    body: Bytes,
) -> Response {
    let kind = match ResourceKind::parse(&raw_kind) {
        Some(kind) => kind,
        None => return invalid_kind(&raw_kind),
    };
    let now = match now_for(&state) {
        Ok(now) => now,
        Err(response) => return *response,
    };
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let text = match String::from_utf8(body.to_vec()) {
        Ok(text) => text,
        Err(_) => return json_error(StatusCode::BAD_REQUEST, INVALID_BODY),
    };
    let view = match kind {
        ResourceKind::Provider => match serde_json::from_str::<ProviderCreate>(&text) {
            Ok(request) => match update_provider(&state, now, &resource_id, request) {
                Ok(view) => view,
                Err(response) => return *response,
            },
            Err(_) => return json_error(StatusCode::BAD_REQUEST, INVALID_BODY),
        },
        ResourceKind::Mcp => match serde_json::from_str::<McpCreate>(&text) {
            Ok(request) => match update_mcp(&state, now, &resource_id, request) {
                Ok(view) => view,
                Err(response) => return *response,
            },
            Err(_) => return json_error(StatusCode::BAD_REQUEST, INVALID_BODY),
        },
        ResourceKind::Skill => match serde_json::from_str::<SkillCreate>(&text) {
            Ok(request) => match update_skill(&state, now, &resource_id, request) {
                Ok(view) => view,
                Err(response) => return *response,
            },
            Err(_) => return json_error(StatusCode::BAD_REQUEST, INVALID_BODY),
        },
        ResourceKind::Config => match serde_json::from_str::<ConfigCreate>(&text) {
            Ok(request) => match update_config(&state, now, &resource_id, request) {
                Ok(view) => view,
                Err(response) => return *response,
            },
            Err(_) => return json_error(StatusCode::BAD_REQUEST, INVALID_BODY),
        },
    };
    (StatusCode::OK, Json(view)).into_response()
}

fn existing_credential_for_update(
    state: &AppState,
    kind: ResourceKind,
    resource_id: &str,
) -> Result<Option<String>, HttpError> {
    let existing = with_storage(
        state.storage.lock(),
        |storage| resource_credential_id(storage, kind, resource_id),
        storage_error,
    )?;
    match existing {
        Some(credential_id) => Ok(credential_id),
        None => Err(Box::new(json_error(
            StatusCode::NOT_FOUND,
            RESOURCE_NOT_FOUND,
        ))),
    }
}

/// Shared PUT orchestration for all four resource kinds: resolve the
/// credential, persist the row built by `build` (which receives the resolved
/// `credential_id`), 404 when storage reports no change, clean up a
/// superseded credential, then project the row with `view`. Each kind keeps
/// only a thin wrapper that builds its row and view.
struct ResourceUpdate<'a, R, B, P, V>
where
    B: FnOnce(Option<String>) -> Result<R, HttpError>,
    P: FnOnce(&AppState, &R) -> Result<bool, HttpError>,
    V: FnOnce(&R, Option<CredentialView>) -> ResourceView,
{
    state: &'a AppState,
    now: i64,
    kind: ResourceKind,
    resource_id: &'a str,
    input: &'a CredentialInput,
    build: B,
    persist: P,
    view: V,
}

fn update_resource_with_credential<R, B, P, V>(
    call: ResourceUpdate<'_, R, B, P, V>,
) -> Result<ResourceView, HttpError>
where
    B: FnOnce(Option<String>) -> Result<R, HttpError>,
    P: FnOnce(&AppState, &R) -> Result<bool, HttpError>,
    V: FnOnce(&R, Option<CredentialView>) -> ResourceView,
{
    let ResourceUpdate {
        state,
        now,
        kind,
        resource_id,
        input,
        build,
        persist,
        view,
    } = call;
    let existing_credential_id = existing_credential_for_update(state, kind, resource_id)?;
    let credential_id = resolve_update_credential(
        state,
        now,
        kind,
        resource_id,
        input,
        existing_credential_id.as_deref(),
    )?;
    let row = build(credential_id.clone())?;
    let changed = persist(state, &row)?;
    if !changed {
        return Err(Box::new(json_error(
            StatusCode::NOT_FOUND,
            RESOURCE_NOT_FOUND,
        )));
    }
    cleanup_superseded_credential(
        state,
        kind,
        resource_id,
        existing_credential_id.as_deref(),
        credential_id.as_deref(),
    )?;
    let credential = with_storage(
        state.storage.lock(),
        |storage| credential_view(storage, credential_id.as_deref()),
        storage_error,
    )?;
    Ok(view(&row, credential))
}

fn update_provider(
    state: &AppState,
    now: i64,
    provider_id: &str,
    request: ProviderCreate,
) -> Result<ResourceView, HttpError> {
    let ProviderCreate {
        name,
        kind: provider_kind,
        base_url,
        credential,
        default_model,
    } = request;
    update_resource_with_credential(ResourceUpdate {
        state,
        now,
        kind: ResourceKind::Provider,
        resource_id: provider_id,
        input: &credential,
        build: move |credential_id| {
            Ok(ResourceProvider {
                provider_id: provider_id.to_owned(),
                name,
                kind: provider_kind,
                base_url,
                credential_id,
                default_model,
            })
        },
        persist: |state: &AppState, row: &ResourceProvider| {
            with_storage(
                state.storage.lock(),
                |storage| storage.update_provider(row),
                storage_error,
            )
        },
        view: |row: &ResourceProvider, credential| {
            ResourceView::Provider(ProviderView {
                provider_id: provider_id.to_owned(),
                name: row.name.clone(),
                kind: row.kind.clone(),
                base_url: row.base_url.clone(),
                default_model: row.default_model.clone(),
                credential,
            })
        },
    })
}

fn update_mcp(
    state: &AppState,
    now: i64,
    mcp_id: &str,
    request: McpCreate,
) -> Result<ResourceView, HttpError> {
    let McpCreate {
        name,
        transport,
        command,
        args_json,
        url,
        credential,
        env_json,
    } = request;
    update_resource_with_credential(ResourceUpdate {
        state,
        now,
        kind: ResourceKind::Mcp,
        resource_id: mcp_id,
        input: &credential,
        build: move |credential_id| {
            Ok(ResourceMcp {
                mcp_id: mcp_id.to_owned(),
                name,
                transport,
                command,
                args_json,
                url,
                credential_id,
                env_json,
            })
        },
        persist: |state: &AppState, row: &ResourceMcp| {
            with_storage(
                state.storage.lock(),
                |storage| storage.update_mcp(row),
                storage_error,
            )
        },
        view: |row: &ResourceMcp, credential| {
            ResourceView::Mcp(McpView {
                mcp_id: mcp_id.to_owned(),
                name: row.name.clone(),
                transport: row.transport.clone(),
                command: row.command.clone(),
                args_json: row.args_json.clone(),
                url: row.url.clone(),
                env_json: row.env_json.clone(),
                credential,
            })
        },
    })
}

fn update_skill(
    state: &AppState,
    now: i64,
    skill_id: &str,
    request: SkillCreate,
) -> Result<ResourceView, HttpError> {
    let SkillCreate {
        name,
        description,
        files_json,
        builtin,
        credential,
    } = request;
    update_resource_with_credential(ResourceUpdate {
        state,
        now,
        kind: ResourceKind::Skill,
        resource_id: skill_id,
        input: &credential,
        build: move |credential_id| {
            Ok(ResourceSkill {
                skill_id: skill_id.to_owned(),
                name,
                description,
                files_json,
                builtin,
                credential_id,
            })
        },
        persist: |state: &AppState, row: &ResourceSkill| {
            with_storage(
                state.storage.lock(),
                |storage| storage.update_skill(row),
                storage_error,
            )
        },
        view: |row: &ResourceSkill, credential| {
            ResourceView::Skill(SkillView {
                skill_id: skill_id.to_owned(),
                name: row.name.clone(),
                description: row.description.clone(),
                files_json: row.files_json.clone(),
                builtin: row.builtin,
                credential,
            })
        },
    })
}

fn update_config(
    state: &AppState,
    now: i64,
    config_id: &str,
    request: ConfigCreate,
) -> Result<ResourceView, HttpError> {
    let ConfigCreate {
        agent_kind,
        format,
        body,
        credential,
    } = request;
    update_resource_with_credential(ResourceUpdate {
        state,
        now,
        kind: ResourceKind::Config,
        resource_id: config_id,
        input: &credential,
        build: move |credential_id| {
            Ok(ResourceConfig {
                config_id: config_id.to_owned(),
                agent_kind,
                format,
                body,
                credential_id,
            })
        },
        persist: |state: &AppState, row: &ResourceConfig| {
            with_storage(
                state.storage.lock(),
                |storage| storage.update_config(row),
                storage_error,
            )
        },
        view: |row: &ResourceConfig, credential| {
            ResourceView::Config(ConfigView {
                config_id: config_id.to_owned(),
                agent_kind: row.agent_kind.clone(),
                format: row.format.clone(),
                body: row.body.clone(),
                credential,
            })
        },
    })
}

/// Find the first environment profile that still references a resource.
/// A readable profile id is returned so the 409 body explains the blocker
/// instead of silently unbinding anything.
fn referenced_by_profile(
    storage: &Storage,
    kind: ResourceKind,
    resource_id: &str,
) -> Result<Option<String>, storage::StorageError> {
    for project in storage.list_projects()? {
        for profile in storage.list_env_profiles(&project.project_id)? {
            match kind {
                ResourceKind::Provider => {
                    if profile.provider_id.as_deref() == Some(resource_id) {
                        return Ok(Some(profile.profile_id));
                    }
                }
                ResourceKind::Config => {
                    if profile.config_id.as_deref() == Some(resource_id) {
                        return Ok(Some(profile.profile_id));
                    }
                }
                ResourceKind::Mcp => {
                    for link in storage.list_env_profile_mcps(&profile.profile_id)? {
                        if link.mcp_id == resource_id {
                            return Ok(Some(profile.profile_id));
                        }
                    }
                }
                ResourceKind::Skill => {
                    for link in storage.list_env_profile_skills(&profile.profile_id)? {
                        if link.skill_id == resource_id {
                            return Ok(Some(profile.profile_id));
                        }
                    }
                }
            }
        }
    }
    Ok(None)
}

async fn delete_resource(
    State(state): State<AppState>,
    AxumPath((raw_kind, resource_id)): AxumPath<(String, String)>,
    cookies: Cookies,
) -> Response {
    let kind = match ResourceKind::parse(&raw_kind) {
        Some(kind) => kind,
        None => return invalid_kind(&raw_kind),
    };
    let now = match now_for(&state) {
        Ok(now) => now,
        Err(response) => return *response,
    };
    if let Err(response) = require_session(&state, &cookies, now) {
        return *response;
    }
    let referenced = match with_storage(
        state.storage.lock(),
        |storage| referenced_by_profile(storage, kind, &resource_id),
        storage_error,
    ) {
        Ok(referenced) => referenced,
        Err(response) => return *response,
    };
    if let Some(profile_id) = referenced {
        return json_error(
            StatusCode::CONFLICT,
            &format!("资源被环境档 {profile_id} 引用，不能删除"),
        );
    }
    // The resource row goes away together with its credential: the secret
    // file and the credential row are removed first (only when no other
    // resource still references that credential), so a cleanup failure
    // surfaces as a visible server error while the resource itself stays
    // intact for a retry.
    let existing = match with_storage(
        state.storage.lock(),
        |storage| resource_credential_id(storage, kind, &resource_id),
        storage_error,
    ) {
        Ok(existing) => existing,
        Err(response) => return *response,
    };
    let Some(credential_id) = existing else {
        return json_error(StatusCode::NOT_FOUND, RESOURCE_NOT_FOUND);
    };
    if let Some(credential_id) = credential_id.as_deref() {
        let in_use = match with_storage(
            state.storage.lock(),
            |storage| credential_in_use_excluding(storage, credential_id, kind, &resource_id),
            storage_error,
        ) {
            Ok(in_use) => in_use,
            Err(response) => return *response,
        };
        if !in_use {
            if let Err(response) = delete_credential_files(&state, credential_id) {
                return *response;
            }
        }
    }
    let deleted = with_storage(
        state.storage.lock(),
        |storage| -> Result<bool, storage::StorageError> {
            match kind {
                ResourceKind::Provider => storage.delete_provider(&resource_id),
                ResourceKind::Mcp => storage.delete_mcp(&resource_id),
                ResourceKind::Skill => storage.delete_skill(&resource_id),
                ResourceKind::Config => storage.delete_config(&resource_id),
            }
        },
        storage_error,
    );
    match deleted {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => json_error(StatusCode::NOT_FOUND, RESOURCE_NOT_FOUND),
        Err(response) => *response,
    }
}

// ---- Tests -----------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{to_bytes, Body};
    use axum::http::{header, Method, Request};
    use serde_json::Value;
    use std::ffi::OsString;
    use std::sync::MutexGuard;
    use storage::{EnvProfileMcp, EnvProfileSkill};
    use test_support::TempDb;
    use tower::ServiceExt;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    const LOG_PROBE_SECRET: &str = "sk-resource-log-probe-secret";

    struct EnvGuard {
        previous_db: Option<OsString>,
        previous_data: Option<OsString>,
        _lock: MutexGuard<'static, ()>,
    }

    impl EnvGuard {
        fn set_data_dir(path: &Path) -> Self {
            Self::change(Some(path), None)
        }

        fn set_db(db: &Path) -> Self {
            Self::change(None, Some(db))
        }

        fn clear() -> Self {
            Self::change(None, None)
        }

        fn change(data_dir: Option<&Path>, db: Option<&Path>) -> Self {
            let lock = ENV_LOCK.lock().expect("env lock");
            let previous_db = std::env::var_os("FDHUB_DB");
            let previous_data = std::env::var_os("FDHUB_DATA_DIR");
            match db {
                Some(path) => std::env::set_var("FDHUB_DB", path),
                None => std::env::remove_var("FDHUB_DB"),
            }
            match data_dir {
                Some(path) => std::env::set_var("FDHUB_DATA_DIR", path),
                None => std::env::remove_var("FDHUB_DATA_DIR"),
            }
            Self {
                previous_db,
                previous_data,
                _lock: lock,
            }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            match &self.previous_db {
                Some(value) => std::env::set_var("FDHUB_DB", value),
                None => std::env::remove_var("FDHUB_DB"),
            }
            match &self.previous_data {
                Some(value) => std::env::set_var("FDHUB_DATA_DIR", value),
                None => std::env::remove_var("FDHUB_DATA_DIR"),
            }
        }
    }

    struct Fixture {
        _db: TempDb,
        app: Router,
        state: AppState,
        session: String,
    }

    impl Fixture {
        async fn request(&self, method: Method, uri: &str, body: &str) -> Response {
            let request = Request::builder()
                .method(method)
                .uri(uri)
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::COOKIE, format!("fd_session={}", self.session))
                .body(Body::from(body.to_owned()))
                .expect("build request");
            self.app.clone().oneshot(request).await.expect("router")
        }

        async fn anonymous(&self, method: Method, uri: &str) -> Response {
            let request = Request::builder()
                .method(method)
                .uri(uri)
                .body(Body::empty())
                .expect("build request");
            self.app.clone().oneshot(request).await.expect("router")
        }
    }

    fn fixture() -> Fixture {
        let db =
            TempDb::new("fd-resources", |error| eprintln!("cleanup: {error}")).expect("temp db");
        let storage = Storage::open(&db.path()).expect("open storage");
        let now = protocol::now_millis().expect("clock");
        let (mut auth, setup_token) = AuthState::open(&db.path(), now).expect("auth");
        let session = auth
            .setup(&setup_token, "pw", now)
            .expect("setup")
            .expect("session");
        let state = AppState::with_external_access(
            auth,
            storage,
            false,
            Arc::new(crate::git::GitEngine::new(
                &std::env::temp_dir(),
                Arc::new(crate::git::ProcessGitExecutor),
            )),
        );
        let app = routes(state.clone());
        Fixture {
            _db: db,
            app,
            state,
            session,
        }
    }

    async fn body_json(response: Response) -> Value {
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("collect body");
        serde_json::from_slice(&bytes).expect("json body")
    }

    async fn body_text(response: Response) -> String {
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("collect body");
        String::from_utf8(bytes.to_vec()).expect("utf8 body")
    }

    fn provider_body(secret: &str) -> String {
        serde_json::json!({
            "name": "local",
            "kind": "openai_compatible",
            "base_url": "http://localhost:11434",
            "default_model": "qwen",
            "secret": secret,
            "credential_name": "api key",
            "credential_kind": "api_key",
            "credential_username": "alice",
        })
        .to_string()
    }

    fn mcp_body(secret: Option<&str>) -> String {
        serde_json::json!({
            "name": "filesystem",
            "transport": "stdio",
            "command": "npx",
            "args_json": ["-y", "server"],
            "url": null,
            "env_json": {"KEY": "from-env"},
            "secret": secret,
        })
        .to_string()
    }

    fn skill_body() -> String {
        serde_json::json!({
            "name": "review",
            "description": "review code",
            "files_json": ["SKILL.md"],
            "builtin": true,
        })
        .to_string()
    }

    fn config_body() -> String {
        serde_json::json!({
            "agent_kind": "*",
            "format": "toml",
            "body": "[agent]\nmodel = \"dsh\"",
        })
        .to_string()
    }

    fn insert_profile(
        fixture: &Fixture,
        profile_id: &str,
        provider_id: Option<&str>,
        config_id: Option<&str>,
    ) {
        let now = protocol::now_millis().expect("clock");
        let profile = storage::EnvProfile {
            profile_id: profile_id.to_owned(),
            project_id: "project-1".to_owned(),
            name: "default".to_owned(),
            agent_id: "dsh".to_owned(),
            provider_id: provider_id.map(str::to_owned),
            config_id: config_id.map(str::to_owned),
            pre_actions_json: None,
            created_at: now,
            updated_at: now,
        };
        fixture
            .state
            .storage
            .lock()
            .expect("storage lock")
            .insert_env_profile(&profile)
            .expect("insert profile");
    }

    fn insert_project(fixture: &Fixture) {
        let now = protocol::now_millis().expect("clock");
        fixture
            .state
            .storage
            .lock()
            .expect("storage lock")
            .insert_project(&storage::Project {
                project_id: "project-1".to_owned(),
                name: "project".to_owned(),
                has_code: false,
                status: protocol::vocabulary::PROJECT_STATUS_ACTIVE.to_owned(),
                created_at: now,
                archived_at: None,
            })
            .expect("insert project");
    }

    // ---- happy paths -------------------------------------------------------

    #[tokio::test]
    async fn provider_crud_and_secret_is_never_returned() {
        let secret = "sk-provider-super-secret-value";
        let db = TempDb::new("fd-resources-secret", |e| eprintln!("cleanup: {e}"))
            .expect("temp secret dir");
        let base = db.path();
        let _guard = EnvGuard::set_data_dir(&base);
        let fixture = fixture();
        // Independent oracle: sha256("sk-provider-super-secret-value")[:12].
        let expected = "sha256:cd112f0f0b9a";

        let response = fixture
            .request(
                Method::POST,
                "/api/resources/provider",
                &provider_body(secret),
            )
            .await;
        assert_eq!(response.status(), StatusCode::CREATED);
        let created = body_json(response).await;
        let provider_id = created["provider_id"]
            .as_str()
            .expect("provider id")
            .to_owned();
        assert_eq!(created["credential"]["fingerprint"], expected);
        let created_text = created.to_string();
        assert!(!created_text.contains(secret));

        let response = fixture
            .request(Method::GET, "/api/resources/provider", "")
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let listed = body_json(response).await;
        assert_eq!(listed["resources"][0]["provider_id"], provider_id);
        assert_eq!(
            listed["resources"][0]["credential"]["fingerprint"],
            expected
        );
        assert!(!listed.to_string().contains(secret));

        // The credential id is stored on the provider row, not exposed in the
        // HTTP response, so recover it from storage for the file assertion.
        let credential_id = fixture
            .state
            .storage
            .lock()
            .expect("storage lock")
            .list_providers()
            .expect("list providers")[0]
            .credential_id
            .clone()
            .expect("credential id");
        let secret_path = secret_dir().join(&credential_id);
        let bytes = std::fs::read(&secret_path).expect("read secret file");
        assert_eq!(String::from_utf8(bytes).expect("utf8 secret"), secret);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&secret_path)
                .expect("metadata")
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
            let dir_mode = std::fs::metadata(secret_dir())
                .expect("dir metadata")
                .permissions()
                .mode();
            assert_eq!(dir_mode & 0o777, 0o700);
        }

        let audit = fixture
            .state
            .storage
            .lock()
            .expect("storage lock")
            .events_after(RESOURCE_SESSION, 0)
            .expect("audit events");
        assert_eq!(audit.len(), 1);
        assert_eq!(audit[0].kind, AUDIT_KIND);
        assert!(audit[0].payload_json.contains(expected));
        assert!(!audit[0].payload_json.contains(secret));

        let response = fixture
            .request(
                Method::DELETE,
                &format!("/api/resources/provider/{provider_id}"),
                "",
            )
            .await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        let response = fixture
            .request(Method::GET, "/api/resources/provider", "")
            .await;
        let listed = body_json(response).await;
        assert_eq!(listed["resources"].as_array().expect("array").len(), 0);
    }

    /// Resource creation must not print the plaintext secret through any
    /// runtime log sink. Hub has no logging framework dependency, so capture
    /// the child test process's stdout/stderr with `--nocapture`: this is the
    /// observable log surface for the exercised request path.
    #[test]
    fn secret_never_appears_in_logs() {
        let exe = std::env::current_exe().expect("current test binary");
        let output = std::process::Command::new(exe)
            .arg("--exact")
            .arg("http::resources::tests::secret_log_probe_child")
            .arg("--nocapture")
            .output()
            .expect("run log probe child");
        assert!(
            output.status.success(),
            "log probe child exited with {:?}",
            output.status.code()
        );
        let logs = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!logs.contains(LOG_PROBE_SECRET), "secret leaked into logs");
    }

    #[tokio::test]
    async fn secret_log_probe_child() {
        let db = TempDb::new("fd-resources-log-probe", |e| eprintln!("cleanup: {e}"))
            .expect("temp log probe db");
        let base = db.path();
        let _guard = EnvGuard::set_data_dir(&base);
        let fixture = fixture();
        let response = fixture
            .request(
                Method::POST,
                "/api/resources/provider",
                &provider_body(LOG_PROBE_SECRET),
            )
            .await;
        assert_eq!(response.status(), StatusCode::CREATED);
    }

    #[tokio::test]
    async fn mcp_crud_with_optional_credential() {
        let fixture = fixture();
        let response = fixture
            .request(Method::POST, "/api/resources/mcp", &mcp_body(None))
            .await;
        assert_eq!(response.status(), StatusCode::CREATED);
        let created = body_json(response).await;
        assert!(created["credential"].is_null());
        let mcp_id = created["mcp_id"].as_str().expect("mcp id").to_owned();
        assert_eq!(created["transport"], "stdio");

        let response = fixture.request(Method::GET, "/api/resources/mcp", "").await;
        let listed = body_json(response).await;
        assert_eq!(listed["resources"][0]["mcp_id"], mcp_id);

        let response = fixture
            .request(Method::DELETE, &format!("/api/resources/mcp/{mcp_id}"), "")
            .await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn skill_crud() {
        let fixture = fixture();
        let response = fixture
            .request(Method::POST, "/api/resources/skill", &skill_body())
            .await;
        assert_eq!(response.status(), StatusCode::CREATED);
        let created = body_json(response).await;
        let skill_id = created["skill_id"].as_str().expect("skill id").to_owned();
        assert_eq!(created["builtin"], true);

        let response = fixture
            .request(Method::GET, "/api/resources/skill", "")
            .await;
        let listed = body_json(response).await;
        assert_eq!(listed["resources"][0]["skill_id"], skill_id);

        let response = fixture
            .request(
                Method::DELETE,
                &format!("/api/resources/skill/{skill_id}"),
                "",
            )
            .await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn config_crud() {
        let fixture = fixture();
        let response = fixture
            .request(Method::POST, "/api/resources/config", &config_body())
            .await;
        assert_eq!(response.status(), StatusCode::CREATED);
        let created = body_json(response).await;
        let config_id = created["config_id"].as_str().expect("config id").to_owned();
        assert_eq!(created["format"], "toml");

        let response = fixture
            .request(Method::GET, "/api/resources/config", "")
            .await;
        let listed = body_json(response).await;
        assert_eq!(listed["resources"][0]["config_id"], config_id);

        let response = fixture
            .request(
                Method::DELETE,
                &format!("/api/resources/config/{config_id}"),
                "",
            )
            .await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
    }

    // ---- negative paths ----------------------------------------------------

    #[tokio::test]
    async fn endpoints_require_a_session() {
        let fixture = fixture();
        for uri in [
            "/api/resources/provider",
            "/api/resources/mcp",
            "/api/resources/skill",
            "/api/resources/config",
        ] {
            let response = fixture.anonymous(Method::GET, uri).await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "uri={uri}");
            let response = fixture.anonymous(Method::POST, uri).await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "uri={uri}");
        }
        let response = fixture
            .anonymous(Method::DELETE, "/api/resources/provider/missing")
            .await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let response = fixture
            .anonymous(Method::PUT, "/api/resources/provider/missing")
            .await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn unknown_kind_is_a_readable_bad_request() {
        let fixture = fixture();
        let response = fixture
            .request(Method::GET, "/api/resources/agent", "")
            .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = body_text(response).await;
        assert!(body.contains("agent"));
        assert!(body.contains("provider"));

        let response = fixture
            .request(Method::POST, "/api/resources/agent", "{}")
            .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);

        let response = fixture
            .request(Method::DELETE, "/api/resources/agent/x", "")
            .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn malformed_body_is_rejected() {
        let fixture = fixture();
        for kind in ["provider", "mcp", "skill", "config"] {
            let response = fixture
                .request(Method::POST, &format!("/api/resources/{kind}"), "not-json")
                .await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "kind={kind}");
        }
        // A structurally valid JSON that cannot be UTF-8 is rejected before deserialization.
        let request = Request::builder()
            .method(Method::POST)
            .uri("/api/resources/provider")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, format!("fd_session={}", fixture.session))
            .body(Body::from(vec![0xff, 0xfe]))
            .expect("build request");
        let response = fixture.app.clone().oneshot(request).await.expect("router");
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn unknown_credential_id_is_rejected_for_every_kind() {
        let fixture = fixture();
        let bodies = [
            (
                "provider",
                serde_json::json!({
                    "name": "local", "kind": "openai", "base_url": "http://x",
                    "credential_id": "cred-does-not-exist",
                }),
            ),
            (
                "mcp",
                serde_json::json!({
                    "name": "mcp", "transport": "stdio",
                    "credential_id": "cred-does-not-exist",
                }),
            ),
            (
                "skill",
                serde_json::json!({
                    "name": "skill", "description": "d", "files_json": "[]", "builtin": false,
                    "credential_id": "cred-does-not-exist",
                }),
            ),
            (
                "config",
                serde_json::json!({
                    "agent_kind": "*", "format": "toml", "body": "x",
                    "credential_id": "cred-does-not-exist",
                }),
            ),
        ];
        for (kind, body) in bodies {
            let response = fixture
                .request(
                    Method::POST,
                    &format!("/api/resources/{kind}"),
                    &body.to_string(),
                )
                .await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "kind={kind}");
            assert!(body_text(response).await.contains("凭证"), "kind={kind}");
        }
    }

    #[tokio::test]
    async fn credentialed_resources_project_only_fingerprints() {
        let secret = "sk-every-kind-secret";
        // Independent oracle: sha256("sk-every-kind-secret")[:12].
        let expected = "sha256:9995ec0c3ee7";
        let fixture = fixture();
        let bodies = [
            ("provider", provider_body(secret)),
            (
                "mcp",
                serde_json::json!({
                    "name": "mcp-auth", "transport": "stdio", "secret": secret,
                })
                .to_string(),
            ),
            (
                "skill",
                serde_json::json!({
                    "name": "skill-auth", "description": "d", "files_json": "[]",
                    "builtin": false, "secret": secret,
                })
                .to_string(),
            ),
            (
                "config",
                serde_json::json!({
                    "agent_kind": "*", "format": "toml", "body": "x", "secret": secret,
                })
                .to_string(),
            ),
        ];
        for (kind, body) in bodies {
            let response = fixture
                .request(Method::POST, &format!("/api/resources/{kind}"), &body)
                .await;
            assert_eq!(response.status(), StatusCode::CREATED, "kind={kind}");
            let created = body_json(response).await;
            assert_eq!(
                created["credential"]["fingerprint"], expected,
                "kind={kind}"
            );
            assert!(!created.to_string().contains(secret), "kind={kind}");
            let response = fixture
                .request(Method::GET, &format!("/api/resources/{kind}"), "")
                .await;
            assert_eq!(response.status(), StatusCode::OK, "kind={kind}");
            let listed = body_json(response).await;
            assert_eq!(
                listed["resources"][0]["credential"]["fingerprint"], expected,
                "kind={kind}"
            );
            assert!(!listed.to_string().contains(secret), "kind={kind}");
        }
        let audit = fixture
            .state
            .storage
            .lock()
            .expect("storage lock")
            .events_after(RESOURCE_SESSION, 0)
            .expect("audit events");
        assert_eq!(audit.len(), 4);
        for event in audit {
            assert_eq!(event.kind, AUDIT_KIND);
            assert!(!event.payload_json.contains(secret));
        }
    }

    #[tokio::test]
    async fn secret_directory_uses_fdhub_db_parent_when_set() {
        let dir =
            TempDb::new("fd-resources-db-env", |e| eprintln!("cleanup: {e}")).expect("temp db");
        let _guard = EnvGuard::set_db(&dir.path().join("hub.sqlite"));
        let fixture = fixture();
        let secret = "sk-db-env-secret";
        let response = fixture
            .request(
                Method::POST,
                "/api/resources/provider",
                &provider_body(secret),
            )
            .await;
        assert_eq!(response.status(), StatusCode::CREATED);
        let credential_id = fixture
            .state
            .storage
            .lock()
            .expect("storage lock")
            .list_providers()
            .expect("list providers")[0]
            .credential_id
            .clone()
            .expect("credential id");
        assert_eq!(secret_dir(), dir.path().join(SECRET_DIR),);
        assert!(secret_dir().join(&credential_id).is_file());
    }

    #[tokio::test]
    async fn secret_directory_falls_back_to_temp_dir() {
        let _guard = EnvGuard::clear();
        let fixture = fixture();
        let secret = "sk-temp-dir-secret";
        let response = fixture
            .request(
                Method::POST,
                "/api/resources/provider",
                &provider_body(secret),
            )
            .await;
        assert_eq!(response.status(), StatusCode::CREATED);
        assert_eq!(secret_dir(), std::env::temp_dir().join(SECRET_DIR));
    }

    #[tokio::test]
    async fn storage_failures_are_server_errors() {
        let fixture = fixture();
        let storage = fixture.state.storage.clone();
        let join = std::thread::spawn(move || {
            let _guard = storage.lock().expect("lock before poison");
            panic!("poison storage for HTTP error mapping");
        });
        assert!(join.join().is_err());
        for uri in ["/api/resources/provider", "/api/resources/config"] {
            let response = fixture.request(Method::GET, uri, "").await;
            assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        }
        let response = fixture
            .request(
                Method::POST,
                "/api/resources/provider",
                &provider_body("sk-x"),
            )
            .await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let response = fixture
            .request(Method::DELETE, "/api/resources/provider/missing", "")
            .await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }

    #[tokio::test]
    async fn existing_credential_id_is_projected_as_fingerprint() {
        let fixture = fixture();
        let now = protocol::now_millis().expect("clock");
        let credential = Credential {
            credential_id: "cred-existing".to_owned(),
            name: "existing".to_owned(),
            kind: "api_key".to_owned(),
            username: None,
            secret_ref: "cred-existing".to_owned(),
            fingerprint: "sha256:0123456789ab".to_owned(),
            created_at: now,
        };
        fixture
            .state
            .storage
            .lock()
            .expect("storage lock")
            .insert_credential(&credential)
            .expect("insert credential");
        let body = serde_json::json!({
            "name": "remote", "kind": "openai", "base_url": "http://remote",
            "credential_id": "cred-existing",
        })
        .to_string();
        let response = fixture
            .request(Method::POST, "/api/resources/provider", &body)
            .await;
        assert_eq!(response.status(), StatusCode::CREATED);
        let body = body_json(response).await;
        assert_eq!(body["credential"]["fingerprint"], "sha256:0123456789ab");
    }

    async fn assert_conflict(fixture: &Fixture, kind: &str, resource_id: &str) {
        let response = fixture
            .request(
                Method::DELETE,
                &format!("/api/resources/{kind}/{resource_id}"),
                "",
            )
            .await;
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = body_text(response).await;
        assert!(body.contains("profile-1"));
        assert!(body.contains("不能删除"));
    }

    #[tokio::test]
    async fn deleting_provider_or_config_referenced_by_profile_conflicts() {
        let fixture = fixture();
        insert_project(&fixture);
        let response = fixture
            .request(Method::POST, "/api/resources/provider", &provider_body("s"))
            .await;
        let provider_id = body_json(response).await["provider_id"]
            .as_str()
            .expect("provider id")
            .to_owned();
        let response = fixture
            .request(Method::POST, "/api/resources/config", &config_body())
            .await;
        let config_id = body_json(response).await["config_id"]
            .as_str()
            .expect("config id")
            .to_owned();
        insert_profile(&fixture, "profile-1", Some(&provider_id), Some(&config_id));

        assert_conflict(&fixture, "provider", &provider_id).await;
        assert_conflict(&fixture, "config", &config_id).await;
    }

    #[tokio::test]
    async fn deleting_mcp_or_skill_referenced_by_profile_conflicts() {
        let fixture = fixture();
        insert_project(&fixture);
        let response = fixture
            .request(Method::POST, "/api/resources/mcp", &mcp_body(None))
            .await;
        let mcp_id = body_json(response).await["mcp_id"]
            .as_str()
            .expect("mcp id")
            .to_owned();
        let response = fixture
            .request(Method::POST, "/api/resources/skill", &skill_body())
            .await;
        let skill_id = body_json(response).await["skill_id"]
            .as_str()
            .expect("skill id")
            .to_owned();
        insert_profile(&fixture, "profile-1", None, None);
        {
            let storage = fixture.state.storage.lock().expect("storage lock");
            storage
                .insert_env_profile_mcp(&EnvProfileMcp {
                    profile_id: "profile-1".to_owned(),
                    mcp_id: mcp_id.clone(),
                })
                .expect("link mcp");
            storage
                .insert_env_profile_skill(&EnvProfileSkill {
                    profile_id: "profile-1".to_owned(),
                    skill_id: skill_id.clone(),
                })
                .expect("link skill");
        }

        assert_conflict(&fixture, "mcp", &mcp_id).await;
        assert_conflict(&fixture, "skill", &skill_id).await;
    }

    #[tokio::test]
    async fn deleting_unknown_resource_is_not_found() {
        let fixture = fixture();
        for kind in ["provider", "mcp", "skill", "config"] {
            let response = fixture
                .request(
                    Method::DELETE,
                    &format!("/api/resources/{kind}/missing"),
                    "",
                )
                .await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "kind={kind}");
        }
    }

    #[tokio::test]
    async fn put_unknown_kind_and_missing_resource() {
        let fixture = fixture();
        let response = fixture
            .request(Method::PUT, "/api/resources/agent/x", "{}")
            .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let bodies = [
            ("provider", provider_body("sk-x")),
            ("mcp", mcp_body(None)),
            ("skill", skill_body()),
            ("config", config_body()),
        ];
        for (kind, body) in bodies {
            let response = fixture
                .request(
                    Method::PUT,
                    &format!("/api/resources/{kind}/missing"),
                    &body,
                )
                .await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "kind={kind}");
        }
    }

    #[tokio::test]
    async fn put_preserves_secret_when_blank_and_rotates_when_supplied() {
        let old_secret = "sk-put-old-secret";
        let new_secret = "sk-put-new-secret";
        let db =
            TempDb::new("fd-resources-put", |e| eprintln!("cleanup: {e}")).expect("temp put dir");
        let base = db.path();
        let _guard = EnvGuard::set_data_dir(&base);
        let fixture = fixture();

        let response = fixture
            .request(
                Method::POST,
                "/api/resources/provider",
                &provider_body(old_secret),
            )
            .await;
        assert_eq!(response.status(), StatusCode::CREATED);
        let created = body_json(response).await;
        let provider_id = created["provider_id"]
            .as_str()
            .expect("provider id")
            .to_owned();
        let credential_id = fixture
            .state
            .storage
            .lock()
            .expect("storage lock")
            .list_providers()
            .expect("list providers")[0]
            .credential_id
            .clone()
            .expect("credential id");
        let secret_path = secret_dir().join(&credential_id);
        let read_secret = |path: &Path| {
            String::from_utf8(std::fs::read(path).expect("read secret file")).expect("utf8 secret")
        };
        assert_eq!(read_secret(&secret_path), old_secret);

        // Blank secret: fields update, fingerprint and file stay untouched.
        let preserve_body = serde_json::json!({
            "name": "renamed",
            "kind": "openai_compatible",
            "base_url": "http://localhost:11434",
            "default_model": "qwen2",
            "secret": "",
        })
        .to_string();
        let response = fixture
            .request(
                Method::PUT,
                &format!("/api/resources/provider/{provider_id}"),
                &preserve_body,
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let updated = body_json(response).await;
        assert_eq!(updated["name"], "renamed");
        assert_eq!(
            updated["credential"]["fingerprint"],
            // Independent oracle: sha256("sk-put-old-secret")[:12].
            "sha256:320780d98e34"
        );
        assert_eq!(read_secret(&secret_path), old_secret);

        // Supplied secret: the same credential rotates in place.
        let rotate_body = serde_json::json!({
            "name": "renamed",
            "kind": "openai_compatible",
            "base_url": "http://localhost:11434",
            "default_model": "qwen2",
            "secret": new_secret,
        })
        .to_string();
        let response = fixture
            .request(
                Method::PUT,
                &format!("/api/resources/provider/{provider_id}"),
                &rotate_body,
            )
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let updated = body_json(response).await;
        assert_eq!(
            updated["credential"]["fingerprint"],
            // Independent oracle: sha256("sk-put-new-secret")[:12].
            "sha256:6f6a4465fa64"
        );
        assert_eq!(read_secret(&secret_path), new_secret);
        let stored_id = fixture
            .state
            .storage
            .lock()
            .expect("storage lock")
            .list_providers()
            .expect("list providers")[0]
            .credential_id
            .clone()
            .expect("credential id");
        assert_eq!(stored_id, credential_id);
    }

    #[tokio::test]
    async fn put_with_secret_creates_credential_when_resource_had_none() {
        let secret = "sk-put-fresh-secret";
        let db = TempDb::new("fd-resources-put-fresh", |e| eprintln!("cleanup: {e}"))
            .expect("temp put fresh dir");
        let base = db.path();
        let _guard = EnvGuard::set_data_dir(&base);
        let fixture = fixture();
        let response = fixture
            .request(Method::POST, "/api/resources/mcp", &mcp_body(None))
            .await;
        assert_eq!(response.status(), StatusCode::CREATED);
        let mcp_id = body_json(response).await["mcp_id"]
            .as_str()
            .expect("mcp id")
            .to_owned();

        let body = serde_json::json!({
            "name": "filesystem",
            "transport": "stdio",
            "command": "npx",
            "args_json": ["-y", "server"],
            "secret": secret,
        })
        .to_string();
        let response = fixture
            .request(Method::PUT, &format!("/api/resources/mcp/{mcp_id}"), &body)
            .await;
        assert_eq!(response.status(), StatusCode::OK);
        let updated = body_json(response).await;
        assert_eq!(
            updated["credential"]["fingerprint"],
            // Independent oracle: sha256("sk-put-fresh-secret")[:12].
            "sha256:d2097d81f431"
        );
    }

    #[tokio::test]
    async fn deleting_resource_removes_secret_file_and_credential_row() {
        let secret = "sk-delete-cleanup-secret";
        let db = TempDb::new("fd-resources-delete-clean", |e| eprintln!("cleanup: {e}"))
            .expect("temp delete dir");
        let base = db.path();
        let _guard = EnvGuard::set_data_dir(&base);
        let fixture = fixture();
        let response = fixture
            .request(
                Method::POST,
                "/api/resources/provider",
                &provider_body(secret),
            )
            .await;
        assert_eq!(response.status(), StatusCode::CREATED);
        let provider_id = body_json(response).await["provider_id"]
            .as_str()
            .expect("provider id")
            .to_owned();
        let credential_id = fixture
            .state
            .storage
            .lock()
            .expect("storage lock")
            .list_providers()
            .expect("list providers")[0]
            .credential_id
            .clone()
            .expect("credential id");
        let secret_path = secret_dir().join(&credential_id);
        assert!(secret_path.is_file());

        let response = fixture
            .request(
                Method::DELETE,
                &format!("/api/resources/provider/{provider_id}"),
                "",
            )
            .await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert!(!secret_path.exists(), "secret file must be removed");
        let credential = fixture
            .state
            .storage
            .lock()
            .expect("storage lock")
            .get_credential(&credential_id)
            .expect("get credential");
        assert!(credential.is_none(), "credential row must be removed");
    }
}
