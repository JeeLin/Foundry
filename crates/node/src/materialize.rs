//! Materialize a selected environment profile into one isolated session worktree.
//!
//! This module is a pure node-side seam: it never talks to the Hub directly,
//! never writes outside `<root_path>/.worktrees/fd-<session_id>/`, and never
//! persists secret plaintext. The task executor owns the call order: run the
//! pre-action whitelist before ACP `session/new`, materialize before the first
//! prompt, and call [`cleanup_session`] after the session ends.

use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command as ProcessCommand;
use std::time::Instant;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// Fixed user-facing reason when an agent has no `workspace_config` declaration.
pub const NO_WORKSPACE_CONFIG_MESSAGE: &str = "该 agent 未声明配置约定，未物化";
pub(crate) const WORKTREE_DIR: &str = ".worktrees";
pub(crate) const WORKTREE_LEAF_PREFIX: &str = "fd-";
pub(crate) const FOUNDRY_DIR: &str = ".foundry";
pub(crate) const PROFILE_BASENAME: &str = "profile.json";
pub(crate) const PROFILE_FILE: &str = concat!(".foundry/", "profile.json");
const SKILLS_DIR: &str = concat!(".foundry/", "skills");
const DEFAULT_STAGED_MESSAGE: &str = "已按配置约定放置，未验证 agent 读取";
const DEFAULT_EFFECTIVE_MESSAGE: &str = "物化结果已确认生效";

/// Three-state materialization label required by the milestone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaterializationState {
    Effective,
    StagedUnverified,
    Unsupported,
}

impl MaterializationState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Effective => "已生效",
            Self::StagedUnverified => "已放置（未验证）",
            Self::Unsupported => "不支持",
        }
    }
}

/// Evidence level supplied by the execution seam. Only an explicit verification
/// may claim `已生效`; absent evidence stays `已放置（未验证）`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verification {
    Unverified,
    Verified,
}

/// Secret input. Only the fingerprint derived from `secret` may leave this
/// module; callers must redact any trace text with [`redact_secrets`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credential {
    pub credential_id: String,
    pub secret: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialFingerprint {
    pub credential_id: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillFile {
    pub path: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillSpec {
    pub skill_id: String,
    pub files: Vec<SkillFile>,
}

/// One MCP server linked to the environment profile. The node only
/// materializes this declaration (it never spawns an MCP process); the
/// launch fields stay verbatim so the agent can read them from the
/// profile snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpSpec {
    pub mcp_id: String,
    pub name: String,
    pub transport: String,
    pub command: Option<String>,
    pub args_json: Option<String>,
    pub url: Option<String>,
    pub env_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceFile {
    pub path: String,
    pub content: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceEntry {
    Auto,
    Prompt,
    Arg,
}

impl WorkspaceEntry {
    pub fn from_wire(text: &str) -> Result<Self, MaterializeError> {
        match text {
            "auto" => Ok(Self::Auto),
            "prompt" => Ok(Self::Prompt),
            "arg" => Ok(Self::Arg),
            _ => Err(MaterializeError::WorkspaceConfig),
        }
    }
}

/// Agent support-manifest declaration. Missing this value means "no declared
/// convention" and must never be guessed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceConfig {
    pub dirs: Vec<String>,
    pub files: Vec<WorkspaceFile>,
    pub entry: WorkspaceEntry,
    /// Environment variable names the agent needs for configuration; values
    /// are references resolved by the node, never plaintext persisted here.
    pub env: Vec<String>,
}

/// All resolved profile data passed in by the node seam. This avoids a storage
/// dependency in the node crate while keeping secret plaintext in memory only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileSnapshot {
    pub session_id: String,
    pub profile_id: String,
    pub agent_id: String,
    pub credentials: Vec<Credential>,
    pub skills: Vec<SkillSpec>,
    pub mcps: Vec<McpSpec>,
    pub workspace_config: Option<WorkspaceConfig>,
    pub pre_actions_json: Option<String>,
    pub verification: Verification,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterializationReport {
    pub state: MaterializationState,
    pub message: String,
    pub worktree: PathBuf,
    pub profile_json: PathBuf,
    pub skill_files: Vec<PathBuf>,
    pub workspace_files: Vec<PathBuf>,
    pub entry_hint: Option<String>,
    pub credential_fingerprints: Vec<CredentialFingerprint>,
}

/// Readable, non-secret materialization failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MaterializeError {
    InvalidSessionId,
    RootPath,
    OutsideWorktree,
    InvalidRelativePath,
    WorkspaceConfig,
    ProfileJson,
    Io(String),
    PreActionsFormat,
}

impl fmt::Display for MaterializeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::InvalidSessionId => "会话标识非法",
            Self::RootPath => "无法解析工作区根目录",
            Self::OutsideWorktree => "物化路径越出会话工作目录",
            Self::InvalidRelativePath => "工作目录内路径非法",
            Self::WorkspaceConfig => "配置约定声明无效",
            Self::ProfileJson => ".foundry/profile.json 内容无效",
            Self::Io(detail) => return write!(f, "物化文件操作失败：{detail}"),
            Self::PreActionsFormat => "启动前动作必须是字符串数组",
        };
        f.write_str(message)
    }
}

impl std::error::Error for MaterializeError {}

/// Canonicalize the longest existing prefix of `path` and append the
/// remaining (not yet created) suffix unchanged. `fs::canonicalize` needs
/// the whole path to exist, so an absolute candidate built from an
/// uncanonicalized root (macOS `/var` temp dirs, Windows verbatim prefixes)
/// cannot be compared with `starts_with` against a canonical root until
/// its existing prefix is resolved the same way. A path with no existing
/// ancestor is returned unchanged and simply fails the boundary check.
pub(crate) fn canonicalize_existing_prefix(path: &Path) -> PathBuf {
    for ancestor in path.ancestors() {
        if ancestor.exists() {
            let resolved = fs::canonicalize(ancestor).unwrap_or_else(|_| ancestor.to_path_buf());
            let suffix = path.strip_prefix(ancestor).unwrap_or(Path::new(""));
            return resolved.join(suffix);
        }
    }
    path.to_path_buf()
}

