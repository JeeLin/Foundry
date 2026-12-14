//! Hub Git execution engine: the subprocess executor and `GitEngine`
//! bare-repository operations. Moved verbatim from the old monolithic
//! `git.rs` (v0.11.1 internal decoupling); behavior is unchanged.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command as ProcessCommand;

use base64::Engine as _;
use sha2::{Digest, Sha256};

use super::outbox::{KIND_ACCESS_TOKEN, KIND_BASIC, KIND_SSH_KEY, POLICY_PULL};
use storage;

/// Maximum accepted size of one node bundle (base64 text), checked at the
/// ingress boundary and again before unbundling. The websocket frame body
/// limit already bounds transport size; this cap keeps an oversized
/// payload out of the outbox row and off the Hub disk.
pub(crate) const MAX_BUNDLE_B64_LEN: usize = 2 * 1024 * 1024;
/// Maximum diff text served to the web code area, in bytes.
pub(crate) const DIFF_OUTPUT_CAP: usize = 512 * 1024;
/// Delay before a failed outbox row becomes claimable again, in ms.
pub(crate) const OUTBOX_RETRY_DELAY_MS: i64 = 30_000;
/// Deterministic timestamp for the empty-tree initial commit so two Hubs
/// building the same empty repository agree on the root SHA.
pub(crate) const INITIAL_COMMIT_TIME: &str = "1700000000 +0000";

/// Withdrawn task-branch ref prefix. Every task branch lives under it and
/// can never be merged into the default branch by this layer.
pub(crate) const TASK_BRANCH_PREFIX: &str = "fd/";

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
    pub(crate) fn secret_path(&self, credential_id: &str) -> PathBuf {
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

pub(crate) fn create_dir_all_0700(path: &Path) -> Result<(), String> {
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

pub(crate) fn stable_suffix(repo_id: &str) -> String {
    let digest = Sha256::digest(repo_id.as_bytes());
    digest
        .iter()
        .take(4)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(crate) fn credential_fingerprint(secret: &str) -> String {
    let digest = Sha256::digest(secret.as_bytes());
    hex::encode(digest.iter().take(6).copied().collect::<Vec<_>>())
}

/// Username used for HTTP basic auth: the stored username when present,
/// otherwise the conventional token placeholder.
pub(crate) fn credential_username(credential: &storage::RepoCredential) -> String {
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
    use super::super::engine::*;
    use super::super::*;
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
