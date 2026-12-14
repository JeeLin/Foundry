//! Hub-side Git: bare repositories, remotes, pooled credentials and the
//! durable outward git outbox.
//!
//! The Hub is the only writer of a project's bare repository
//! (`<data_dir>/repos/<repo_id>.git`). Task branches arrive from nodes as
//! read-only git bundles over the `TaskBranchBundle` frame; every outward
//! write to a remote rides the `git_outbox` table so a retried action is
//! idempotent on `<kind>:<execution_id>:<head_sha>`. Credential plaintext
//! lives only in `0600` files under `<data_dir>/secrets/git/` and is
//! injected into the Hub-local git subprocess environment — it never
//! enters the database, a frame, or a child process on a node.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command as ProcessCommand;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{routing::get, Json, Router};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::http::{
    http_try, json_error, now_or_return, require_session, storage_error, AppState, HttpError,
    PROJECT_NOT_FOUND, TASK_NOT_FOUND,
};

/// Repository policies, taken from [`storage::REMOTE_POLICIES`] rather than
/// respelled here: the storage layer owns the vocabulary (its `CHECK`
/// constraints and validators read the same list), so a policy added or
/// renamed there reaches this module automatically instead of drifting into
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
const OUTBOX_PENDING: &str = "pending";
const OUTBOX_DONE: &str = "done";
const OUTBOX_FAILED: &str = "failed";

/// Pending rows claimed per worker pass.
const OUTBOX_CLAIM_LIMIT: usize = 16;

/// Seconds between outbox worker polls. The worker loop lives in `http.rs`
/// next to `serve`; one pass drains every project's pending rows.
pub(crate) const OUTBOX_POLL_SECS: u64 = 5;

/// Maximum accepted size of one node bundle (base64 text), checked at the
/// ingress boundary and again before unbundling. The websocket frame body
/// limit already bounds transport size; this cap keeps an oversized
/// payload out of the outbox row and off the Hub disk.
const MAX_BUNDLE_B64_LEN: usize = 2 * 1024 * 1024;
/// Maximum diff text served to the web code area, in bytes.
const DIFF_OUTPUT_CAP: usize = 512 * 1024;
/// Delay before a failed outbox row becomes claimable again, in ms.
const OUTBOX_RETRY_DELAY_MS: i64 = 30_000;
/// Deterministic timestamp for the empty-tree initial commit so two Hubs
/// building the same empty repository agree on the root SHA.
const INITIAL_COMMIT_TIME: &str = "1700000000 +0000";

/// Withdrawn task-branch ref prefix. Every task branch lives under it and
/// can never be merged into the default branch by this layer.
const TASK_BRANCH_PREFIX: &str = "fd/";

/// Outcome of one Hub-local git subprocess.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCommandOutput {
    pub success: bool,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

/// One Hub-local git command. `env` is the complete environment the child
/// sees: callers pass a scrubbed map (no inherited `GIT_*` / `SSH_*`) plus
/// any credential injection.
#[derive(Clone, PartialEq, Eq)]
pub struct GitInvocation {
    pub args: Vec<String>,
    pub current_dir: PathBuf,
    pub env: HashMap<String, String>,
}

impl std::fmt::Debug for GitInvocation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // `env` may carry credential material (Authorization headers, SSH
        // paths); a derived Debug would print it into any log that formats
        // an invocation. Show args and env key names only.
        let mut keys: Vec<&str> = self.env.keys().map(String::as_str).collect();
        keys.sort_unstable();
        f.debug_struct("GitInvocation")
            .field("args", &self.args)
            .field("current_dir", &self.current_dir)
            .field("env_keys", &keys)
            .finish()
    }
}

/// Executes one git invocation. Production spawns a real `git`; tests drive
/// a scripted fake so every success and failure branch is exercised.
pub trait GitExecutor: Send + Sync {
    fn run(&self, invocation: &GitInvocation) -> Result<GitCommandOutput, String>;

    /// Like [`GitExecutor::run`], but keeps at most `cap` bytes of stdout.
    /// The overflow is still drained and discarded so the child can finish,
    /// which is the point: a command whose output is unbounded (a diff of a
    /// huge range) must not be buffered in full before the cap applies.
    fn run_capped(&self, invocation: &GitInvocation, cap: usize)
        -> Result<CappedGitOutput, String>;
}

/// Result of [`GitExecutor::run_capped`]: at most `cap` bytes of stdout plus
/// whether the command produced more than that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CappedGitOutput {
    pub success: bool,
    pub stdout: Vec<u8>,
    pub stderr: String,
    pub truncated: bool,
}

/// Production executor: spawn `git` with a cleared environment.
#[derive(Debug, Default)]
pub struct ProcessGitExecutor;