/// Compute the only permitted materialization target for a session.
pub fn session_worktree(root_path: &Path, session_id: &str) -> Result<PathBuf, MaterializeError> {
    if session_id.is_empty()
        || session_id == "."
        || session_id == ".."
        || session_id.contains('/')
        || session_id.contains('\\')
    {
        return Err(MaterializeError::InvalidSessionId);
    }
    let root = root_path
        .canonicalize()
        .map_err(|_| MaterializeError::RootPath)?;
    Ok(root
        .join(WORKTREE_DIR)
        .join(format!("{WORKTREE_LEAF_PREFIX}{session_id}")))
}

/// Remove exactly one session worktree and nothing else.
pub fn cleanup_session(root_path: &Path, session_id: &str) -> Result<(), MaterializeError> {
    let target = session_worktree(root_path, session_id)?;
    ensure_target_within_root(root_path, &target)?;
    if target.exists() {
        fs::remove_dir_all(&target).map_err(io_error)?;
    }
    Ok(())
}

/// Materialize the snapshot into its session worktree.
pub fn materialize(
    root_path: &Path,
    snapshot: &ProfileSnapshot,
) -> Result<MaterializationReport, MaterializeError> {
    let candidate = session_worktree(root_path, &snapshot.session_id)?;
    let worktree = match snapshot.workspace_config.as_ref() {
        None => {
            return Ok(MaterializationReport {
                state: MaterializationState::Unsupported,
                message: NO_WORKSPACE_CONFIG_MESSAGE.to_owned(),
                worktree: candidate,
                profile_json: PathBuf::new(),
                skill_files: Vec::new(),
                workspace_files: Vec::new(),
                entry_hint: None,
                credential_fingerprints: Vec::new(),
            })
        }
        Some(_) => ensure_target_within_root(root_path, &candidate)?,
    };
    fs::create_dir_all(&worktree).map_err(io_error)?;

    let fingerprints = fingerprint_credentials(&snapshot.credentials);
    let profile_json = write_profile_json(&worktree, snapshot, &fingerprints)?;
    let skill_files = write_skills(&worktree, &snapshot.skills, &snapshot.credentials)?;
    let config = snapshot
        .workspace_config
        .as_ref()
        .ok_or(MaterializeError::WorkspaceConfig)?;
    let workspace_files = write_workspace_config(&worktree, config, &snapshot.credentials)?;

    let state = match snapshot.verification {
        Verification::Verified => MaterializationState::Effective,
        Verification::Unverified => MaterializationState::StagedUnverified,
    };
    let message = match state {
        MaterializationState::Effective => DEFAULT_EFFECTIVE_MESSAGE.to_owned(),
        MaterializationState::StagedUnverified | MaterializationState::Unsupported => {
            DEFAULT_STAGED_MESSAGE.to_owned()
        }
    };
    let entry_hint = entry_hint(&worktree, config.entry);
    Ok(MaterializationReport {
        state,
        message,
        worktree,
        profile_json,
        skill_files,
        workspace_files,
        entry_hint,
        credential_fingerprints: fingerprints,
    })
}

/// Replace every known secret substring so logs, audits and traces stay clean.
pub fn redact_secrets(text: &str, credentials: &[Credential]) -> String {
    credentials
        .iter()
        .filter(|credential| !credential.secret.is_empty())
        .fold(text.to_owned(), |acc, credential| {
            acc.replace(&credential.secret, "[REDACTED]")
        })
}

/// Fingerprint format is `sha256:<first 12 hex chars>`; the secret itself is
/// never embedded in the result.
pub fn credential_fingerprint(secret: &str) -> String {
    let encoded = hex::encode(Sha256::digest(secret.as_bytes()));
    let prefix: String = encoded.chars().take(12).collect();
    format!("sha256:{prefix}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreActionStatus {
    Accepted,
    Failed,
    Rejected,
}

impl PreActionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Failed => "failed",
            Self::Rejected => "rejected",
        }
    }
}

/// One execution-trace row. Never stores secret plaintext.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreActionTrace {
    pub command: String,
    pub status: PreActionStatus,
    pub lockfile: Option<String>,
    pub exit_code: Option<i32>,
    pub duration_ms: u128,
    pub reason: Option<String>,
}

/// Process boundary for whitelisted commands. The node calls this itself before
/// ACP starts; the agent never receives a terminal capability.
pub trait CommandRunner {
    fn run(&self, program: &str, args: &[String], cwd: &Path) -> Result<i32, String>;
}

/// Production runner. The command is selected exclusively by [`classify_action`].
#[derive(Debug, Default)]
pub struct ProcessCommandRunner;

impl CommandRunner for ProcessCommandRunner {
    fn run(&self, program: &str, args: &[String], cwd: &Path) -> Result<i32, String> {
        let status = ProcessCommand::new(program)
            .args(args)
            .current_dir(cwd)
            .status()
            .map_err(|error| error.to_string())?;
        Ok(status.code().unwrap_or(-1))
    }
}

