//! Hub Git outbox: durable outward actions (`push_branch` / `sync_remote`)
//! drained from the `git_outbox` table. Moved verbatim from the old
//! monolithic `git.rs` (v0.11.1 internal decoupling); behavior is unchanged.

use std::path::Path;

use base64::Engine as _;
use serde_json::{json, Value};

use super::engine::{GitEngine, MAX_BUNDLE_B64_LEN, OUTBOX_RETRY_DELAY_MS, TASK_BRANCH_PREFIX};
use storage;

/// "passes validation, rejected by SQL".
pub const POLICY_PULL: &str = storage::REMOTE_POLICIES[0];
/// Repository policy: push only; see [`POLICY_PULL`] for why the value lives
/// in storage.
pub const POLICY_PUSH: &str = storage::REMOTE_POLICIES[1];
/// Repository policy: push after pull; see [`POLICY_PULL`].
pub const POLICY_PUSH_PULL: &str = storage::REMOTE_POLICIES[2];

/// Divergence verdict recorded on a remote after a non-fast-forward fetch.
pub const DIVERGENCE_DIVERGED: &str = "diverged";

/// Credential kinds, taken from [`storage::CREDENTIAL_KINDS`]; see
/// [`POLICY_PULL`] for why the values live in storage.
pub const KIND_BASIC: &str = storage::CREDENTIAL_KINDS[0];
/// Credential kind for an HTTPS access token; see [`POLICY_PULL`].
pub const KIND_ACCESS_TOKEN: &str = storage::CREDENTIAL_KINDS[1];
/// Credential kind for an SSH private key; see [`POLICY_PULL`].
pub const KIND_SSH_KEY: &str = storage::CREDENTIAL_KINDS[2];

/// Outbox kind: land a node bundle into the bare repository.
pub const OUTBOX_PUSH_BRANCH: &str = "push_branch";
/// Outbox kind: apply a remote policy (`pull` / `push` / `push_pull`).
pub const OUTBOX_SYNC_REMOTE: &str = "sync_remote";

/// Outbox row states, mirroring `storage::validate_outbox_fields`.
pub(crate) const OUTBOX_PENDING: &str = "pending";
pub(crate) const OUTBOX_DONE: &str = "done";
const OUTBOX_FAILED: &str = "failed";

/// Pending rows claimed per worker pass.
const OUTBOX_CLAIM_LIMIT: usize = 16;

/// Seconds between outbox worker polls. The worker loop lives in `http.rs`
/// next to `serve`; one pass drains every project's pending rows.
pub(crate) const OUTBOX_POLL_SECS: u64 = 5;

fn is_terminal_state(state: &str) -> bool {
    matches!(
        state,
        protocol::vocabulary::TASK_STATE_DONE | protocol::vocabulary::TASK_STATE_FAILED
    )
}

/// Validate a remote policy string.
pub(crate) fn valid_policy(policy: &str) -> bool {
    matches!(policy, POLICY_PULL | POLICY_PUSH | POLICY_PUSH_PULL)
}

/// Error text when a task branch name is not a `fd/*` branch.
pub(crate) fn invalid_branch_reason(branch_name: &str) -> String {
    format!("invalid task branch name {branch_name}: must start with {TASK_BRANCH_PREFIX}")
}

/// The human-readable divergence suggestion shown in the web code area.
pub(crate) fn divergence_suggestion(remote_name: &str, default_branch: &str) -> String {
    format!("git fetch {remote_name} && git merge {remote_name}/{default_branch}")
}

// ---------------------------------------------------------------------------
// Outbox processing
// ---------------------------------------------------------------------------

/// One durable outward action is drained directly from its outbox row by
/// [`run_outbox_pass`]; no wrapper type is kept (4a trim).
/// Run one worker pass over a project's pending outbox rows. Each claimed
/// row is processed exactly once per pass; failures land in `failed` with
/// the readable reason and can be re-queued by a later pass.
pub fn run_outbox_pass(
    storage: &mut storage::Storage,
    engine: &GitEngine,
    project_id: &str,
    now: i64,
) -> Result<usize, storage::StorageError> {
    // A row whose task is no longer live (session gone or terminal) must
    // not be executed against the bare repository; it is finished as
    // failed without touching git. Checked before claiming so a dead
    // task's rows never enter git at all.
    let pending = storage.list_git_outbox(project_id)?;
    for entry in &pending {
        if entry.state != OUTBOX_PENDING {
            continue;
        }
        let Some(session_id) = &entry.session_id else {
            continue;
        };
        let live = match storage.get_session(session_id) {
            Ok(Some(session)) => !is_terminal_state(session.state.as_deref().unwrap_or_default()),
            Ok(None) => false,
            Err(error) => return Err(error),
        };
        if !live {
            let reason = format!("task {session_id} is no longer live");
            storage.finish_git_outbox(&entry.outbox_id, OUTBOX_FAILED, Some(&reason), None)?;
        }
    }
    let claimed = storage.claim_pending_git_outbox(project_id, now, OUTBOX_CLAIM_LIMIT)?;
    let mut processed = 0usize;
    for entry in claimed {
        match process_outbox_action(storage, engine, &entry, now) {
            Ok(()) => {
                storage.finish_git_outbox(&entry.outbox_id, OUTBOX_DONE, None, None)?;
            }
            Err(reason) => {
                storage.finish_git_outbox(
                    &entry.outbox_id,
                    OUTBOX_FAILED,
                    Some(&reason),
                    Some(now.saturating_add(OUTBOX_RETRY_DELAY_MS)),
                )?;
            }
        }
        processed += 1;
    }
    Ok(processed)
}