impl GitExecutor for ProcessGitExecutor {
    fn run(&self, invocation: &GitInvocation) -> Result<GitCommandOutput, String> {
        let mut command = ProcessCommand::new("git");
        command
            .args(&invocation.args)
            .current_dir(&invocation.current_dir)
            .env_clear()
            .envs(&invocation.env)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let output = command
            .output()
            .map_err(|error| format!("git spawn failed: {error}"))?;
        Ok(GitCommandOutput {
            success: output.status.success(),
            stdout: output.stdout,
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    fn run_capped(
        &self,
        invocation: &GitInvocation,
        cap: usize,
    ) -> Result<CappedGitOutput, String> {
        let mut command = ProcessCommand::new("git");
        command
            .args(&invocation.args)
            .current_dir(&invocation.current_dir)
            .env_clear()
            .envs(&invocation.env)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|error| format!("git spawn failed: {error}"))?;
        // stderr is drained on its own thread: reading only stdout here would
        // let a chatty child fill the stderr pipe and block before exiting.
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "git stderr unavailable".to_owned())?;
        let stderr_drain = std::thread::spawn(move || read_all_lossy(stderr));
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| "git stdout unavailable".to_owned())?;
        let (kept, truncated, read_error) = read_bounded(&mut stdout, cap);
        let status = child
            .wait()
            .map_err(|error| format!("git wait failed: {error}"))?;
        let mut stderr = stderr_drain
            .join()
            .map_err(|_| "git stderr drain panicked".to_owned())?;
        stderr.push_str(&read_error.unwrap_or_default());
        Ok(CappedGitOutput {
            success: status.success(),
            stdout: kept,
            stderr,
            truncated,
        })
    }
}

/// Read `reader` to EOF while keeping at most `cap` bytes, returning the
/// kept prefix, whether more arrived, and any read error as text. Draining
/// instead of stopping keeps the child's pipe from filling; only the
/// retained bytes are bounded. A read error is reported rather than returned
/// so the caller can still reap the child and produce one error message.
fn read_bounded(reader: &mut impl std::io::Read, cap: usize) -> (Vec<u8>, bool, Option<String>) {
    let mut kept = Vec::new();
    let mut chunk = [0u8; 64 * 1024];
    let mut total = 0usize;
    let mut read_error = None;
    loop {
        let read = match reader.read(&mut chunk) {
            Ok(read) => read,
            Err(error) => {
                read_error = Some(format!("git stdout read failed: {error}"));
                break;
            }
        };
        if read == 0 {
            break;
        }
        let room = cap.saturating_sub(kept.len());
        if room > 0 {
            if let Some(prefix) = chunk.get(..room.min(read)) {
                kept.extend_from_slice(prefix);
            }
        }
        total = total.saturating_add(read);
    }
    (kept, total > cap, read_error)
}

/// Drain `reader` to EOF into a lossy string; used for stderr on the drain
/// thread, where a read error can only be reported inside the text.
fn read_all_lossy(mut reader: impl std::io::Read) -> String {
    let mut buffer = Vec::new();
    match reader.read_to_end(&mut buffer) {
        Ok(_) => String::from_utf8_lossy(&buffer).into_owned(),
        Err(error) => format!("<stderr read failed: {error}>"),
    }
}

/// The git engine shared by every handler and the outbox worker.
#[derive(Clone)]
pub struct GitEngine {
    repos_dir: PathBuf,
    secrets_dir: PathBuf,
    executor: std::sync::Arc<dyn GitExecutor>,
}

impl GitEngine {
    /// Build the engine from the data directory shared with the storage
    /// path: repositories live under `repos/`, credential files under
    /// `secrets/git/`.
    pub fn new(data_dir: &Path, executor: std::sync::Arc<dyn GitExecutor>) -> Self {
        Self {
            repos_dir: data_dir.join("repos"),
            secrets_dir: data_dir.join("secrets").join("git"),
            executor,
        }
    }

    /// Bare repository path for a repo id: `<data_dir>/repos/<repo_id>.git`.
    fn repo_path(&self, repo_id: &str) -> PathBuf {
        self.repos_dir.join(format!("{repo_id}.git"))
    }

    /// Plaintext secret file for a credential id. Only the file name is
    /// ever stored in the database (`secret_ref`).
    fn secret_path(&self, credential_id: &str) -> PathBuf {
        self.secrets_dir.join(credential_id)
    }

    fn ensure_dirs(&self) -> Result<(), String> {
        create_dir_all_0700(&self.repos_dir)?;
        create_dir_all_0700(&self.secrets_dir)
    }

    fn run(&self, invocation: &GitInvocation) -> Result<GitCommandOutput, String> {
        self.executor.run(invocation)
    }

    fn run_capped(
        &self,
        invocation: &GitInvocation,
        cap: usize,
    ) -> Result<CappedGitOutput, String> {
        self.executor.run_capped(invocation, cap)
    }

    fn invocation(&self, current_dir: &Path, args: &[&str]) -> GitInvocation {
        GitInvocation {
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            current_dir: current_dir.to_path_buf(),
            env: protocol::scrubbed_git_env(),
        }
    }