/// Validate the JSON array and execute each action in the session worktree.
/// Rejections and failures are recorded in the returned trace; callers must
/// treat any non-`Accepted` row as a task failure before starting ACP.
pub fn run_pre_actions<R: CommandRunner>(
    root_path: &Path,
    snapshot: &ProfileSnapshot,
    runner: &R,
) -> Vec<PreActionTrace> {
    let candidate = match session_worktree(root_path, &snapshot.session_id) {
        Ok(path) => path,
        Err(_) => {
            return vec![rejected_trace(
                "session",
                None,
                MaterializeError::InvalidSessionId,
                &snapshot.credentials,
            )]
        }
    };
    let worktree = match ensure_target_within_root(root_path, &candidate)
        .and_then(|path| fs::create_dir_all(&path).map_err(io_error).map(|()| path))
    {
        Ok(path) => path,
        Err(error) => {
            return vec![rejected_trace(
                "worktree",
                None,
                error,
                &snapshot.credentials,
            )]
        }
    };
    let commands = match parse_pre_actions(snapshot.pre_actions_json.as_deref()) {
        Ok(commands) => commands,
        Err(error) => {
            return vec![rejected_trace(
                "pre_actions_json",
                None,
                error,
                &snapshot.credentials,
            )]
        }
    };
    commands
        .iter()
        .map(|command| run_one_pre_action(&worktree, command, &snapshot.credentials, runner))
        .collect()
}

/// True when every trace row succeeded; used by the node seam as a guard.
pub fn pre_actions_succeeded(traces: &[PreActionTrace]) -> bool {
    traces
        .iter()
        .all(|trace| trace.status == PreActionStatus::Accepted)
}

fn ensure_target_within_root(root_path: &Path, target: &Path) -> Result<PathBuf, MaterializeError> {
    let root = root_path
        .canonicalize()
        .map_err(|_| MaterializeError::RootPath)?;
    if !canonicalize_existing_prefix(target).starts_with(&root) {
        return Err(MaterializeError::OutsideWorktree);
    }
    if target.exists() {
        if target.is_symlink() {
            return Err(MaterializeError::OutsideWorktree);
        }
        let real = target
            .canonicalize()
            .map_err(|_| MaterializeError::OutsideWorktree)?;
        if !real.starts_with(&root) {
            return Err(MaterializeError::OutsideWorktree);
        }
        return Ok(real);
    }
    let parent = target.parent().ok_or(MaterializeError::OutsideWorktree)?;
    if parent.is_symlink() {
        return Err(MaterializeError::OutsideWorktree);
    }
    fs::create_dir_all(parent).map_err(io_error)?;
    let real_parent = parent
        .canonicalize()
        .map_err(|_| MaterializeError::OutsideWorktree)?;
    if !real_parent.starts_with(&root) {
        return Err(MaterializeError::OutsideWorktree);
    }
    Ok(target.to_path_buf())
}

fn fingerprint_credentials(credentials: &[Credential]) -> Vec<CredentialFingerprint> {
    credentials
        .iter()
        .map(|credential| CredentialFingerprint {
            credential_id: credential.credential_id.clone(),
            fingerprint: credential_fingerprint(&credential.secret),
        })
        .collect()
}

fn write_profile_json(
    worktree: &Path,
    snapshot: &ProfileSnapshot,
    fingerprints: &[CredentialFingerprint],
) -> Result<PathBuf, MaterializeError> {
    let path = worktree.join(PROFILE_FILE);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(io_error)?;
    }
    // Pure overwrite: any previous skeleton (valid JSON, invalid JSON, or a
    // non-object) is discarded wholesale. The node is the sole writer of
    // this file and a stale merge would leak keys from an older snapshot
    // into the current session's profile.
    let mut value = Value::Object(Default::default());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = fs::metadata(&path) {
            if meta.permissions().mode() & 0o200 == 0 {
                fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).map_err(io_error)?;
            }
        }
    }
    let object = value.as_object_mut().ok_or(MaterializeError::ProfileJson)?;
    object.insert(
        "fd_profile_id".to_owned(),
        json!(redact_secrets(&snapshot.profile_id, &snapshot.credentials)),
    );
    object.insert(
        "fd_session_id".to_owned(),
        json!(redact_secrets(&snapshot.session_id, &snapshot.credentials)),
    );
    object.insert(
        "fd_agent_id".to_owned(),
        json!(redact_secrets(&snapshot.agent_id, &snapshot.credentials)),
    );
    object.insert(
        "fd_credentials".to_owned(),
        Value::Array(
            fingerprints
                .iter()
                .map(|item| {
                    json!({
                        "fd_credential_id": redact_secrets(
                            &item.credential_id,
                            &snapshot.credentials,
                        ),
                        "fd_fingerprint": item.fingerprint,
                    })
                })
                .collect(),
        ),
    );
    object.insert(
        "fd_mcps".to_owned(),
        Value::Array(
            snapshot
                .mcps
                .iter()
                .map(|mcp| {
                    json!({
                        "fd_mcp_id": redact_secrets(&mcp.mcp_id, &snapshot.credentials),
                        "fd_name": redact_secrets(&mcp.name, &snapshot.credentials),
                        "fd_transport": redact_secrets(&mcp.transport, &snapshot.credentials),
                        "fd_command": mcp.command.as_ref().map(|value| redact_secrets(value, &snapshot.credentials)),
                        "fd_args_json": mcp.args_json.as_ref().map(|value| redact_secrets(value, &snapshot.credentials)),
                        "fd_url": mcp.url.as_ref().map(|value| redact_secrets(value, &snapshot.credentials)),
                        "fd_env_json": mcp.env_json.as_ref().map(|value| redact_secrets(value, &snapshot.credentials)),
                    })
                })
                .collect(),
        ),
    );
    let text = serde_json::to_string_pretty(&value).map_err(|_| MaterializeError::ProfileJson)?;
    fs::write(&path, text).map_err(io_error)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).map_err(io_error)?;
    }
    Ok(path)
}

fn write_skills(
    worktree: &Path,
    skills: &[SkillSpec],
    credentials: &[Credential],
) -> Result<Vec<PathBuf>, MaterializeError> {
    let mut written = Vec::new();
    for skill in skills {
        let skill_dir = safe_single_segment(&skill.skill_id)?;
        for file in &skill.files {
            let relative = safe_relative_path(&file.path)?;
            let target = worktree.join(SKILLS_DIR).join(&skill_dir).join(relative);
            write_text_file(&target, &redact_secrets(&file.content, credentials))?;
            written.push(target);
        }
    }
    Ok(written)
}