/// Run one worker pass over every project that has pending outbox rows.
/// Returns the total number of rows processed across projects. A storage
/// failure for one project aborts the pass with that error; per-row git
/// failures are recorded on their rows (see [`run_outbox_pass`]).
pub fn run_outbox_pass_all(
    storage: &mut storage::Storage,
    engine: &GitEngine,
    now: i64,
) -> Result<usize, storage::StorageError> {
    let projects = storage.list_projects()?;
    let mut total = 0usize;
    for project in &projects {
        total += run_outbox_pass(storage, engine, &project.project_id, now)?;
    }
    Ok(total)
}

fn process_outbox_action(
    storage: &mut storage::Storage,
    engine: &GitEngine,
    entry: &storage::GitOutbox,
    now: i64,
) -> Result<(), String> {
    let payload: Value = serde_json::from_str(&entry.payload_json)
        .map_err(|error| format!("outbox payload is not valid JSON: {error}"))?;
    match entry.kind.as_str() {
        OUTBOX_PUSH_BRANCH => process_push_branch(storage, engine, entry, &payload),
        OUTBOX_SYNC_REMOTE => process_sync_remote(storage, engine, entry, &payload, now),
        other => Err(format!("unknown git outbox kind {other}")),
    }
}

fn payload_string(payload: &Value, key: &str) -> Result<String, String> {
    payload
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("outbox payload missing {key}"))
}

fn project_repo(
    storage: &storage::Storage,
    project_id: &str,
) -> Result<storage::ProjectRepo, String> {
    storage
        .get_project_repo(project_id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("project {project_id} has no repository"))
}