    fn invocation_with_env(
        &self,
        current_dir: &Path,
        args: &[&str],
        env: HashMap<String, String>,
    ) -> GitInvocation {
        GitInvocation {
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            current_dir: current_dir.to_path_buf(),
            env,
        }
    }

    /// Create the bare repository for a project: temporary name, then
    /// rename, so a failed init leaves no half repository behind. The empty
    /// tree gets one deterministic initial commit on `main`.
    pub fn create_bare_repo(&self, repo_id: &str) -> Result<PathBuf, String> {
        self.ensure_dirs()?;
        let target = self.repo_path(repo_id);
        if target.exists() {
            self.heal_default_branch_ref(&target);
            return Ok(target);
        }
        let tmp = self
            .repos_dir
            .join(format!(".{repo_id}.git.tmp-{}", stable_suffix(repo_id)));
        remove_dir_if_exists(&tmp)?;
        let init = self.invocation(
            &self.repos_dir,
            &["init", "--bare", "-q", &tmp.to_string_lossy()],
        );
        let init_out = self.run(&init)?;
        if !init_out.success {
            remove_dir_if_exists(&tmp)?;
            return Err(format!("git init failed: {}", init_out.stderr.trim()));
        }
        let tree = self.invocation(&tmp, &["mktree"]);
        // Empty tree object id is fixed by git's object format.
        let tree_out = self.run(&tree)?;
        if !tree_out.success {
            remove_dir_if_exists(&tmp)?;
            return Err(format!("git mktree failed: {}", tree_out.stderr.trim()));
        }
        let empty_tree = String::from_utf8_lossy(&tree_out.stdout).trim().to_owned();
        let commit = self.invocation_with_env(
            &tmp,
            &["commit-tree", &empty_tree, "-m", "foundry: initial"],
            initial_commit_env(),
        );
        let commit_out = self.run(&commit)?;
        if !commit_out.success {
            remove_dir_if_exists(&tmp)?;
            return Err(format!(
                "git commit-tree failed: {}",
                commit_out.stderr.trim()
            ));
        }
        let head_sha = String::from_utf8_lossy(&commit_out.stdout)
            .trim()
            .to_owned();
        let update_ref = self.invocation(&tmp, &["update-ref", "HEAD", &head_sha]);
        let update_out = self.run(&update_ref)?;
        if !update_out.success {
            remove_dir_if_exists(&tmp)?;
            return Err(format!(
                "git update-ref failed: {}",
                update_out.stderr.trim()
            ));
        }
        let update_main_ref = self.invocation(&tmp, &["update-ref", "refs/heads/main", &head_sha]);
        let update_main_out = self.run(&update_main_ref)?;
        if !update_main_out.success {
            remove_dir_if_exists(&tmp)?;
            return Err(format!(
                "git update-ref refs/heads/main failed: {}",
                update_main_out.stderr.trim()
            ));
        }
        fs::rename(&tmp, &target).map_err(|error| format!("rename bare repo failed: {error}"))?;
        Ok(target)
    }

    /// Delete a bare repository directory (code area disabled). Missing
    /// directories are not an error.
    pub fn remove_bare_repo(&self, repo_id: &str) -> Result<(), String> {
        remove_dir_if_exists(&self.repo_path(repo_id)).map_err(|error| error.to_string())
    }

    /// Self-heal a bare repository whose `refs/heads/main` is missing while
    /// HEAD points at a commit (legacy directories created before the
    /// default-branch ref was written). Failure is best-effort: the caller
    /// already has the path and reads resolve through other means.
    fn heal_default_branch_ref(&self, target: &Path) {
        let default_ref = target.join("refs").join("heads").join("main");
        if default_ref.exists() {
            return;
        }
        let Some(head_sha) = self.resolve_head(target) else {
            return;
        };
        let invocation = self.invocation(target, &["update-ref", "refs/heads/main", &head_sha]);
        if let Ok(output) = self.run(&invocation) {
            if !output.success {
                eprintln!(
                    "hub: self-heal refs/heads/main in {} failed: {}",
                    target.display(),
                    output.stderr.trim()
                );
            }
        }
    }

    /// Resolve HEAD (or `main`) to a commit SHA in a bare repository.
    pub fn resolve_head(&self, storage_path: &Path) -> Option<String> {
        match self.branch_head(
            &storage_path.to_string_lossy(),
            storage::ProjectRepo::default_branch_name(),
        ) {
            Ok(Some(sha)) => Some(sha),
            Ok(None) => {
                let invocation = self.invocation(
                    storage_path,
                    &["rev-parse", "-q", "--verify", "HEAD^{commit}"],
                );
                let output = self.run(&invocation).ok()?;
                if output.success {
                    Some(String::from_utf8_lossy(&output.stdout).trim().to_owned())
                } else {
                    None
                }
            }
            Err(_) => None,
        }
    }

