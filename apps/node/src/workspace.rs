//! Fixed session working directories and per-session Git worktrees.
//!
//! The node keeps one bare cache per repository and creates an independent
//! worktree per session, locked to the base commit resolved when the session
//! starts. Tokens only ever travel as a temporary `-c http.extraHeader` and
//! are redacted from every error message.

use crate::Config;
use protocol::{GitCommandPayload, SessionCommand};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Result of preparing a session workspace on the node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedWorkspace {
    pub cwd: PathBuf,
    pub base_commit: String,
    pub work_branch: String,
}

/// Narrow git execution boundary so unit tests can record arguments without
/// running git or touching the network.
pub(crate) trait GitExec: Send + Sync {
    fn run(&self, args: &[String], envs: &[(String, String)]) -> Result<String, String>;
}

/// Real git runner. `GIT_TERMINAL_PROMPT=0` keeps an unattended node from
/// waiting for a password prompt.
pub(crate) struct ProcessGitExec;

impl GitExec for ProcessGitExec {
    fn run(&self, args: &[String], envs: &[(String, String)]) -> Result<String, String> {
        let mut command = Command::new("git");
        command.args(args).env("GIT_TERMINAL_PROMPT", "0");
        for (key, value) in envs {
            command.env(key, value);
        }
        let output = command
            .output()
            .map_err(|error| format!("无法执行 git: {error}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            return Err(format!("git {} 失败: {}{}", args.join(" "), stderr.trim(), stdout.trim()));
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }
}

fn sanitize_component(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        fallback.to_string()
    } else {
        cleaned
    }
}

fn short_hash(value: &str) -> String {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    format!("{:012x}", hasher.finish() & 0xffff_ffff_ffff)
}

fn short_session_id(session_id: &str) -> String {
    let short: String = session_id.chars().take(8).collect();
    sanitize_component(&short, "session")
}

/// Resolves the session working directory without touching the filesystem.
/// An explicit work directory from Hub wins so resumes never move.
pub(crate) fn resolve_work_dir(request: &SessionCommand, config: &Config) -> PathBuf {
    let explicit = request.fd_work_dir.trim();
    if !explicit.is_empty() {
        let requested = PathBuf::from(explicit);
        if requested.is_absolute() {
            return requested;
        }
        return config.work_dir.join(requested);
    }
    let session = sanitize_component(&request.session_id, "session");
    let project = sanitize_component(request.fd_project_id.trim(), "proj");
    if request.fd_project_id.trim().is_empty() {
        config.work_dir.join("default").join(session)
    } else if request.fd_git_url.trim().is_empty() {
        config
            .work_dir
            .join("projects")
            .join(project)
            .join(session)
    } else {
        config
            .work_dir
            .join("worktrees")
            .join(project)
            .join(session)
    }
}

/// Ensures a plain (non-git) working directory exists.
fn ensure_plain_dir(cwd: &Path) -> Result<(), String> {
    if cwd.exists() {
        if cwd.is_dir() {
            return Ok(());
        }
        return Err(format!("工作目录 {} 不是目录", cwd.display()));
    }
    std::fs::create_dir_all(cwd)
        .map_err(|error| format!("无法创建工作目录 {}: {error}", cwd.display()))
}

/// `-c http.extraHeader=...` prefix for HTTPS git authentication. Tokens are
/// passed per command and never written into `.git/config` or the clone URL.
pub(crate) fn git_auth_args(token: &str) -> Vec<String> {
    if token.trim().is_empty() {
        return Vec::new();
    }
    vec![
        "-c".to_string(),
        format!("http.extraHeader=Authorization: Bearer {}", token.trim()),
    ]
}

pub(crate) fn redact(text: &str, secrets: &[&str]) -> String {
    let mut ordered: Vec<&str> = secrets
        .iter()
        .copied()
        .filter(|secret| !secret.is_empty())
        .collect();
    ordered.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    let mut cleaned = text.to_string();
    for secret in ordered {
        cleaned = cleaned.replace(secret, "***");
    }
    cleaned
}

fn is_hex_sha(value: &str) -> bool {
    value.len() == 40 && value.chars().all(|ch| ch.is_ascii_hexdigit())
}

fn repo_key(project_slug: &str, git_url: &str) -> String {
    format!(
        "{}-{}",
        sanitize_component(project_slug, "proj"),
        short_hash(git_url)
    )
}

fn git_open(
    git: &dyn GitExec,
    args: &[String],
    token: &str,
) -> Result<String, String> {
    git.run(args, &[("GIT_TERMINAL_PROMPT".to_string(), "0".to_string())])
        .map_err(|error| redact(&error, &[token]))
}

fn ensure_git_worktree(
    request: &SessionCommand,
    config: &Config,
    git: &dyn GitExec,
) -> Result<ResolvedWorkspace, String> {
    let token = request.fd_git_token.trim();
    let clean_url = request.fd_git_url.trim();
    let project_slug = sanitize_component(request.fd_project_slug.trim(), "proj");
    let bare = config
        .work_dir
        .join("repos")
        .join(format!("{}.git", repo_key(&project_slug, clean_url)));
    let auth = git_auth_args(token);
    if !bare.exists() {
        if let Some(parent) = bare.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("无法创建仓库缓存目录 {}: {error}", parent.display()))?;
        }
        let mut args = auth.clone();
        args.extend([
            "clone".to_string(),
            "--bare".to_string(),
            clean_url.to_string(),
            bare.to_string_lossy().into_owned(),
        ]);
        git_open(git, &args, token)?;
    }
    let bare_text = bare.to_string_lossy().into_owned();
    let mut set_url = vec![
        "-C".to_string(),
        bare_text.clone(),
        "remote".to_string(),
        "set-url".to_string(),
        "origin".to_string(),
        clean_url.to_string(),
    ];
    // `remote set-url` fails on a fresh bare clone without an origin; add it
    // instead so a bare cache always has the clean URL.
    if git_open(git, &set_url, token).is_err() {
        set_url = vec![
            "-C".to_string(),
            bare_text.clone(),
            "remote".to_string(),
            "add".to_string(),
            "origin".to_string(),
            clean_url.to_string(),
        ];
        git_open(git, &set_url, token)?;
    }
    let mut fetch = vec!["-C".to_string(), bare_text.clone()];
    fetch.extend(auth.clone());
    fetch.extend([
        "fetch".to_string(),
        "origin".to_string(),
        "+refs/heads/*:refs/remotes/origin/*".to_string(),
    ]);
    git_open(git, &fetch, token)?;
    let base_branch = if request.fd_base_branch.trim().is_empty() {
        "main".to_string()
    } else {
        request.fd_base_branch.trim().to_string()
    };
    let base_commit = git_open(
        git,
        &[
            "-C".to_string(),
            bare_text.clone(),
            "rev-parse".to_string(),
            format!("refs/remotes/origin/{base_branch}"),
        ],
        token,
    )?;
    if !is_hex_sha(&base_commit) {
        return Err(format!("无法解析远端分支 origin/{base_branch} 的 commit"));
    }
    let work_branch = if request.fd_work_branch.trim().is_empty() {
        format!(
            "fd/{}/{}",
            project_slug,
            short_session_id(&request.session_id)
        )
    } else {
        request.fd_work_branch.trim().to_string()
    };
    let cwd = resolve_work_dir(request, config);
    if cwd.join(".git").exists() {
        return Ok(ResolvedWorkspace {
            cwd,
            base_commit,
            work_branch,
        });
    }
    if cwd.exists() {
        let empty = std::fs::read_dir(&cwd)
            .map_err(|error| format!("无法读取工作目录 {}: {error}", cwd.display()))?
            .next()
            .is_none();
        if !empty {
            return Err(format!("工作目录 {} 已存在且不是 git worktree", cwd.display()));
        }
    }
    if let Some(parent) = cwd.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("无法创建工作目录父级 {}: {error}", parent.display()))?;
    }
    let cwd_text = cwd.to_string_lossy().into_owned();
    let branch_exists = git_open(
        git,
        &[
            "-C".to_string(),
            bare_text.clone(),
            "show-ref".to_string(),
            "--verify".to_string(),
            "--quiet".to_string(),
            format!("refs/heads/{work_branch}"),
        ],
        token,
    )
    .is_ok();
    let add_args = if branch_exists {
        vec![
            "-C".to_string(),
            bare_text,
            "worktree".to_string(),
            "add".to_string(),
            cwd_text,
            work_branch.clone(),
        ]
    } else {
        vec![
            "-C".to_string(),
            bare_text,
            "worktree".to_string(),
            "add".to_string(),
            "-b".to_string(),
            work_branch.clone(),
            cwd_text,
            base_commit.clone(),
        ]
    };
    git_open(git, &add_args, token)?;
    Ok(ResolvedWorkspace {
        cwd,
        base_commit,
        work_branch,
    })
}