fn process_push_branch(
    storage: &storage::Storage,
    engine: &GitEngine,
    entry: &storage::GitOutbox,
    payload: &Value,
) -> Result<(), String> {
    let repo = project_repo(storage, &entry.project_id)?;
    let branch_name = payload_string(payload, "branch_name")?;
    let head_sha = payload_string(payload, "head_sha")?;
    let bundle_b64 = payload_string(payload, "fd_bundle_b64")?;
    if bundle_b64.len() > MAX_BUNDLE_B64_LEN {
        return Err(format!(
            "bundle is {} bytes, over the {MAX_BUNDLE_B64_LEN} byte limit",
            bundle_b64.len()
        ));
    }
    if !branch_name.starts_with(TASK_BRANCH_PREFIX) {
        return Err(invalid_branch_reason(&branch_name));
    }
    let bundle_bytes = base64::engine::general_purpose::STANDARD
        .decode(bundle_b64.as_bytes())
        .map_err(|error| format!("bundle is not valid base64: {error}"))?;
    engine.unbundle_into(&repo.storage_path, &bundle_bytes, &branch_name, &head_sha)?;
    let now_ms = now_millis()?;
    storage
        .update_task_branch_head(
            entry.session_id.as_deref().unwrap_or_default(),
            &head_sha,
            now_ms,
        )
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn process_sync_remote(
    storage: &mut storage::Storage,
    engine: &GitEngine,
    entry: &storage::GitOutbox,
    payload: &Value,
    now: i64,
) -> Result<(), String> {
    let repo = project_repo(storage, &entry.project_id)?;
    let remote_id = payload_string(payload, "remote_id")?;
    let remote = storage
        .get_repo_remote(&remote_id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("remote {remote_id} does not exist"))?;
    let credentials = remote_credentials(storage, engine, &remote)?;
    match remote.policy.as_str() {
        POLICY_PULL => pull_remote(storage, engine, &repo, &remote, &credentials, now),
        POLICY_PUSH => push_remote(engine, &repo, &remote, &credentials, payload),
        POLICY_PUSH_PULL => {
            pull_remote(storage, engine, &repo, &remote, &credentials, now)?;
            push_remote(engine, &repo, &remote, &credentials, payload)
        }
        other => Err(format!("unknown remote policy {other}")),
    }
}

fn pull_remote(
    storage: &mut storage::Storage,
    engine: &GitEngine,
    repo: &storage::ProjectRepo,
    remote: &storage::RepoRemote,
    credentials: &[storage::RepoCredential],
    now: i64,
) -> Result<(), String> {
    let default_branch = repo.default_branch.clone();
    let before = engine
        .default_branch_head(&repo.storage_path, &default_branch)?
        .or_else(|| engine.resolve_head(Path::new(&repo.storage_path)));
    engine.fetch_remote(&repo.storage_path, remote, credentials)?;
    let after = engine
        .default_branch_head(&repo.storage_path, &default_branch)?
        .or_else(|| engine.resolve_head(Path::new(&repo.storage_path)));
    // Fast-forward judgment reads HEAD before and after the fetch directly,
    // never `update_repo_remote_fetch` COALESCE-after-write semantics: the
    // fetched SHA is only recorded through this comparison.
    let is_fast_forward = match (&before, &after) {
        (Some(before_sha), Some(after_sha)) => {
            before_sha == after_sha
                || engine.is_ancestor(&repo.storage_path, before_sha, after_sha)?
        }
        (None, Some(_)) => true,
        (Some(_), None) => false,
        (None, None) => true,
    };
    let divergence = if is_fast_forward {
        None
    } else {
        Some(DIVERGENCE_DIVERGED.to_owned())
    };
    let last_fetched = after.clone().or_else(|| remote.last_fetched_sha.clone());
    storage
        .update_repo_remote_fetch(
            &remote.remote_id,
            last_fetched.as_deref(),
            divergence.as_deref(),
            now,
        )
        .map_err(|error| error.to_string())?;
    if divergence.as_deref() == Some(DIVERGENCE_DIVERGED) {
        return Err(format!(
            "upstream {} diverged from local {}; suggested: {}",
            remote.name,
            default_branch,
            divergence_suggestion(&remote.name, &default_branch)
        ));
    }
    Ok(())
}

fn push_remote(
    engine: &GitEngine,
    repo: &storage::ProjectRepo,
    remote: &storage::RepoRemote,
    credentials: &[storage::RepoCredential],
    payload: &Value,
) -> Result<(), String> {
    let branch_name = match payload_string(payload, "branch_name") {
        Ok(name) => name,
        Err(error) => {
            if remote.policy == POLICY_PUSH_PULL {
                // push_pull rows enqueued before branch fields existed (or
                // enqueued by the pull-only fast path) carry no task branch:
                // a pull-only push_pull sync has nothing to push and must
                // not fail the whole row.
                // A push_pull row without a task branch cannot push
                // anything; failing the row keeps the outbox honest instead
                // of reporting a sync that never happened.
                return Err(format!(
                    "push_pull sync for remote {} has no task branch payload: {error}",
                    remote.remote_id
                ));
            }
            return Err(error);
        }
    };
    let head_sha = payload_string(payload, "head_sha")?;
    if !branch_name.starts_with(TASK_BRANCH_PREFIX) {
        return Err(invalid_branch_reason(&branch_name));
    }
    match engine.branch_head(&repo.storage_path, &branch_name)? {
        Some(found) if found == head_sha => {}
        _ => {
            return Err(format!(
                "head {head_sha} for {branch_name} not found in Hub bare repository; refusing implicit fetch"
            ));
        }
    }
    engine.push_branch_ref(&repo.storage_path, remote, &branch_name, credentials)
}

fn remote_credentials(
    storage: &storage::Storage,
    engine: &GitEngine,
    remote: &storage::RepoRemote,
) -> Result<Vec<storage::RepoCredential>, String> {
    let links = storage
        .list_remote_credentials(&remote.remote_id)
        .map_err(|error| error.to_string())?;
    let mut credentials = Vec::new();
    for link in &links {
        let Some(credential) = storage
            .get_repo_credential(&link.credential_id)
            .map_err(|error| error.to_string())?
        else {
            continue;
        };
        if engine.secret_path(&credential.credential_id).exists() {
            credentials.push(credential);
        }
    }
    Ok(credentials)
}

pub(crate) fn now_millis() -> Result<i64, String> {
    // The outbox worker runs outside the HTTP clock; read the real clock so
    // a `pushed_at` stamp is never fabricated.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("clock unavailable: {error}"))?;
    i64::try_from(now.as_millis()).map_err(|error| format!("clock overflow: {error}"))
}

/// Bundle acceptance handed from ingress to the outbox (all ids owned).
pub struct PushBranchBundle {
    pub execution_id: String,
    pub session_id: String,
    pub project_id: String,
    pub branch_name: String,
    pub head_sha: String,
    pub bundle_b64: String,
}

/// Enqueue one `push_branch` action for an accepted node bundle. Called from
/// ingress after the execution ownership check passes.
pub fn enqueue_push_branch(
    storage: &storage::Storage,
    stage1_id: impl Fn() -> String,
    bundle: &PushBranchBundle,
) -> Result<storage::GitOutbox, storage::StorageError> {
    if bundle.bundle_b64.len() > MAX_BUNDLE_B64_LEN {
        return Err(storage::invalid(format!(
            "bundle for execution {} is {} bytes, over the {MAX_BUNDLE_B64_LEN} byte limit",
            bundle.execution_id,
            bundle.bundle_b64.len()
        )));
    }
    let key = format!(
        "{OUTBOX_PUSH_BRANCH}:{}:{}",
        bundle.execution_id, bundle.head_sha
    );
    let entry = storage::GitOutbox {
        outbox_id: stage1_id(),
        kind: OUTBOX_PUSH_BRANCH.to_owned(),
        project_id: bundle.project_id.clone(),
        session_id: Some(bundle.session_id.clone()),
        execution_id: Some(bundle.execution_id.clone()),
        payload_json: json!({
            "branch_name": bundle.branch_name,
            "head_sha": bundle.head_sha,
            "fd_bundle_b64": bundle.bundle_b64,
        })
        .to_string(),
        idempotency_key: key,
        state: OUTBOX_PENDING.to_owned(),
        attempts: 0,
        last_error: None,
        next_attempt_at: None,
    };
    storage.insert_git_outbox(&entry)
}

/// Record the task branch at dispatch time (`has_code = 1` only). Called from
/// `encode_task_assign` before the frame is sent, so a node bundle arriving
/// later has a known branch/base pair to verify against.
pub fn record_task_branch(
    storage: &storage::Storage,
    session_id: &str,
    project_id: &str,
    branch_name: &str,
    base_sha: &str,
) -> Result<(), storage::StorageError> {
    storage.insert_task_branch(&storage::TaskBranch {
        session_id: session_id.to_owned(),
        project_id: project_id.to_owned(),
        branch_name: branch_name.to_owned(),
        base_sha: base_sha.to_owned(),
        head_sha: None,
        pushed_at: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_policy_accepts_the_storage_vocabulary_only() {
        assert!(valid_policy("pull"));
        assert!(valid_policy("push"));
        assert!(valid_policy("push_pull"));
        assert!(!valid_policy("merge"));
        assert!(!valid_policy(""));
        assert!(!valid_policy("Pull"));
    }

    #[test]
    fn invalid_branch_reason_names_the_required_prefix() {
        assert_eq!(
            invalid_branch_reason("main"),
            format!("invalid task branch name main: must start with {TASK_BRANCH_PREFIX}")
        );
    }

    #[test]
    fn divergence_suggestion_names_fetch_then_merge() {
        assert_eq!(
            divergence_suggestion("origin", "main"),
            "git fetch origin && git merge origin/main"
        );
    }

    #[test]
    fn is_terminal_state_matches_only_terminal_vocabularies() {
        assert!(is_terminal_state(protocol::vocabulary::TASK_STATE_DONE));
        assert!(is_terminal_state(protocol::vocabulary::TASK_STATE_FAILED));
        assert!(!is_terminal_state("running"));
        assert!(!is_terminal_state(""));
    }

    /// The hub reads its policy/kind vocabulary out of `storage`, so this
    /// pins the wire strings that API clients and the SQL `CHECK`
    /// constraints see: reordering `storage::REMOTE_POLICIES` or
    /// `storage::CREDENTIAL_KINDS` without touching these aliases would
    /// silently swap the meaning of a policy or kind.
    #[test]
    fn policy_and_kind_constants_keep_their_wire_values() {
        assert_eq!(POLICY_PULL, "pull");
        assert_eq!(POLICY_PUSH, "push");
        assert_eq!(POLICY_PUSH_PULL, "push_pull");
        assert_eq!(KIND_BASIC, "basic");
        assert_eq!(KIND_ACCESS_TOKEN, "token");
        assert_eq!(KIND_SSH_KEY, "ssh_key");
        assert_eq!(
            [POLICY_PULL, POLICY_PUSH, POLICY_PUSH_PULL],
            storage::REMOTE_POLICIES,
            "hub policies must be exactly the storage vocabulary"
        );
        assert_eq!(
            [KIND_BASIC, KIND_ACCESS_TOKEN, KIND_SSH_KEY],
            storage::CREDENTIAL_KINDS,
            "hub credential kinds must be exactly the storage vocabulary"
        );
    }
}