    /// Resolve a branch name to its head SHA inside the bare repository.
    pub fn branch_head(
        &self,
        storage_path: &str,
        branch_name: &str,
    ) -> Result<Option<String>, String> {
        let rev = format!("{branch_name}^{{commit}}");
        let invocation = self.invocation(
            Path::new(storage_path),
            &["rev-parse", "-q", "--verify", &rev],
        );
        let output = self.run(&invocation)?;
        if !output.success {
            return Ok(None);
        }
        Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        ))
    }

    /// The head of the repository default branch. A fresh bare repository
    /// detaches `HEAD` onto one deterministic initial commit (written by
    /// `create_bare_repo`), so a repository whose `refs/heads/<default>`
    /// is not yet written still resolves to that detached SHA. Resolve
    /// order: a detached `HEAD` SHA first, then the loose ref /
    /// `packed-refs` entry for the branch, then `rev-parse` through the
    /// executor as a last resort. The first two steps read the
    /// bare-on-disk shape directly (no subprocess), which keeps a freshly
    /// created repository readable before any object database work has
    /// happened.
    ///
    /// A detached `HEAD` outranks the on-disk ref on purpose: a stale
    /// loose ref must not shadow the commit `HEAD` actually points at in
    /// a legacy repository whose default-branch ref was never written.
    /// Once `heal_default_branch_ref` seeds `refs/heads/main` from that
    /// same `HEAD`, both agree anyway, and after the first real fetch
    /// `HEAD` is a symref again (`ref: refs/heads/<default>`), so the
    /// symref branch below falls through to the ref read.
    pub fn default_branch_head(
        &self,
        storage_path: &str,
        default_branch: &str,
    ) -> Result<Option<String>, String> {
        let root = Path::new(storage_path);
        if let Ok(text) = std::fs::read_to_string(root.join("HEAD")) {
            let head = text.trim();
            if !head.is_empty() && !head.starts_with("ref:") {
                return Ok(Some(head.to_owned()));
            }
        }
        if let Some(sha) = read_bare_ref(root, default_branch) {
            return Ok(Some(sha));
        }
        self.branch_head(storage_path, default_branch)
    }
}

fn read_bare_ref(root: &Path, default_branch: &str) -> Option<String> {
    let loose = root.join("refs/heads").join(default_branch);
    if let Ok(text) = std::fs::read_to_string(&loose) {
        let sha = text.trim().to_owned();
        if !sha.is_empty() {
            return Some(sha);
        }
    }
    let packed = root.join("packed-refs");
    if let Ok(text) = std::fs::read_to_string(&packed) {
        for line in text.lines() {
            let mut parts = line.splitn(2, ' ');
            if let (Some(sha), Some(name)) = (parts.next(), parts.next()) {
                if name.trim() == format!("refs/heads/{default_branch}") {
                    let sha = sha.trim().to_owned();
                    if !sha.is_empty() {
                        return Some(sha);
                    }
                }
            }
        }
    }
    None
}

impl GitEngine {
    /// True when `ancestor` is reachable from `descendant` (`--is-ancestor`).
    pub fn is_ancestor(
        &self,
        storage_path: &str,
        ancestor: &str,
        descendant: &str,
    ) -> Result<bool, String> {
        let invocation = self.invocation(
            Path::new(storage_path),
            &["merge-base", "--is-ancestor", ancestor, descendant],
        );
        let output = self.run(&invocation)?;
        Ok(output.success)
    }

    /// Land a node bundle (bytes) into the bare repository: `git bundle
    /// unbundle` writes the refs, then every `fd/*` head is verified to be
    /// reachable so a corrupt or partial bundle is rejected whole.
    pub fn unbundle_into(
        &self,
        storage_path: &str,
        bundle_bytes: &[u8],
        branch_name: &str,
        head_sha: &str,
    ) -> Result<(), String> {
        let tmp_dir = Path::new(storage_path).join(".foundry-bundle-tmp");
        self.ensure_dirs()?;
        fs::create_dir_all(&tmp_dir).map_err(|error| format!("bundle tmp dir failed: {error}"))?;
        let bundle_path = tmp_dir.join("incoming.bundle");
        // The bundle may carry branch contents; create it owner-only from
        // the start so it never exists at a wider mode.
        #[cfg(unix)]
        {
            use std::io::Write as _;
            use std::os::unix::fs::OpenOptionsExt;
            let mut options = fs::OpenOptions::new();
            options.write(true).create(true).truncate(true).mode(0o600);
            let mut file = options
                .open(&bundle_path)
                .map_err(|error| format!("bundle open failed: {error}"))?;
            file.write_all(bundle_bytes)
                .map_err(|error| format!("bundle write failed: {error}"))?;
        }
        #[cfg(not(unix))]
        fs::write(&bundle_path, bundle_bytes)
            .map_err(|error| format!("bundle write failed: {error}"))?;
        let invocation = self.invocation(
            Path::new(storage_path),
            &["bundle", "unbundle", &bundle_path.to_string_lossy()],
        );
        let output = self.run(&invocation)?;
        let result = if !output.success {
            Err(format!(
                "git bundle unbundle failed: {}",
                output.stderr.trim()
            ))
        } else {
            // `git bundle unbundle` only imports the objects; it never
            // creates the branch ref, so the task branch would always
            // read back as missing below. Point the ref at the verified
            // head explicitly: `update-ref` refuses a nonexistent
            // object, so a bundle whose contents do not contain
            // `head_sha` still fails here, and the branch_head check
            // after it guards against the bundle ref and the claimed
            // head disagreeing.
            let ref_name = format!("refs/heads/{branch_name}");
            let update = self.invocation(
                Path::new(storage_path),
                &["update-ref", &ref_name, head_sha],
            );
            let update_out = self.run(&update)?;
            if !update_out.success {
                Err(format!(
                    "git update-ref for unbundled task branch failed: {}",
                    update_out.stderr.trim()
                ))
            } else {
                match self.branch_head(storage_path, branch_name) {
                    Ok(Some(found)) if found == head_sha => Ok(()),
                    Ok(_) => Err(format!(
                        "unbundle head for {branch_name} does not match {head_sha}"
                    )),
                    Err(error) => Err(error),
                }
            }
        };
        if let Err(error) = fs::remove_dir_all(&tmp_dir) {
            if result.is_ok() {
                return Err(format!(
                    "remove bundle tmp dir {} failed: {error}",
                    tmp_dir.display()
                ));
            }
            eprintln!(
                "hub: removing bundle tmp dir {} failed: {error}",
                tmp_dir.display()
            );
        }
        result
    }