fn write_workspace_config(
    worktree: &Path,
    config: &WorkspaceConfig,
    credentials: &[Credential],
) -> Result<Vec<PathBuf>, MaterializeError> {
    for dir in &config.dirs {
        let target = worktree.join(safe_relative_path(dir)?);
        fs::create_dir_all(&target).map_err(io_error)?;
    }
    let mut written = Vec::new();
    for file in &config.files {
        let target = worktree.join(safe_relative_path(&file.path)?);
        write_text_file(&target, &redact_secrets(&file.content, credentials))?;
        written.push(target);
    }
    Ok(written)
}

fn write_text_file(path: &Path, content: &str) -> Result<(), MaterializeError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(io_error)?;
    }
    fs::write(path, content).map_err(io_error)
}

fn safe_relative_path(value: &str) -> Result<PathBuf, MaterializeError> {
    if value.is_empty() || value.contains('\\') {
        return Err(MaterializeError::InvalidRelativePath);
    }
    let path = Path::new(value);
    for component in path.components() {
        match component {
            Component::Normal(_) => {}
            _ => return Err(MaterializeError::InvalidRelativePath),
        }
    }
    Ok(path.to_path_buf())
}

fn safe_single_segment(value: &str) -> Result<PathBuf, MaterializeError> {
    if value.is_empty() || value.contains('\\') {
        return Err(MaterializeError::InvalidRelativePath);
    }
    let mut components = Path::new(value).components();
    let first = components
        .next()
        .ok_or(MaterializeError::InvalidRelativePath)?;
    if components.next().is_some() {
        return Err(MaterializeError::InvalidRelativePath);
    }
    match first {
        Component::Normal(_) => Ok(PathBuf::from(value)),
        _ => Err(MaterializeError::InvalidRelativePath),
    }
}

fn entry_hint(worktree: &Path, entry: WorkspaceEntry) -> Option<String> {
    match entry {
        WorkspaceEntry::Auto => None,
        WorkspaceEntry::Prompt => Some("配置与技能在工作目录，请先读".to_owned()),
        // Arg 的 `--config <dir>` 只是 prompt 指路文本：任务会话的启动路径
        // （session spawn_agent）不传任何 argv，ACP session/new 也未携带能让
        // agent 消费该 flag 的 meta，因此这里不是启动参数接通，只是提示词文本。
        WorkspaceEntry::Arg => Some(format!(
            "--config {}",
            worktree.join(FOUNDRY_DIR).to_string_lossy()
        )),
    }
}

fn io_error(error: std::io::Error) -> MaterializeError {
    MaterializeError::Io(error.to_string())
}

fn parse_pre_actions(text: Option<&str>) -> Result<Vec<String>, MaterializeError> {
    let value = match text {
        None => return Ok(Vec::new()),
        Some(text) => text,
    };
    let parsed =
        serde_json::from_str::<Value>(value).map_err(|_| MaterializeError::PreActionsFormat)?;
    if !parsed.is_array() {
        return Err(MaterializeError::PreActionsFormat);
    }
    serde_json::from_value::<Vec<String>>(parsed).map_err(|_| MaterializeError::PreActionsFormat)
}

fn rejected_trace(
    command: &str,
    lockfile: Option<String>,
    error: MaterializeError,
    credentials: &[Credential],
) -> PreActionTrace {
    PreActionTrace {
        command: redact_secrets(command, credentials),
        status: PreActionStatus::Rejected,
        lockfile: lockfile.map(|name| redact_secrets(&name, credentials)),
        exit_code: None,
        duration_ms: 0,
        reason: Some(redact_secrets(&error.to_string(), credentials)),
    }
}

fn run_one_pre_action<R: CommandRunner>(
    worktree: &Path,
    raw_command: &str,
    credentials: &[Credential],
    runner: &R,
) -> PreActionTrace {
    let started = Instant::now();
    let safe_command = redact_secrets(raw_command, credentials);
    let (program, args, lockfile) = match classify_action(raw_command, credentials) {
        Ok(action) => action,
        Err(error) => {
            return PreActionTrace {
                command: safe_command,
                status: PreActionStatus::Rejected,
                lockfile: None,
                exit_code: None,
                duration_ms: started.elapsed().as_millis(),
                reason: Some(redact_secrets(&error.to_string(), credentials)),
            }
        }
    };
    let lock_path = worktree.join(&lockfile);
    if !lock_path.is_file() {
        return PreActionTrace {
            command: safe_command,
            status: PreActionStatus::Rejected,
            lockfile: Some(redact_secrets(&lockfile, credentials)),
            exit_code: None,
            duration_ms: started.elapsed().as_millis(),
            reason: Some(format!("缺少 lockfile：{lockfile}")),
        };
    }
    match runner.run(&program, &args, worktree) {
        Ok(0) => PreActionTrace {
            command: safe_command,
            status: PreActionStatus::Accepted,
            lockfile: Some(redact_secrets(&lockfile, credentials)),
            exit_code: Some(0),
            duration_ms: started.elapsed().as_millis(),
            reason: None,
        },
        Ok(code) => PreActionTrace {
            command: safe_command,
            status: PreActionStatus::Failed,
            lockfile: Some(redact_secrets(&lockfile, credentials)),
            exit_code: Some(code),
            duration_ms: started.elapsed().as_millis(),
            reason: Some(format!("启动前动作退出码 {code}")),
        },
        Err(error) => PreActionTrace {
            command: safe_command,
            status: PreActionStatus::Failed,
            lockfile: Some(redact_secrets(&lockfile, credentials)),
            exit_code: None,
            duration_ms: started.elapsed().as_millis(),
            reason: Some(redact_secrets(&error, credentials)),
        },
    }
}