/// Prepares the fixed working directory for a session, creating a worktree
/// for Git projects and a plain directory otherwise.
pub(crate) fn prepare_workspace(
    request: &SessionCommand,
    config: &Config,
    git: &dyn GitExec,
) -> Result<ResolvedWorkspace, String> {
    if !request.fd_git_url.trim().is_empty() {
        return ensure_git_worktree(request, config, git);
    }
    let cwd = resolve_work_dir(request, config);
    ensure_plain_dir(&cwd)?;
    Ok(ResolvedWorkspace {
        cwd,
        base_commit: String::new(),
        work_branch: String::new(),
    })
}

/// Syncs the session worktree with the base branch without ever forcing or
/// auto-stashing. A dirty worktree is refused; a rebase conflict is aborted
/// so the user's branch is left exactly where it was.
pub(crate) fn sync_branch(payload: &GitCommandPayload, git: &dyn GitExec) -> Result<String, String> {
    let token = payload.fd_git_token.trim();
    let work_dir = payload.fd_work_dir.trim();
    if work_dir.is_empty() {
        return Err("会话没有工作目录，无法同步主分支".to_string());
    }
    let dir = PathBuf::from(work_dir);
    if !dir.is_dir() {
        return Err(format!("工作目录 {work_dir} 不存在"));
    }
    let dir_text = dir.to_string_lossy().into_owned();
    let status = git_open(
        git,
        &["-C".to_string(), dir_text.clone(), "status".to_string(), "--porcelain".to_string()],
        token,
    )?;
    if !status.trim().is_empty() {
        let preview: Vec<&str> = status.lines().take(10).collect();
        return Err(format!(
            "工作区存在未提交改动，请先提交或清理后再同步主分支：\n{}",
            preview.join("\n")
        ));
    }
    let base_branch = if payload.fd_base_branch.trim().is_empty() {
        "main".to_string()
    } else {
        payload.fd_base_branch.trim().to_string()
    };
    let auth = git_auth_args(token);
    let mut fetch = vec!["-C".to_string(), dir_text.clone()];
    fetch.extend(auth);
    fetch.extend([
        "fetch".to_string(),
        "origin".to_string(),
        format!("+refs/heads/{base_branch}:refs/remotes/origin/{base_branch}"),
    ]);
    git_open(git, &fetch, token)?;
    let old_head = git_open(
        git,
        &["-C".to_string(), dir_text.clone(), "rev-parse".to_string(), "HEAD".to_string()],
        token,
    )?;
    let rebase = git_open(
        git,
        &[
            "-C".to_string(),
            dir_text.clone(),
            "-c".to_string(),
            "rebase.autoStash=false".to_string(),
            "rebase".to_string(),
            format!("origin/{base_branch}"),
        ],
        token,
    );
    if let Err(error) = rebase {
        let files = git_open(
            git,
            &[
                "-C".to_string(),
                dir_text.clone(),
                "diff".to_string(),
                "--name-only".to_string(),
                "--diff-filter=U".to_string(),
            ],
            token,
        )
        .unwrap_or_default();
        let abort = git_open(
            git,
            &["-C".to_string(), dir_text.clone(), "rebase".to_string(), "--abort".to_string()],
            token,
        );
        let abort_note = match abort {
            Ok(_) => "已中止并恢复原分支".to_string(),
            Err(abort_error) => format!("中止变基失败：{abort_error}"),
        };
        return Err(format!(
            "同步主分支 rebase 冲突（{abort_note}）：\n冲突文件：{}\n{error}",
            if files.trim().is_empty() { "（未知）" } else { files.trim() }
        ));
    }
    let new_head = git_open(
        git,
        &["-C".to_string(), dir_text, "rev-parse".to_string(), "HEAD".to_string()],
        token,
    )?;
    Ok(format!(
        "已同步主分支 origin/{base_branch}：{} -> {}",
        old_head.chars().take(7).collect::<String>(),
        new_head.chars().take(7).collect::<String>()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;

    static TEST_ID: AtomicU64 = AtomicU64::new(1);

    fn temp_root(name: &str) -> PathBuf {
        let id = TEST_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "foundry-ws-{name}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn config(root: &Path) -> Config {
        Config {
            hub: "http://127.0.0.1:1".to_string(),
            name: "devbox".to_string(),
            work_dir: root.to_path_buf(),
            base: root.to_path_buf(),
            token: String::new(),
            resume_session: None,
            resume_bin: None,
            heartbeat_interval: std::time::Duration::from_secs(1),
            tags: Vec::new(),
        }
    }

    fn git_request(session: &str) -> SessionCommand {
        SessionCommand {
            session_id: session.to_string(),
            title: "t".to_string(),
            agent: "opencode".to_string(),
            fd_message: String::new(),
            fd_model: String::new(),
            fd_provider: None,
            fd_skills: Vec::new(),
            fd_mcp_servers: Vec::new(),
            fd_agent_session_id: String::new(),
            fd_work_dir: String::new(),
            fd_bypass: false,
            fd_project_id: "p/1".to_string(),
            fd_git_url: "https://github.com/acme/app.git".to_string(),
            fd_base_branch: "main".to_string(),
            fd_git_token: "super-secret".to_string(),
            fd_git_kind: "github".to_string(),
            fd_project_slug: "Foundry".to_string(),
            fd_work_branch: String::new(),
        }
    }

    struct FakeGit {
        calls: Mutex<Vec<Vec<String>>>,
        envs: Mutex<Vec<Vec<(String, String)>>>,
        sha: String,
        fail_on: Option<String>,
    }

    impl FakeGit {
        fn new(sha: &str) -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                envs: Mutex::new(Vec::new()),
                sha: sha.to_string(),
                fail_on: None,
            }
        }
    }

    impl GitExec for FakeGit {
        fn run(&self, args: &[String], envs: &[(String, String)]) -> Result<String, String> {
            self.calls.lock().unwrap().push(args.to_vec());
            self.envs.lock().unwrap().push(envs.to_vec());
            if let Some(needle) = &self.fail_on {
                if args.iter().any(|arg| arg.contains(needle)) {
                    return Err(format!(
                        "fatal: could not read from https://user:super-secret@example.invalid"
                    ));
                }
            }
            if args.iter().any(|arg| arg == "rev-parse") {
                return Ok(self.sha.clone());
            }
            if args.iter().any(|arg| arg == "show-ref") {
                return Err("branch not found".to_string());
            }
            Ok(String::new())
        }
    }

    #[test]
    fn resolve_work_dir_cleans_components_and_respects_explicit_dirs() {
        let root = temp_root("resolve");
        let cfg = config(&root);
        let mut request = git_request("../evil");
        request.fd_project_id = String::new();
        request.fd_git_url = String::new();
        let plain = resolve_work_dir(&request, &cfg);
        assert!(plain.starts_with(root.join("default")));
        assert!(!plain.to_string_lossy().contains(".."));
        request.fd_project_id = "p/1".to_string();
        let project = resolve_work_dir(&request, &cfg);
        assert!(project.starts_with(root.join("projects").join("p_1")));
        request.fd_git_url = "https://example.invalid/a/b.git".to_string();
        let worktree = resolve_work_dir(&request, &cfg);
        assert!(worktree.starts_with(root.join("worktrees").join("p_1")));
        request.fd_work_dir = "/tmp/explicit-dir".to_string();
        assert_eq!(resolve_work_dir(&request, &cfg), PathBuf::from("/tmp/explicit-dir"));
    }

    #[test]
    fn auth_args_and_redaction_keep_tokens_out_of_urls_and_errors() {
        assert!(git_auth_args(" ").is_empty());
        assert_eq!(
            git_auth_args("tok"),
            vec![
                "-c".to_string(),
                "http.extraHeader=Authorization: Bearer tok".to_string()
            ]
        );
        assert_eq!(
            redact("bad tok and tok2", &["tok", "", "tok2"]),
            "bad *** and ***"
        );
    }

    #[test]
    fn git_worktree_uses_clean_url_header_auth_and_locked_commit() {
        let root = temp_root("gitfake");
        let cfg = config(&root);
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let git = FakeGit::new(sha);
        let resolved = prepare_workspace(&git_request("abcdefgh12345678"), &cfg, &git).unwrap();
        assert_eq!(resolved.base_commit, sha);
        assert_eq!(resolved.work_branch, "fd/Foundry/abcdefgh");
        assert!(resolved
            .cwd
            .ends_with(Path::new("worktrees").join("p_1").join("abcdefgh12345678")));
        let calls = git.calls.lock().unwrap();
        let clone = &calls[0];
        assert_eq!(clone[0], "-c");
        assert!(clone[1].contains("Authorization: Bearer super-secret"));
        assert!(clone.iter().any(|arg| arg == "clone"));
        assert!(clone.iter().any(|arg| arg == "https://github.com/acme/app.git"));
        assert!(!clone.iter().any(|arg| arg.contains("super-secret") && !arg.contains("extraHeader")));
        let fetch = calls.iter().find(|args| args.iter().any(|a| a == "fetch")).unwrap();
        assert!(fetch.iter().any(|arg| arg == "+refs/heads/*:refs/remotes/origin/*"));
        let add = calls
            .iter()
            .find(|args| args.iter().any(|arg| arg == "worktree"))
            .unwrap();
        assert!(add.iter().any(|arg| arg == "-b"));
        assert!(add.iter().any(|arg| arg == "fd/Foundry/abcdefgh"));
        assert!(add.iter().any(|arg| arg == sha));
        assert!(git
            .envs
            .lock()
            .unwrap()
            .iter()
            .all(|env| env.iter().any(|(k, v)| k == "GIT_TERMINAL_PROMPT" && v == "0")));
    }

    #[test]
    fn existing_worktree_is_reused_without_another_worktree_add() {
        let root = temp_root("reuse");
        let cfg = config(&root);
        let request = git_request("abcdefgh12345678");
        let cwd = resolve_work_dir(&request, &cfg);
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::create_dir_all(cwd.join(".git")).unwrap();
        let git = FakeGit::new("0123456789abcdef0123456789abcdef01234567");
        let resolved = prepare_workspace(&request, &cfg, &git).unwrap();
        assert_eq!(resolved.cwd, cwd);
        let calls = git.calls.lock().unwrap();
        assert!(!calls.iter().any(|args| args.iter().any(|arg| arg == "worktree")));
    }

    #[test]
    fn git_errors_are_redacted() {
        let root = temp_root("redact");
        let cfg = config(&root);
        let mut git = FakeGit::new("0123456789abcdef0123456789abcdef01234567");
        git.fail_on = Some("clone".to_string());
        let error = prepare_workspace(&git_request("abcdefgh12345678"), &cfg, &git).unwrap_err();
        assert!(!error.contains("super-secret"));
        assert!(error.contains("***"));
    }

    #[test]
    fn real_git_worktrees_are_isolated_per_session() {
        let root = temp_root("real");
        let origin = root.join("origin.git");
        let seed = root.join("seed");
        let run = |args: &[&str], cwd: &Path| -> String {
            let output = Command::new("git")
                .args(args)
                .current_dir(cwd)
                .env("GIT_TERMINAL_PROMPT", "0")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        };
        std::fs::create_dir_all(&seed).unwrap();
        run(&["init", "--bare", origin.to_str().unwrap()], &root);
        run(&["init", "-b", "main"], &seed);
        run(&["config", "user.email", "test@example.invalid"], &seed);
        run(&["config", "user.name", "Test"], &seed);
        std::fs::write(seed.join("a.txt"), "one").unwrap();
        run(&["add", "."], &seed);
        run(&["commit", "-m", "one"], &seed);
        run(&["remote", "add", "origin", origin.to_str().unwrap()], &seed);
        run(&["push", "origin", "main"], &seed);

        let cfg = Config { work_dir: root.join("work"), base: root.clone(), ..config(&root) };
        let git = ProcessGitExec;
        let mut first = git_request("sess1111aaaa");
        first.fd_git_url = origin.to_string_lossy().into_owned();
        first.fd_git_token = String::new();
        let mut second = git_request("sess2222bbbb");
        second.fd_git_url = origin.to_string_lossy().into_owned();
        second.fd_git_token = String::new();
        let one = prepare_workspace(&first, &cfg, &git).unwrap();
        let two = prepare_workspace(&second, &cfg, &git).unwrap();
        assert_eq!(one.base_commit, two.base_commit);
        assert_ne!(one.cwd, two.cwd);
        std::fs::write(one.cwd.join("b.txt"), "two").unwrap();
        run(&["config", "user.email", "test@example.invalid"], &one.cwd);
        run(&["config", "user.name", "Test"], &one.cwd);
        run(&["add", "."], &one.cwd);
        run(&["commit", "-m", "two"], &one.cwd);
        let one_head = run(&["rev-parse", "HEAD"], &one.cwd);
        let two_head = run(&["rev-parse", "HEAD"], &two.cwd);
        assert_ne!(one_head, two_head);
        assert_eq!(two_head, two.base_commit);
        // A resumed session reuses the same worktree.
        let again = prepare_workspace(&first, &cfg, &git).unwrap();
        assert_eq!(again.cwd, one.cwd);
    }

    struct SyncFake {
        calls: Mutex<Vec<Vec<String>>>,
        status: String,
        conflict: bool,
    }

    impl GitExec for SyncFake {
        fn run(&self, args: &[String], _envs: &[(String, String)]) -> Result<String, String> {
            self.calls.lock().unwrap().push(args.to_vec());
            if args.iter().any(|arg| arg == "status") {
                return Ok(self.status.clone());
            }
            if args.iter().any(|arg| arg == "--diff-filter=U") {
                return Ok("src/main.rs".to_string());
            }
            if args.iter().any(|arg| arg == "rebase") && args.iter().any(|arg| arg == "--abort") {
                return Ok(String::new());
            }
            if args.iter().any(|arg| arg == "rebase") {
                if self.conflict {
                    return Err("CONFLICT (content): Merge conflict in src/main.rs".to_string());
                }
                return Ok(String::new());
            }
            if args.iter().any(|arg| arg == "rev-parse") {
                let is_new = self
                    .calls
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|call| call.iter().any(|arg| arg == "rev-parse"))
                    .count()
                    > 1;
                return Ok(if is_new {
                    "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string()
                } else {
                    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string()
                });
            }
            Ok(String::new())
        }
    }

    fn sync_payload() -> GitCommandPayload {
        GitCommandPayload {
            session_id: "s1".to_string(),
            title: "t".to_string(),
            fd_work_dir: "/tmp/whatever".to_string(),
            fd_base_branch: "main".to_string(),
            fd_work_branch: "fd/proj/abcd".to_string(),
            fd_base_commit: String::new(),
            fd_git_url: "https://example.invalid/a/b.git".to_string(),
            fd_git_token: "tok".to_string(),
            fd_git_kind: "github".to_string(),
            fd_merge_strategy: String::new(),
            fd_force_cleanup: false,
            fd_repo_key: String::new(),
        }
    }

    #[test]
    fn sync_branch_refuses_a_dirty_worktree_before_any_fetch() {
        let root = temp_root("sync-dirty");
        let git = SyncFake {
            calls: Mutex::new(Vec::new()),
            status: " M src/main.rs".to_string(),
            conflict: false,
        };
        let mut payload = sync_payload();
        payload.fd_work_dir = root.to_string_lossy().into_owned();
        let error = sync_branch(&payload, &git).unwrap_err();
        assert!(error.contains("未提交改动"));
        assert!(error.contains("src/main.rs"));
        let calls = git.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].iter().any(|arg| arg == "status"));
    }

    #[test]
    fn sync_branch_fetches_then_rebases() {
        let root = temp_root("sync-ok");
        let git = SyncFake {
            calls: Mutex::new(Vec::new()),
            status: String::new(),
            conflict: false,
        };
        let mut payload = sync_payload();
        payload.fd_work_dir = root.to_string_lossy().into_owned();
        let detail = sync_branch(&payload, &git).unwrap();
        assert!(detail.contains("origin/main"));
        assert!(detail.contains("aaaaaaa"));
        assert!(detail.contains("bbbbbbb"));
        let calls = git.calls.lock().unwrap();
        let fetch = calls.iter().position(|args| args.iter().any(|a| a == "fetch")).unwrap();
        let rebase = calls.iter().position(|args| args.iter().any(|a| a == "rebase")).unwrap();
        assert!(fetch < rebase);
        let fetch_args = &calls[fetch];
        assert!(fetch_args.iter().any(|a| a.contains("Authorization: Bearer tok")));
        assert!(fetch_args
            .iter()
            .any(|a| a == "+refs/heads/main:refs/remotes/origin/main"));
    }

    #[test]
    fn sync_branch_aborts_rebase_on_conflict() {
        let root = temp_root("sync-conflict");
        let git = SyncFake {
            calls: Mutex::new(Vec::new()),
            status: String::new(),
            conflict: true,
        };
        let mut payload = sync_payload();
        payload.fd_work_dir = root.to_string_lossy().into_owned();
        let error = sync_branch(&payload, &git).unwrap_err();
        assert!(error.contains("冲突"));
        assert!(error.contains("src/main.rs"));
        let calls = git.calls.lock().unwrap();
        assert!(calls.iter().any(|args| {
            args.iter().any(|a| a == "rebase") && args.iter().any(|a| a == "--abort")
        }));
    }


    #[test]
    fn real_git_sync_rebases_clean_worktree_and_aborts_conflict() {
        let root = temp_root("realsync");
        let origin = root.join("origin.git");
        let seed = root.join("seed");
        let run = |args: &[&str], cwd: &Path| -> String {
            let output = Command::new("git")
                .args(args)
                .current_dir(cwd)
                .env("GIT_TERMINAL_PROMPT", "0")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        };
        std::fs::create_dir_all(&seed).unwrap();
        run(&["init", "--bare", origin.to_str().unwrap()], &root);
        run(&["init", "-b", "main"], &seed);
        run(&["config", "user.email", "test@example.invalid"], &seed);
        run(&["config", "user.name", "Test"], &seed);
        std::fs::write(seed.join("a.txt"), "one\n").unwrap();
        run(&["add", "."], &seed);
        run(&["commit", "-m", "one"], &seed);
        run(&["remote", "add", "origin", origin.to_str().unwrap()], &seed);
        run(&["push", "origin", "main"], &seed);

        let cfg = Config {
            work_dir: root.join("work"),
            base: root.clone(),
            ..config(&root)
        };
        let git = ProcessGitExec;
        let mut request = git_request("syncsess1");
        request.fd_git_url = origin.to_string_lossy().into_owned();
        request.fd_git_token = String::new();
        let prepared = prepare_workspace(&request, &cfg, &git).unwrap();

        // origin advances; a clean worktree fast-forwards onto the new base.
        std::fs::write(seed.join("a.txt"), "two\n").unwrap();
        run(&["add", "."], &seed);
        run(&["commit", "-m", "two"], &seed);
        run(&["push", "origin", "main"], &seed);
        let remote_head = run(&["rev-parse", "HEAD"], &seed);
        let mut payload = sync_payload();
        payload.fd_work_dir = prepared.cwd.to_string_lossy().into_owned();
        payload.fd_git_token = String::new();
        let detail = sync_branch(&payload, &git).unwrap();
        assert!(detail.contains("已同步主分支"));
        assert_eq!(run(&["rev-parse", "HEAD"], &prepared.cwd), remote_head);

        // Conflicting local commit: rebase aborts and HEAD stays put.
        std::fs::write(prepared.cwd.join("a.txt"), "local\n").unwrap();
        run(&["config", "user.email", "test@example.invalid"], &prepared.cwd);
        run(&["config", "user.name", "Test"], &prepared.cwd);
        run(&["add", "."], &prepared.cwd);
        run(&["commit", "-m", "local"], &prepared.cwd);
        let local_head = run(&["rev-parse", "HEAD"], &prepared.cwd);
        std::fs::write(seed.join("a.txt"), "remote\n").unwrap();
        run(&["add", "."], &seed);
        run(&["commit", "-m", "remote"], &seed);
        run(&["push", "origin", "main"], &seed);
        let error = sync_branch(&payload, &git).unwrap_err();
        assert!(error.contains("冲突"));
        assert!(error.contains("a.txt"));
        assert_eq!(run(&["rev-parse", "HEAD"], &prepared.cwd), local_head);
        assert!(run(&["status", "--porcelain"], &prepared.cwd).is_empty());
    }

}