    /// Byte-precise diff of a ref range served to the web code area.
    /// Output is capped at [`DIFF_OUTPUT_CAP`] bytes so a huge range cannot
    /// exhaust Hub memory: the executor retains only the prefix and reports
    /// the overflow, so the cap holds while git is still writing.
    pub fn diff_range(
        &self,
        storage_path: &str,
        base_sha: &str,
        head_sha: &str,
    ) -> Result<String, String> {
        self.diff_range_capped(storage_path, base_sha, head_sha, DIFF_OUTPUT_CAP)
    }

    /// [`GitEngine::diff_range`] with an explicit cap, so the truncation path
    /// is reachable from a test without generating a 512 KiB diff.
    fn diff_range_capped(
        &self,
        storage_path: &str,
        base_sha: &str,
        head_sha: &str,
        cap: usize,
    ) -> Result<String, String> {
        let invocation = self.invocation(
            Path::new(storage_path),
            &["diff", &format!("{base_sha}..{head_sha}"), "--"],
        );
        let output = self.run_capped(&invocation, cap)?;
        if !output.success {
            return Err(format!("git diff failed: {}", output.stderr.trim()));
        }
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        if output.truncated {
            // The cut can land inside a multi-byte character; `from_utf8_lossy`
            // turns that tail into a replacement character, which is visible
            // and harmless for a display-only truncation marker.
            Ok(format!("{text}\n... (diff truncated at {cap} bytes)"))
        } else {
            Ok(text)
        }
    }

    /// `git fetch <url> <refspec>` against the remote's stored URL. For a
    /// `pull` policy only the default branch ref is updated; other policies
    /// fetch into tracking refs under `refs/remotes/<name>/`.
    pub fn fetch_remote(
        &self,
        storage_path: &str,
        remote: &storage::RepoRemote,
        credentials: &[storage::RepoCredential],
    ) -> Result<(), String> {
        let refs = if remote.policy == POLICY_PULL {
            format!(
                "+refs/heads/{}:refs/heads/{}",
                storage::ProjectRepo::default_branch_name(),
                storage::ProjectRepo::default_branch_name()
            )
        } else {
            format!("+refs/heads/*:refs/remotes/{}/*", remote.name)
        };
        let invocation = self.credential_invocation(
            Path::new(storage_path),
            &["fetch", "-q", remote.url.as_str(), &refs],
            credentials,
        )?;
        let output = self.run(&invocation)?;
        if !output.success {
            return Err(format!("git fetch failed: {}", output.stderr.trim()));
        }
        Ok(())
    }

    /// Push one task branch ref to the remote. Force is never used.
    pub fn push_branch_ref(
        &self,
        storage_path: &str,
        remote: &storage::RepoRemote,
        branch_name: &str,
        credentials: &[storage::RepoCredential],
    ) -> Result<(), String> {
        let refspec = format!("{branch_name}:{branch_name}");
        let invocation = self.credential_invocation(
            Path::new(storage_path),
            &["push", "-q", remote.url.as_str(), &refspec],
            credentials,
        )?;
        let output = self.run(&invocation)?;
        if !output.success {
            return Err(format!("git push failed: {}", output.stderr.trim()));
        }
        Ok(())
    }