fn classify_action(
    command: &str,
    credentials: &[Credential],
) -> Result<(String, Vec<String>, String), MaterializeError> {
    let tokens: Vec<&str> = command.split_whitespace().collect();
    match tokens.as_slice() {
        ["npm", "ci"] => Ok((
            "npm".to_owned(),
            vec!["ci".to_owned()],
            "package-lock.json".to_owned(),
        )),
        ["pnpm", "install", "--frozen-lockfile"] => Ok((
            "pnpm".to_owned(),
            vec!["install".to_owned(), "--frozen-lockfile".to_owned()],
            "pnpm-lock.yaml".to_owned(),
        )),
        ["cargo", "fetch", "--locked"] => Ok((
            "cargo".to_owned(),
            vec!["fetch".to_owned(), "--locked".to_owned()],
            "Cargo.lock".to_owned(),
        )),
        ["pip", "install", "-r", file] => {
            let relative = safe_relative_path(file)?;
            Ok((
                "pip".to_owned(),
                vec![
                    "install".to_owned(),
                    "-r".to_owned(),
                    redact_secrets(file, credentials),
                ],
                relative.to_string_lossy().into_owned(),
            ))
        }
        _ => Err(MaterializeError::PreActionsFormat),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static NEXT_ROOT: AtomicU64 = AtomicU64::new(0);

    const SECRET: &str = "SECRET-DO-NOT-LEAK-123456";

    struct TestRoot {
        path: PathBuf,
    }

    impl TestRoot {
        fn new() -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "fd-materialize-{}-{nanos}-{}",
                std::process::id(),
                NEXT_ROOT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).expect("create test root");
            Self { path }
        }
    }

    impl Drop for TestRoot {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.path).expect("remove test root");
        }
    }

    fn credential() -> Credential {
        Credential {
            credential_id: "cred-1".to_owned(),
            secret: SECRET.to_owned(),
        }
    }

    fn config() -> WorkspaceConfig {
        WorkspaceConfig {
            dirs: vec![".claude".to_owned()],
            files: vec![WorkspaceFile {
                path: "CLAUDE.md".to_owned(),
                content: format!("token={SECRET}\nmode=auto\n"),
            }],
            entry: WorkspaceEntry::Arg,
            env: Vec::new(),
        }
    }

    fn snapshot(config: Option<WorkspaceConfig>) -> ProfileSnapshot {
        ProfileSnapshot {
            session_id: "s1".to_owned(),
            profile_id: "profile-1".to_owned(),
            agent_id: "codex".to_owned(),
            credentials: vec![credential()],
            skills: vec![SkillSpec {
                skill_id: "skill-1".to_owned(),
                files: vec![SkillFile {
                    path: "nested/SKILL.md".to_owned(),
                    content: format!("secret: {SECRET}\n"),
                }],
            }],
            mcps: Vec::new(),
            workspace_config: config,
            pre_actions_json: None,
            verification: Verification::Unverified,
        }
    }

    fn all_files(root: &Path) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut pending = vec![root.to_path_buf()];
        while let Some(dir) = pending.pop() {
            for entry in fs::read_dir(&dir).expect("read dir") {
                let path = entry.expect("dir entry").path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    found.push(path);
                }
            }
        }
        found
    }

    struct FakeRunner {
        exit_code: i32,
        fail_with_secret: bool,
        calls: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl CommandRunner for FakeRunner {
        fn run(&self, program: &str, args: &[String], cwd: &Path) -> Result<i32, String> {
            self.calls.lock().expect("calls lock").push(format!(
                "{program} {} @ {}",
                args.join(" "),
                cwd.display()
            ));
            if self.fail_with_secret {
                return Err(format!("run failed with {SECRET}"));
            }
            assert!(cwd.is_dir());
            Ok(self.exit_code)
        }
    }

    #[test]
    fn unsupported_config_writes_nothing_and_uses_fixed_message() {
        let root = TestRoot::new();
        let report = materialize(&root.path, &snapshot(None)).expect("unsupported report");
        assert_eq!(report.state.as_str(), "不支持");
        assert_eq!(report.message, NO_WORKSPACE_CONFIG_MESSAGE);
        assert_eq!(
            report.worktree,
            session_worktree(&root.path, "s1").expect("path")
        );
        assert!(!report.worktree.exists());
        assert!(all_files(&root.path).is_empty());
        assert!(!root.path.join(".foundry").exists());
        assert!(report.credential_fingerprints.is_empty());
    }

    #[test]
    fn materialize_stages_files_fingerprints_and_entry_hint() {
        let root = TestRoot::new();
        let mut input = snapshot(Some(config()));
        input.pre_actions_json = None;
        let report = materialize(&root.path, &input).expect("materialize");
        assert_eq!(report.state.as_str(), "已放置（未验证）");
        assert_eq!(report.message, DEFAULT_STAGED_MESSAGE);
        assert_eq!(report.profile_json, report.worktree.join(PROFILE_FILE));
        assert_eq!(report.skill_files.len(), 1);
        assert_eq!(report.workspace_files.len(), 1);
        assert!(report.worktree.join(".claude").is_dir());
        assert!(report.worktree.join("CLAUDE.md").is_file());
        assert!(report
            .entry_hint
            .as_deref()
            .expect("arg hint")
            .contains("--config"));
        let profile_text = fs::read_to_string(&report.profile_json).expect("profile json");
        let profile: Value = serde_json::from_str(&profile_text).expect("profile value");
        assert_eq!(profile["fd_profile_id"], "profile-1");
        assert_eq!(profile["fd_agent_id"], "codex");
        assert_eq!(profile["fd_mcps"], serde_json::json!([]));
        assert_eq!(
            report.credential_fingerprints[0].fingerprint,
            // Independent oracle: sha256("SECRET-DO-NOT-LEAK-123456")[:12].
            "sha256:c23d3689c127"
        );
        assert!(profile_text.contains("sha256:"));
        assert!(!profile_text.contains(SECRET));
        for path in all_files(&root.path) {
            let text = fs::read_to_string(&path).expect("file text");
            assert!(
                !text.contains(SECRET),
                "secret leaked into {}",
                path.display()
            );
        }
        // A linked MCP is declared verbatim in the profile snapshot.
        let mut with_mcp = input.clone();
        with_mcp.mcps = vec![McpSpec {
            mcp_id: "mcp-1".to_owned(),
            name: "filesystem".to_owned(),
            transport: "stdio".to_owned(),
            command: Some("npx".to_owned()),
            args_json: Some("[\"-y\"]".to_owned()),
            url: None,
            env_json: Some("{\"ROOT\":\"/srv\"}".to_owned()),
        }];
        let mcp_root = TestRoot::new();
        let mcp_report = materialize(&mcp_root.path, &with_mcp).expect("mcp materialize");
        let mcp_profile_text =
            fs::read_to_string(&mcp_report.profile_json).expect("mcp profile json");
        let mcp_profile: Value =
            serde_json::from_str(&mcp_profile_text).expect("mcp profile value");
        let mcp = &mcp_profile["fd_mcps"][0];
        assert_eq!(mcp["fd_mcp_id"], "mcp-1");
        assert_eq!(mcp["fd_name"], "filesystem");
        assert_eq!(mcp["fd_transport"], "stdio");
        assert_eq!(mcp["fd_command"], "npx");
        assert_eq!(mcp["fd_args_json"], "[\"-y\"]");
        assert_eq!(mcp["fd_url"], Value::Null);
        assert_eq!(mcp["fd_env_json"], "{\"ROOT\":\"/srv\"}");

        assert!(!root.path.join(".foundry").exists());
    }

    #[test]
    fn verified_evidence_reports_effective() {
        let root = TestRoot::new();
        let mut input = snapshot(Some(WorkspaceConfig {
            dirs: Vec::new(),
            files: Vec::new(),
            entry: WorkspaceEntry::Auto,
            env: Vec::new(),
        }));
        input.verification = Verification::Verified;
        input.skills = Vec::new();
        input.credentials = Vec::new();
        let report = materialize(&root.path, &input).expect("materialize");
        assert_eq!(report.state.as_str(), "已生效");
        assert_eq!(report.message, DEFAULT_EFFECTIVE_MESSAGE);
        assert_eq!(report.entry_hint, None);
    }

    #[test]
    fn invalid_paths_and_session_ids_are_rejected() {
        for session in ["", ".", "..", "a/b", "a\\b"] {
            assert_eq!(
                session_worktree(Path::new("/tmp"), session),
                Err(MaterializeError::InvalidSessionId)
            );
        }
        assert_eq!(
            safe_relative_path(""),
            Err(MaterializeError::InvalidRelativePath)
        );
        assert_eq!(
            safe_relative_path("/abs"),
            Err(MaterializeError::InvalidRelativePath)
        );
        assert_eq!(
            safe_relative_path("../escape"),
            Err(MaterializeError::InvalidRelativePath)
        );
        assert_eq!(
            safe_single_segment("nested/segment"),
            Err(MaterializeError::InvalidRelativePath)
        );
        assert_eq!(
            safe_single_segment(".."),
            Err(MaterializeError::InvalidRelativePath)
        );
        assert!(safe_relative_path("nested/file.md").is_ok());
        assert!(safe_single_segment("skill-1").is_ok());
        assert_eq!(
            cleanup_session(Path::new("/tmp"), ".."),
            Err(MaterializeError::InvalidSessionId)
        );
        assert_eq!(
            WorkspaceEntry::from_wire("unknown"),
            Err(MaterializeError::WorkspaceConfig)
        );
        assert_eq!(WorkspaceEntry::from_wire("auto"), Ok(WorkspaceEntry::Auto));
        assert_eq!(
            WorkspaceEntry::from_wire("prompt"),
            Ok(WorkspaceEntry::Prompt)
        );
        assert_eq!(WorkspaceEntry::from_wire("arg"), Ok(WorkspaceEntry::Arg));
    }

    #[test]
    fn profile_json_pure_overwrite_drops_stale_keys_and_invalid_json() {
        let root = TestRoot::new();
        let worktree = session_worktree(&root.path, "s1").expect("path");
        fs::create_dir_all(worktree.join(".foundry")).expect("foundry dir");
        fs::write(
            worktree.join(PROFILE_FILE),
            r#"{"fd_other":"keep","fd_profile_id":"old"}"#,
        )
        .expect("skeleton");
        let report = materialize(&root.path, &snapshot(Some(config()))).expect("materialize");
        let text = fs::read_to_string(&report.profile_json).expect("profile text");
        let value: Value = serde_json::from_str(&text).expect("profile value");
        assert!(
            value.get("fd_other").is_none(),
            "pure overwrite drops stale skeleton keys: {value}"
        );
        assert_eq!(value["fd_profile_id"], "profile-1");

        // Invalid JSON is overwritten wholesale (pure overwrite), not rejected.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(
                worktree.join(PROFILE_FILE),
                fs::Permissions::from_mode(0o644),
            );
        }
        fs::write(worktree.join(PROFILE_FILE), "not json").expect("invalid profile");
        let report = materialize(&root.path, &snapshot(Some(config()))).expect("overwrite invalid");
        let text = fs::read_to_string(&report.profile_json).expect("profile text");
        let value: Value = serde_json::from_str(&text).expect("profile value");
        assert_eq!(value["fd_profile_id"], "profile-1");
    }

    #[test]
    fn non_object_profile_json_is_reset() {
        let root = TestRoot::new();
        let worktree = session_worktree(&root.path, "s1").expect("path");
        fs::create_dir_all(worktree.join(".foundry")).expect("foundry dir");
        fs::write(worktree.join(PROFILE_FILE), "[]").expect("array profile");
        let report = materialize(&root.path, &snapshot(Some(config()))).expect("materialize");
        let text = fs::read_to_string(&report.profile_json).expect("profile text");
        let value: Value = serde_json::from_str(&text).expect("profile value");
        assert!(value.is_object());
    }

    #[test]
    fn cleanup_removes_only_the_target_worktree() {
        let root = TestRoot::new();
        let target = session_worktree(&root.path, "s1").expect("target");
        fs::create_dir_all(target.join(".foundry")).expect("target dir");
        fs::write(target.join(".foundry/profile.json"), "{}").expect("profile file");
        cleanup_session(&root.path, "s1").expect("cleanup");
        assert!(!target.exists());
        assert!(root.path.join(".worktrees").is_dir());
    }

    #[test]
    fn pre_actions_classify_whitelist_and_record_traces() {
        let root = TestRoot::new();
        let worktree = session_worktree(&root.path, "s1").expect("path");
        fs::create_dir_all(&worktree).expect("worktree");
        for lock in [
            "package-lock.json",
            "pnpm-lock.yaml",
            "Cargo.lock",
            "requirements.txt",
        ] {
            fs::write(worktree.join(lock), "{}").expect("lockfile");
        }
        let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let runner = FakeRunner {
            exit_code: 3,
            fail_with_secret: false,
            calls: calls.clone(),
        };
        let mut input = snapshot(Some(config()));
        input.pre_actions_json = Some(
            serde_json::json!([
                "npm ci",
                "pnpm install --frozen-lockfile",
                "pip install -r requirements.txt",
                "cargo fetch --locked",
                "evil --rm"
            ])
            .to_string(),
        );
        input.credentials = vec![credential()];
        let traces = run_pre_actions(&root.path, &input, &runner);
        assert_eq!(traces.len(), 5);
        assert_eq!(traces[0].status, PreActionStatus::Failed);
        assert_eq!(traces[0].exit_code, Some(3));
        assert!(traces[0].lockfile.as_deref().is_some());
        assert_eq!(traces[3].status, PreActionStatus::Failed);
        assert_eq!(traces[3].exit_code, Some(3));
        assert_eq!(traces[4].status, PreActionStatus::Rejected);
        assert!(!pre_actions_succeeded(&traces));
        assert_eq!(calls.lock().expect("calls").len(), 4);
        for trace in &traces {
            assert!(!trace.command.contains(SECRET));
            assert!(!trace.reason.as_deref().unwrap_or("").contains(SECRET));
        }
        assert_eq!(MaterializationState::Effective.as_str(), "已生效");
        assert_eq!(PreActionStatus::Accepted.as_str(), "accepted");
        assert_eq!(PreActionStatus::Failed.as_str(), "failed");
        assert_eq!(PreActionStatus::Rejected.as_str(), "rejected");
    }

    #[test]
    fn pre_actions_reject_missing_lockfile_bad_json_and_bad_session() {
        let root = TestRoot::new();
        let worktree = session_worktree(&root.path, "s1").expect("path");
        fs::create_dir_all(&worktree).expect("worktree");
        let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let runner = FakeRunner {
            exit_code: 0,
            fail_with_secret: true,
            calls: calls.clone(),
        };
        let mut input = snapshot(None);
        input.pre_actions_json = Some(serde_json::json!(["npm ci"]).to_string());
        let traces = run_pre_actions(&root.path, &input, &runner);
        assert_eq!(traces[0].status, PreActionStatus::Rejected);
        assert!(traces[0]
            .reason
            .as_deref()
            .expect("reason")
            .contains("package-lock.json"));

        fs::write(worktree.join("package-lock.json"), "{}").expect("lockfile");
        let traces = run_pre_actions(&root.path, &input, &runner);
        assert_eq!(traces[0].status, PreActionStatus::Failed);
        assert!(traces[0]
            .reason
            .as_deref()
            .expect("reason")
            .contains("[REDACTED]"));
        assert!(!traces[0].reason.as_deref().unwrap_or("").contains(SECRET));

        input.pre_actions_json = Some("not json".to_owned());
        let traces = run_pre_actions(&root.path, &input, &runner);
        assert_eq!(traces[0].status, PreActionStatus::Rejected);
        assert_eq!(traces[0].command, "pre_actions_json");

        input.pre_actions_json = Some("{}".to_owned());
        let traces = run_pre_actions(&root.path, &input, &runner);
        assert_eq!(traces[0].status, PreActionStatus::Rejected);

        input.pre_actions_json = Some(serde_json::json!([1]).to_string());
        let traces = run_pre_actions(&root.path, &input, &runner);
        assert_eq!(traces[0].status, PreActionStatus::Rejected);

        input.session_id = "..".to_owned();
        input.pre_actions_json = None;
        let traces = run_pre_actions(&root.path, &input, &runner);
        assert_eq!(traces[0].status, PreActionStatus::Rejected);
        assert_eq!(traces[0].command, "session");
    }

    #[test]
    fn empty_pre_actions_are_success() {
        let root = TestRoot::new();
        let input = snapshot(None);
        let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let runner = FakeRunner {
            exit_code: 0,
            fail_with_secret: false,
            calls,
        };
        let traces = run_pre_actions(&root.path, &input, &runner);
        assert!(traces.is_empty());
        assert!(pre_actions_succeeded(&traces));
    }

    #[cfg(unix)]
    #[test]
    fn process_runner_reports_exit_code() {
        let root = TestRoot::new();
        let runner = ProcessCommandRunner;
        assert_eq!(runner.run("true", &[], &root.path), Ok(0));
        assert_eq!(runner.run("false", &[], &root.path), Ok(1));
        assert!(runner
            .run("definitely-not-a-real-command", &[], &root.path)
            .is_err());
    }

    #[test]
    fn error_messages_are_readable() {
        assert_eq!(
            MaterializeError::InvalidSessionId.to_string(),
            "会话标识非法"
        );
        assert_eq!(
            MaterializeError::RootPath.to_string(),
            "无法解析工作区根目录"
        );
        assert_eq!(
            MaterializeError::OutsideWorktree.to_string(),
            "物化路径越出会话工作目录"
        );
        assert_eq!(
            MaterializeError::InvalidRelativePath.to_string(),
            "工作目录内路径非法"
        );
        assert_eq!(
            MaterializeError::WorkspaceConfig.to_string(),
            "配置约定声明无效"
        );
        assert_eq!(
            MaterializeError::ProfileJson.to_string(),
            ".foundry/profile.json 内容无效"
        );
        assert_eq!(
            MaterializeError::PreActionsFormat.to_string(),
            "启动前动作必须是字符串数组"
        );
        assert!(MaterializeError::Io("boom".to_owned())
            .to_string()
            .contains("boom"));
        assert!(std::error::Error::source(&MaterializeError::Io("x".to_owned())).is_none());
    }

    #[test]
    fn escape_attempt_is_rejected_before_writing_outside() {
        let root = TestRoot::new();
        let outside = root.path.join("outside");
        fs::create_dir_all(&outside).expect("outside dir");
        let worktree = session_worktree(&root.path, "s1").expect("target");
        fs::create_dir_all(worktree.parent().expect("parent")).expect("worktrees dir");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &worktree).expect("symlink");
        #[cfg(not(unix))]
        fs::create_dir_all(&worktree).expect("target dir");
        let result = materialize(&root.path, &snapshot(Some(config())));
        #[cfg(unix)]
        assert_eq!(result, Err(MaterializeError::OutsideWorktree));
        #[cfg(not(unix))]
        assert!(result.is_ok());
        #[cfg(unix)]
        assert!(all_files(&outside).is_empty());
    }

    #[test]
    fn helper_error_paths_and_entry_hints_are_covered() {
        let root = TestRoot::new();
        let other_root = TestRoot::new();
        let missing_root = root.path.join("missing-root");
        assert_eq!(
            ensure_target_within_root(&missing_root, &missing_root.join("x")),
            Err(MaterializeError::RootPath)
        );
        assert_eq!(
            ensure_target_within_root(&root.path, &other_root.path),
            Err(MaterializeError::OutsideWorktree)
        );
        let target = session_worktree(&root.path, "s1").expect("target");
        assert!(ensure_target_within_root(&root.path, &target).is_ok());
        assert!(cleanup_session(&root.path, "s2").is_ok());

        let blocker = root.path.join("blocker");
        fs::write(&blocker, "x").expect("blocker");
        assert!(write_text_file(&blocker.join("child"), "x").is_err());
        assert!(write_text_file(&root.path, "x").is_err());
        assert_eq!(
            safe_relative_path("a\\b"),
            Err(MaterializeError::InvalidRelativePath)
        );
        assert_eq!(
            safe_single_segment(""),
            Err(MaterializeError::InvalidRelativePath)
        );
        assert_eq!(
            safe_single_segment("a\\b"),
            Err(MaterializeError::InvalidRelativePath)
        );
        assert_eq!(
            entry_hint(&target, WorkspaceEntry::Prompt).as_deref(),
            Some("配置与技能在工作目录，请先读")
        );
        assert_eq!(
            classify_action("pip install -r ../x", &[]),
            Err(MaterializeError::InvalidRelativePath)
        );
        assert_eq!(
            redact_secrets(
                "abc",
                &[Credential {
                    credential_id: "empty".to_owned(),
                    secret: String::new(),
                }]
            ),
            "abc"
        );

        let profile_dir = session_worktree(&root.path, "s1").expect("profile target");
        fs::create_dir_all(profile_dir.join(PROFILE_FILE)).expect("profile directory");
        assert!(matches!(
            materialize(&root.path, &snapshot(Some(config()))),
            Err(MaterializeError::Io(_))
        ));

        let file_root = root.path.join("file-root");
        fs::write(&file_root, "x").expect("file root");
        let mut input = snapshot(None);
        input.session_id = "s3".to_owned();
        let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let runner = FakeRunner {
            exit_code: 0,
            fail_with_secret: false,
            calls,
        };
        let traces = run_pre_actions(&file_root, &input, &runner);
        assert_eq!(traces[0].command, "worktree");
        assert_eq!(traces[0].status, PreActionStatus::Rejected);

        #[cfg(unix)]
        {
            let symlink_root = TestRoot::new();
            let outside = symlink_root.path.join("outside");
            fs::create_dir_all(&outside).expect("outside");
            std::os::unix::fs::symlink(&outside, symlink_root.path.join(".worktrees"))
                .expect("symlink parent");
            let symlink_target = session_worktree(&symlink_root.path, "s1").expect("target");
            assert_eq!(
                ensure_target_within_root(&symlink_root.path, &symlink_target),
                Err(MaterializeError::OutsideWorktree)
            );
            fs::remove_file(symlink_root.path.join(".worktrees")).expect("remove symlink");
            fs::remove_dir_all(&outside).expect("remove outside");
        }
    }

    #[test]
    fn successful_pre_action_is_accepted() {
        let root = TestRoot::new();
        let worktree = session_worktree(&root.path, "s1").expect("path");
        fs::create_dir_all(&worktree).expect("worktree");
        fs::write(worktree.join("package-lock.json"), "{}").expect("lockfile");
        let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let runner = FakeRunner {
            exit_code: 0,
            fail_with_secret: false,
            calls,
        };
        let mut input = snapshot(Some(config()));
        input.pre_actions_json = Some(serde_json::json!(["npm ci"]).to_string());
        let traces = run_pre_actions(&root.path, &input, &runner);
        assert_eq!(traces[0].status, PreActionStatus::Accepted);
        assert_eq!(traces[0].exit_code, Some(0));
        assert!(pre_actions_succeeded(&traces));
    }
}