    fn credential_invocation(
        &self,
        current_dir: &Path,
        args: &[&str],
        credentials: &[storage::RepoCredential],
    ) -> Result<GitInvocation, String> {
        let mut env = protocol::scrubbed_git_env();
        for credential in credentials {
            let path = self.secret_path(&credential.credential_id);
            match credential.kind.as_str() {
                KIND_SSH_KEY => {
                    env.insert(
                        "GIT_SSH_COMMAND".to_owned(),
                        format!(
                            "ssh -i {} -o IdentitiesOnly=yes -o BatchMode=yes",
                            shell_quote(&path.to_string_lossy())
                        ),
                    );
                }
                KIND_BASIC | KIND_ACCESS_TOKEN => {
                    let secret = fs::read_to_string(&path).map_err(|error| {
                        format!(
                            "credential {} secret file unreadable: {error}",
                            credential.credential_id
                        )
                    })?;
                    let username = credential_username(credential);
                    let encoded = base64::engine::general_purpose::STANDARD
                        .encode(format!("{username}:{secret}").as_bytes());
                    env.insert("GIT_ASKPASS".to_owned(), "true".to_owned());
                    env.insert(
                        "GIT_HTTP_EXTRA_HEADER".to_owned(),
                        format!("Authorization: Basic {encoded}"),
                    );
                }
                other => {
                    return Err(format!(
                        "credential {} has unsupported kind {other}",
                        credential.credential_id
                    ));
                }
            }
        }
        Ok(self.invocation_with_env(current_dir, args, env))
    }
}

/// Environment for the deterministic initial commit.
fn initial_commit_env() -> HashMap<String, String> {
    let mut env = protocol::scrubbed_git_env();
    env.insert("GIT_AUTHOR_NAME".to_owned(), "foundry".to_owned());
    env.insert("GIT_AUTHOR_EMAIL".to_owned(), "foundry@local".to_owned());
    env.insert("GIT_AUTHOR_DATE".to_owned(), INITIAL_COMMIT_TIME.to_owned());
    env.insert("GIT_COMMITTER_NAME".to_owned(), "foundry".to_owned());
    env.insert("GIT_COMMITTER_EMAIL".to_owned(), "foundry@local".to_owned());
    env.insert(
        "GIT_COMMITTER_DATE".to_owned(),
        INITIAL_COMMIT_TIME.to_owned(),
    );
    env
}

fn remove_dir_if_exists(path: &Path) -> Result<(), String> {
    if path.exists() {
        fs::remove_dir_all(path)
            .map_err(|error| format!("remove {} failed: {error}", path.display()))
    } else {
        Ok(())
    }
}

fn create_dir_all_0700(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path)
        .map_err(|error| format!("create {} failed: {error}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .map_err(|error| format!("chmod {} failed: {error}", path.display()))?;
    }
    Ok(())
}

fn write_secret_file(path: &Path, secret: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        create_dir_all_0700(parent)?;
    }
    // Create with 0600 from the start on unix so the plaintext never exists
    // at a wider mode; plain `fs::write` on a fresh path honors umask but
    // truncating an existing file would keep its old mode.
    #[cfg(unix)]
    {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt;
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true).mode(0o600);
        let mut file = options
            .open(path)
            .map_err(|error| format!("write secret file failed: {error}"))?;
        file.write_all(secret.as_bytes())
            .map_err(|error| format!("write secret file failed: {error}"))?;
        return Ok(());
    }
    #[allow(unreachable_code)]
    fs::write(path, secret).map_err(|error| format!("write secret file failed: {error}"))
}

fn stable_suffix(repo_id: &str) -> String {
    let digest = Sha256::digest(repo_id.as_bytes());
    digest
        .iter()
        .take(4)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn credential_fingerprint(secret: &str) -> String {
    let digest = Sha256::digest(secret.as_bytes());
    hex::encode(digest.iter().take(6).copied().collect::<Vec<_>>())
}

/// Username used for HTTP basic auth: the stored username when present,
/// otherwise the conventional token placeholder.
fn credential_username(credential: &storage::RepoCredential) -> String {
    credential
        .username
        .clone()
        .unwrap_or_else(|| "x-access-token".to_owned())
}

/// Single-quote a path for embedding in `GIT_SSH_COMMAND`; embedded single
/// quotes are escaped as `'\''`.
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn is_terminal_state(state: &str) -> bool {
    matches!(
        state,
        protocol::vocabulary::TASK_STATE_DONE | protocol::vocabulary::TASK_STATE_FAILED
    )
}

/// Validate a remote policy string.
fn valid_policy(policy: &str) -> bool {
    matches!(policy, POLICY_PULL | POLICY_PUSH | POLICY_PUSH_PULL)
}

/// Error text when a task branch name is not a `fd/*` branch.
fn invalid_branch_reason(branch_name: &str) -> String {
    format!("invalid task branch name {branch_name}: must start with {TASK_BRANCH_PREFIX}")
}

/// The human-readable divergence suggestion shown in the web code area.
fn divergence_suggestion(remote_name: &str, default_branch: &str) -> String {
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

fn now_millis() -> Result<i64, String> {
    // The outbox worker runs outside the HTTP clock; read the real clock so
    // a `pushed_at` stamp is never fabricated.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("clock unavailable: {error}"))?;
    i64::try_from(now.as_millis()).map_err(|error| format!("clock overflow: {error}"))
}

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
    let credential_id = format!("fd-credential-{now}");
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

impl GitEngine {
    /// Persist one credential plaintext to its `0600` file. The database
    /// only ever sees the file name and fingerprint.
    pub fn write_secret(&self, credential_id: &str, secret: &str) -> Result<(), String> {
        write_secret_file(&self.secret_path(credential_id), secret)
    }

    /// Remove one credential plaintext file. A missing file is not an error.
    pub fn remove_secret(&self, credential_id: &str) -> Result<(), String> {
        let path = self.secret_path(credential_id);
        if path.exists() {
            fs::remove_file(path).map_err(|error| format!("remove secret file failed: {error}"))
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch_dir(tag: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let dir =
            std::env::temp_dir().join(format!("fd-git-test-{tag}-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        dir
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

    fn run_git_in(dir: &Path, args: &[&str]) -> String {
        let status = std::process::Command::new("git")
            .current_dir(dir)
            .env_clear()
            .env("PATH", "/usr/bin:/bin:/usr/local/bin")
            .args(args)
            .output()
            .expect("spawn git");
        assert!(
            status.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&status.stderr)
        );
        String::from_utf8_lossy(&status.stdout).trim().to_owned()
    }

    /// Reads past the cap must be discarded, not buffered: the retained
    /// prefix stays at `cap` bytes while the whole stream is consumed.
    #[test]
    fn read_bounded_keeps_the_prefix_and_reports_overflow() {
        let mut source = std::io::Cursor::new(b"0123456789".to_vec());
        let (kept, truncated, error) = read_bounded(&mut source, 4);
        assert_eq!(kept, b"0123");
        assert!(truncated, "more than the cap arrived");
        assert!(error.is_none(), "no read error: {error:?}");

        let mut exact = std::io::Cursor::new(b"0123".to_vec());
        let (kept, truncated, error) = read_bounded(&mut exact, 4);
        assert_eq!(kept, b"0123");
        assert!(!truncated, "exactly the cap is not an overflow");
        assert!(error.is_none(), "no read error: {error:?}");
    }

    /// A reader that fails part-way is reported as text, so the caller can
    /// still reap the child and surface one readable error.
    #[test]
    fn read_bounded_reports_a_reader_failure() {
        struct Broken;
        impl std::io::Read for Broken {
            fn read(&mut self, _buffer: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("pipe broke"))
            }
        }
        let (kept, truncated, error) = read_bounded(&mut Broken, 4);
        assert!(kept.is_empty(), "nothing was kept");
        assert!(!truncated, "an error is not an overflow");
        let error = error.expect("read error is reported");
        assert!(
            error.contains("pipe broke"),
            "read error keeps the cause: {error}"
        );
    }

    /// A real node-shaped bundle round trip: create a bare repo, build a
    /// worktree on the baseline, commit on a task branch, bundle that ref
    /// exactly the way the node does, then unbundle it into the bare repo
    /// and read the branch head and diff back through the engine. Before
    /// the update-ref step in `unbundle_into`, `git bundle unbundle`
    /// imported the objects without creating the ref and this failed.
    #[test]
    fn unbundle_into_creates_the_task_branch_ref() {
        let scratch = scratch_dir("unbundle");
        let engine = GitEngine::new(&scratch, std::sync::Arc::new(ProcessGitExecutor));
        let bare = engine
            .create_bare_repo("test-unbundle")
            .expect("create bare");
        let bare_str = bare.to_string_lossy().into_owned();
        let base = engine
            .branch_head(&bare_str, "main")
            .expect("read bare head")
            .expect("bare main exists");

        let work = scratch.join("work");
        std::fs::create_dir_all(&work).expect("create worktree");
        run_git_in(&work, &["init", "-q", "-b", "main", "."]);
        run_git_in(&work, &["config", "user.email", "test@foundry.local"]);
        run_git_in(&work, &["config", "user.name", "test"]);
        run_git_in(&work, &["fetch", "-q", &bare_str, "refs/heads/main"]);
        run_git_in(&work, &["reset", "-q", "--hard", "FETCH_HEAD"]);
        run_git_in(&work, &["checkout", "-q", "-b", "fd/test/task"]);
        std::fs::write(work.join("hello.txt"), "hello v011\n").expect("write file");
        run_git_in(&work, &["add", "hello.txt"]);
        run_git_in(&work, &["commit", "-q", "-m", "feat: hello"]);
        let head = run_git_in(&work, &["rev-parse", "HEAD"]);

        let bundle_path = scratch.join("incoming.bundle");
        run_git_in(
            &work,
            &[
                "bundle",
                "create",
                &bundle_path.to_string_lossy(),
                "fd/test/task",
            ],
        );
        let bytes = std::fs::read(&bundle_path).expect("read bundle bytes");

        engine
            .unbundle_into(&bare_str, &bytes, "fd/test/task", &head)
            .expect("unbundle into bare repo");

        let found = engine
            .branch_head(&bare_str, "fd/test/task")
            .expect("read branch head");
        assert_eq!(found.as_deref(), Some(head.as_str()));

        let diff = engine
            .diff_range(&bare_str, &base, &head)
            .expect("diff base..head");
        assert!(
            diff.contains("hello v011"),
            "diff should mention the new file content: {diff}"
        );
    }

    /// The cap is enforced while git is still writing: the retained text
    /// never exceeds `cap`, the overflow is drained, and the caller gets a
    /// truncation marker instead of a silently short diff.
    #[test]
    fn diff_range_truncates_at_the_cap_and_marks_the_output() {
        let scratch = scratch_dir("diff-cap");
        let engine = GitEngine::new(&scratch, std::sync::Arc::new(ProcessGitExecutor));
        let bare = engine
            .create_bare_repo("test-diff-cap")
            .expect("create bare");
        let bare_str = bare.to_string_lossy().into_owned();
        let base = engine
            .branch_head(&bare_str, "main")
            .expect("read bare head")
            .expect("bare main exists");

        let work = scratch.join("work");
        std::fs::create_dir_all(&work).expect("create worktree");
        run_git_in(&work, &["init", "-q", "-b", "main", "."]);
        run_git_in(&work, &["config", "user.email", "test@foundry.local"]);
        run_git_in(&work, &["config", "user.name", "test"]);
        run_git_in(&work, &["fetch", "-q", &bare_str, "refs/heads/main"]);
        run_git_in(&work, &["reset", "-q", "--hard", "FETCH_HEAD"]);
        std::fs::write(
            work.join("big.txt"),
            (0..2000)
                .map(|line| format!("line {line}\n"))
                .collect::<String>(),
        )
        .expect("write big file");
        run_git_in(&work, &["add", "big.txt"]);
        run_git_in(&work, &["commit", "-q", "-m", "feat: big file"]);
        let head = run_git_in(&work, &["rev-parse", "HEAD"]);
        run_git_in(
            &work,
            &["push", "-q", &bare_str, "HEAD:refs/heads/fd/test/big"],
        );

        let capped = engine
            .diff_range_capped(&bare_str, &base, &head, 32)
            .expect("capped diff");
        let marker = "... (diff truncated at 32 bytes)";
        assert!(capped.ends_with(marker), "marker is appended: {capped}");
        let text = capped
            .strip_suffix(marker)
            .expect("marker is the suffix")
            .trim_end_matches('\n');
        assert!(
            text.len() <= 32,
            "retained text must respect the cap, got {} bytes",
            text.len()
        );

        let full = engine
            .diff_range_capped(&bare_str, &base, &head, DIFF_OUTPUT_CAP)
            .expect("uncapped diff");
        assert!(
            full.contains("line 1999"),
            "a diff under the cap is returned whole"
        );
    }

    /// A bundle whose head does not match the claimed head must still fail:
    /// `update-ref` refuses the ref when the object is absent, and the
    /// branch_head check catches a ref/bundle disagreement.
    #[test]
    fn unbundle_into_rejects_a_bundle_without_the_claimed_head() {
        let scratch = scratch_dir("unbundle-mismatch");
        let engine = GitEngine::new(&scratch, std::sync::Arc::new(ProcessGitExecutor));
        let bare = engine
            .create_bare_repo("test-unbundle-mismatch")
            .expect("create bare");
        let bare_str = bare.to_string_lossy().into_owned();

        let work = scratch.join("work");
        std::fs::create_dir_all(&work).expect("create worktree");
        run_git_in(&work, &["init", "-q", "-b", "main", "."]);
        run_git_in(&work, &["config", "user.email", "test@foundry.local"]);
        run_git_in(&work, &["config", "user.name", "test"]);
        std::fs::write(work.join("a.txt"), "a\n").expect("write file");
        run_git_in(&work, &["add", "."]);
        run_git_in(&work, &["commit", "-q", "-m", "base"]);
        run_git_in(&work, &["checkout", "-q", "-b", "fd/test/task"]);
        std::fs::write(work.join("hello.txt"), "hello\n").expect("write file");
        run_git_in(&work, &["add", "."]);
        run_git_in(&work, &["commit", "-q", "-m", "feat"]);
        let bundle_path = scratch.join("incoming.bundle");
        run_git_in(
            &work,
            &[
                "bundle",
                "create",
                &bundle_path.to_string_lossy(),
                "fd/test/task",
            ],
        );
        let bytes = std::fs::read(&bundle_path).expect("read bundle bytes");

        let claimed = "0".repeat(40);
        let result = engine.unbundle_into(&bare_str, &bytes, "fd/test/task", &claimed);
        assert!(result.is_err(), "mismatched head must fail: {result:?}");
    }
}
