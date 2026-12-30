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
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Upper bound for a single local git invocation. A slow or unreachable remote
/// must not hang the node indefinitely.
const GIT_TIMEOUT: Duration = Duration::from_secs(30);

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
        run_git_process("git", args, envs)
    }
}

fn run_git_process(
    program: &str,
    args: &[String],
    envs: &[(String, String)],
) -> Result<String, String> {
    run_git_process_with_timeout(program, args, envs, GIT_TIMEOUT)
}

fn run_git_process_with_timeout(
    program: &str,
    args: &[String],
    envs: &[(String, String)],
    timeout: Duration,
) -> Result<String, String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in envs {
        command.env(key, value);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("无法执行 {program}: {error}"))?;
    let stdout = child.stdout.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buffer = Vec::new();
            pipe.read_to_end(&mut buffer).ok();
            buffer
        })
    });
    let stderr = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buffer = Vec::new();
            pipe.read_to_end(&mut buffer).ok();
            buffer
        })
    });
    let status = wait_for_child(program, args, timeout, &mut child)?;
    let stdout = stdout
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    let stderr = stderr
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr);
        let stdout = String::from_utf8_lossy(&stdout);
        return Err(format!(
            "{program} {} 失败: {}{}",
            args.join(" "),
            stderr.trim(),
            stdout.trim()
        ));
    }
    Ok(String::from_utf8_lossy(&stdout).trim().to_string())
}

fn wait_for_child(
    program: &str,
    args: &[String],
    timeout: Duration,
    child: &mut std::process::Child,
) -> Result<std::process::ExitStatus, String> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    #[rustfmt::skip]
                    let kill_error = child.kill().err().map_or_else(String::new, |error| format!("；结束进程失败: {error}"));
                    #[rustfmt::skip]
                    let wait_error = child.wait().err().map_or_else(String::new, |error| format!("；回收进程失败: {error}"));
                    return Err(format!(
                        "{program} {} 超时（{} 秒）{kill_error}{wait_error}",
                        args.join(" "),
                        timeout.as_secs()
                    ));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => return Err(format!("无法等待 {program}: {error}")),
        }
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

fn canonicalize_existing(path: &Path, label: &str) -> Result<PathBuf, String> {
    std::fs::canonicalize(path)
        .map_err(|error| format!("无法解析{label} {}: {error}", path.display()))
}

/// Ensures a directory is a real descendant of the node work root: no `..`
/// escapes, not the root itself, and no symlink pointing outside the root.
/// For a directory that does not exist yet, the nearest existing ancestor is
/// canonicalized so a symlinked parent cannot redirect creation outside root.
fn ensure_work_dir_within_root(dir: &Path, work_dir_root: &Path) -> Result<(), String> {
    let reject = || {
        format!(
            "工作目录 {} 不在节点工作根目录 {} 下，拒绝使用",
            dir.display(),
            work_dir_root.display()
        )
    };
    if dir
        .components()
        .any(|component| matches!(component, Component::ParentDir | Component::CurDir))
    {
        return Err(reject());
    }
    let relative = dir.strip_prefix(work_dir_root).map_err(|_| reject())?;
    if relative.components().next().is_none() {
        return Err(reject());
    }
    let canonical_root = canonicalize_existing(work_dir_root, "节点工作根目录")?;
    let existing = dir
        .ancestors()
        .find(|candidate| candidate.exists())
        .unwrap_or(work_dir_root);
    let canonical_existing = canonicalize_existing(existing, "工作目录")?;
    let canonical_relative = canonical_existing
        .strip_prefix(&canonical_root)
        .map_err(|_| reject())?;
    if dir.exists() && canonical_relative.components().next().is_none() {
        return Err(reject());
    }
    Ok(())
}

/// Resolves the session working directory without touching the filesystem.
/// An explicit work directory from Hub wins so resumes never move, but it must
/// stay inside the node work root.
pub(crate) fn resolve_work_dir(
    request: &SessionCommand,
    config: &Config,
) -> Result<PathBuf, String> {
    let explicit = request.fd_work_dir.trim();
    if !explicit.is_empty() {
        let requested = PathBuf::from(explicit);
        let dir = if requested.is_absolute() {
            requested
        } else {
            config.work_dir.join(requested)
        };
        ensure_work_dir_within_root(&dir, &config.work_dir)?;
        return Ok(dir);
    }
    let session = sanitize_component(&request.session_id, "session");
    let project = sanitize_component(request.fd_project_id.trim(), "proj");
    let dir = if request.fd_project_id.trim().is_empty() {
        config.work_dir.join("default").join(session)
    } else if request.fd_git_url.trim().is_empty() {
        config.work_dir.join("projects").join(project).join(session)
    } else {
        config
            .work_dir
            .join("worktrees")
            .join(project)
            .join(session)
    };
    Ok(dir)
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

fn git_open(git: &dyn GitExec, args: &[String], token: &str) -> Result<String, String> {
    git.run(
        args,
        &[("GIT_TERMINAL_PROMPT".to_string(), "0".to_string())],
    )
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
    let cwd = resolve_work_dir(request, config)?;
    let cwd_text = cwd.to_string_lossy().into_owned();
    // A worktree that already exists on this node is usable even when the
    // remote is slow or unreachable: never let a fetch block resuming a
    // session that has its files locally.
    if cwd.join(".git").exists() {
        let work_branch = git_open(
            git,
            &[
                "-C".to_string(),
                cwd_text.clone(),
                "rev-parse".to_string(),
                "--abbrev-ref".to_string(),
                "HEAD".to_string(),
            ],
            token,
        )
        .unwrap_or_else(|_| request.fd_work_branch.trim().to_string());
        let base_commit = git_open(
            git,
            &[
                "-C".to_string(),
                cwd_text.clone(),
                "rev-parse".to_string(),
                "HEAD".to_string(),
            ],
            token,
        )
        .unwrap_or_default();
        return Ok(ResolvedWorkspace {
            cwd,
            base_commit,
            work_branch,
        });
    }
    let bare_parent = config.work_dir.join("repos");
    let bare = bare_parent.join(format!("{}.git", repo_key(&project_slug, clean_url)));
    let auth = git_auth_args(token);
    if !bare.exists() {
        std::fs::create_dir_all(&bare_parent)
            .map_err(|error| format!("无法创建仓库缓存目录 {}: {error}", bare_parent.display()))?;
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
    if cwd.exists() {
        let empty = std::fs::read_dir(&cwd)
            .map_err(|error| format!("无法读取工作目录 {}: {error}", cwd.display()))?
            .next()
            .is_none();
        if !empty {
            return Err(format!(
                "工作目录 {} 已存在且不是 git worktree",
                cwd.display()
            ));
        }
    }
    let cwd_parent = cwd.parent().unwrap_or(&cwd);
    std::fs::create_dir_all(cwd_parent)
        .map_err(|error| format!("无法创建工作目录父级 {}: {error}", cwd_parent.display()))?;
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
    let cwd = resolve_work_dir(request, config)?;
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
pub(crate) fn sync_branch(
    payload: &GitCommandPayload,
    git: &dyn GitExec,
) -> Result<String, String> {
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
        &[
            "-C".to_string(),
            dir_text.clone(),
            "status".to_string(),
            "--porcelain".to_string(),
        ],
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
        &[
            "-C".to_string(),
            dir_text.clone(),
            "rev-parse".to_string(),
            "HEAD".to_string(),
        ],
        token,
    )?;
    let rebase = git_open(
        git,
        &[
            "-C".to_string(),
            dir_text.clone(),
            "-c".to_string(),
            "rebase.autoStash=false".to_string(),
            "-c".to_string(),
            "user.name=Foundry".to_string(),
            "-c".to_string(),
            "user.email=foundry@localhost".to_string(),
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
            &[
                "-C".to_string(),
                dir_text.clone(),
                "rebase".to_string(),
                "--abort".to_string(),
            ],
            token,
        );
        let abort_note = match abort {
            Ok(_) => "已中止并恢复原分支".to_string(),
            Err(abort_error) => format!("中止变基失败：{abort_error}"),
        };
        return Err(format!(
            "同步主分支 rebase 冲突（{abort_note}）：\n冲突文件：{}\n{error}",
            if files.trim().is_empty() {
                "（未知）"
            } else {
                files.trim()
            }
        ));
    }
    let new_head = git_open(
        git,
        &[
            "-C".to_string(),
            dir_text,
            "rev-parse".to_string(),
            "HEAD".to_string(),
        ],
        token,
    )?;
    Ok(format!(
        "已同步主分支 origin/{base_branch}：{} -> {}",
        old_head.chars().take(7).collect::<String>(),
        new_head.chars().take(7).collect::<String>()
    ))
}

fn require_clean_worktree(dir: &Path, git: &dyn GitExec, token: &str) -> Result<(), String> {
    let dir_text = dir.to_string_lossy().into_owned();
    let status = git_open(
        git,
        &[
            "-C".to_string(),
            dir_text,
            "status".to_string(),
            "--porcelain".to_string(),
        ],
        token,
    )?;
    if !status.trim().is_empty() {
        let preview: Vec<&str> = status.lines().take(10).collect();
        return Err(format!(
            "工作区存在未提交改动，请先提交后再继续：\n{}",
            preview.join("\n")
        ));
    }
    Ok(())
}

/// Pushes the session branch without forcing so an out-of-date remote branch
/// is reported instead of overwritten.
pub(crate) fn push_branch(
    payload: &GitCommandPayload,
    git: &dyn GitExec,
) -> Result<String, String> {
    let token = payload.fd_git_token.trim();
    let work_dir = payload.fd_work_dir.trim();
    if work_dir.is_empty() {
        return Err("会话没有工作目录，无法推送分支".to_string());
    }
    let dir = PathBuf::from(work_dir);
    if !dir.is_dir() {
        return Err(format!("工作目录 {work_dir} 不存在"));
    }
    let branch = payload.fd_work_branch.trim();
    if branch.is_empty() {
        return Err("会话没有工作分支，无法推送".to_string());
    }
    require_clean_worktree(&dir, git, token)?;
    let mut args = vec!["-C".to_string(), dir.to_string_lossy().into_owned()];
    args.extend(git_auth_args(token));
    args.extend([
        "push".to_string(),
        "origin".to_string(),
        format!("{branch}:{branch}"),
    ]);
    git_open(git, &args, token)?;
    Ok(format!("已推送分支 {branch}"))
}

fn resolve_bare(work_dir: &Path, git: &dyn GitExec, token: &str) -> Result<PathBuf, String> {
    let raw = git_open(
        git,
        &[
            "-C".to_string(),
            work_dir.to_string_lossy().into_owned(),
            "rev-parse".to_string(),
            "--git-common-dir".to_string(),
        ],
        token,
    )?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("无法解析仓库的 bare 缓存目录".to_string());
    }
    let path = PathBuf::from(trimmed);
    if path.is_absolute() {
        Ok(path)
    } else {
        Ok(work_dir.join(path))
    }
}

fn remove_temp_worktree(
    bare: &Path,
    tmp: &Path,
    git: &dyn GitExec,
    token: &str,
) -> Result<(), String> {
    let removed = git_open(
        git,
        &[
            "-C".to_string(),
            bare.to_string_lossy().into_owned(),
            "worktree".to_string(),
            "remove".to_string(),
            "--force".to_string(),
            tmp.to_string_lossy().into_owned(),
        ],
        token,
    );
    match removed {
        Ok(_) => Ok(()),
        Err(_) => {
            if tmp.exists() {
                std::fs::remove_dir_all(tmp)
                    .map_err(|error| format!("无法清理临时目录 {}: {error}", tmp.display()))
            } else {
                Ok(())
            }
        }
    }
}

fn merge_failure_note(result: Result<(), String>, context: &str) -> String {
    match result {
        Ok(_) => String::new(),
        Err(error) => format!("\n{context}：{error}"),
    }
}

/// Merges the session branch into the base branch through a temporary
/// integration worktree and pushes it without forcing. A conflict or a
/// non-fast-forward rejection leaves the remote base branch untouched.
pub(crate) fn local_merge(
    payload: &GitCommandPayload,
    git: &dyn GitExec,
) -> Result<String, String> {
    let token = payload.fd_git_token.trim();
    let work_dir = payload.fd_work_dir.trim();
    if work_dir.is_empty() {
        return Err("会话没有工作目录，无法合入".to_string());
    }
    let dir = PathBuf::from(work_dir);
    if !dir.is_dir() {
        return Err(format!("工作目录 {work_dir} 不存在"));
    }
    let branch = payload.fd_work_branch.trim();
    if branch.is_empty() {
        return Err("会话没有工作分支，无法合入".to_string());
    }
    let base_branch = if payload.fd_base_branch.trim().is_empty() {
        "main".to_string()
    } else {
        payload.fd_base_branch.trim().to_string()
    };
    require_clean_worktree(&dir, git, token)?;
    let bare = resolve_bare(&dir, git, token)?;
    let bare_text = bare.to_string_lossy().into_owned();
    let auth = git_auth_args(token);
    let mut fetch = vec!["-C".to_string(), bare_text.clone()];
    fetch.extend(auth.clone());
    fetch.extend([
        "fetch".to_string(),
        "origin".to_string(),
        format!("+refs/heads/{base_branch}:refs/remotes/origin/{base_branch}"),
    ]);
    git_open(git, &fetch, token)?;
    let tmp = bare
        .parent()
        .ok_or_else(|| "bare 缓存目录缺少父目录，无法创建临时整合目录".to_string())?
        .join(format!(
            "tmp-merge-{}",
            short_session_id(&payload.session_id)
        ));
    if tmp.exists() {
        let cleanup = remove_temp_worktree(&bare, &tmp, git, token);
        if let Err(error) = cleanup {
            return Err(format!("无法清理残留临时目录：{error}"));
        }
    }
    let tmp_text = tmp.to_string_lossy().into_owned();
    git_open(
        git,
        &[
            "-C".to_string(),
            bare_text.clone(),
            "worktree".to_string(),
            "add".to_string(),
            "--detach".to_string(),
            tmp_text.clone(),
            format!("refs/remotes/origin/{base_branch}"),
        ],
        token,
    )?;
    let merged = git_open(
        git,
        &[
            "-C".to_string(),
            tmp_text.clone(),
            "-c".to_string(),
            "user.name=Foundry".to_string(),
            "-c".to_string(),
            "user.email=foundry@localhost".to_string(),
            "merge".to_string(),
            "--no-ff".to_string(),
            format!("refs/heads/{branch}"),
            "-m".to_string(),
            format!("Merge {branch}"),
        ],
        token,
    );
    if let Err(error) = merged {
        let files = git_open(
            git,
            &[
                "-C".to_string(),
                tmp_text.clone(),
                "diff".to_string(),
                "--name-only".to_string(),
                "--diff-filter=U".to_string(),
            ],
            token,
        )
        .unwrap_or_default();
        let abort_note = merge_failure_note(
            git_open(
                git,
                &[
                    "-C".to_string(),
                    tmp_text.clone(),
                    "merge".to_string(),
                    "--abort".to_string(),
                ],
                token,
            )
            .map(|_| ()),
            "中止合并失败",
        );
        let cleanup_note = merge_failure_note(
            remove_temp_worktree(&bare, &tmp, git, token),
            "清理临时目录失败",
        );
        if !files.trim().is_empty() {
            return Err(format!(
                "合入冲突，未改动主分支（未强推）：\n冲突文件：\n{files}{abort_note}{cleanup_note}\n{error}"
            ));
        }
        return Err(format!(
            "合入失败，未改动主分支（未强推）：{error}{abort_note}{cleanup_note}"
        ));
    }
    let mut push = vec!["-C".to_string(), tmp_text.clone()];
    push.extend(auth);
    push.extend([
        "push".to_string(),
        "origin".to_string(),
        format!("HEAD:refs/heads/{base_branch}"),
    ]);
    if let Err(error) = git_open(git, &push, token) {
        let cleanup_note = merge_failure_note(
            remove_temp_worktree(&bare, &tmp, git, token),
            "清理临时目录失败",
        );
        return Err(format!(
            "远端 {base_branch} 分支已更新（非快进拒绝），本次未合入；请点「同步主分支」或「重试合入」重试：{error}{cleanup_note}"
        ));
    }
    let cleanup_note = merge_failure_note(
        remove_temp_worktree(&bare, &tmp, git, token),
        "清理临时目录失败",
    );
    Ok(format!(
        "已本地合并 {branch} 到 {base_branch} 并推送{cleanup_note}"
    ))
}

/// Removes a session worktree after checking it is clean and has no unpushed
/// commits. Anything left behind is reported with a `kept:` prefix so the UI
/// can ask for an explicit force cleanup.
pub(crate) fn cleanup_worktree(
    payload: &GitCommandPayload,
    force: bool,
    work_dir_root: &Path,
    git: &dyn GitExec,
) -> Result<String, String> {
    let token = payload.fd_git_token.trim();
    let work_dir = payload.fd_work_dir.trim();
    if work_dir.is_empty() {
        return Err("会话没有工作目录，无法清理".to_string());
    }
    let dir = PathBuf::from(work_dir);
    ensure_work_dir_within_root(&dir, work_dir_root).map_err(|_| {
        format!(
            "工作目录 {work_dir} 不在节点工作根目录 {} 下，拒绝清理",
            work_dir_root.display()
        )
    })?;
    if !dir.exists() {
        return Ok("removed:工作目录已不存在".to_string());
    }
    if !dir.join(".git").exists() {
        std::fs::remove_dir_all(&dir)
            .map_err(|error| format!("无法删除工作目录 {}: {error}", dir.display()))?;
        return Ok("removed:工作目录已清理".to_string());
    }
    let dir_text = dir.to_string_lossy().into_owned();
    if !force {
        let status = git_open(
            git,
            &[
                "-C".to_string(),
                dir_text.clone(),
                "status".to_string(),
                "--porcelain".to_string(),
            ],
            token,
        )?;
        if !status.trim().is_empty() {
            let count = status.lines().count();
            return Ok(format!(
                "kept:工作区存在未提交改动（{count} 个文件），未删除目录"
            ));
        }
        let branch = payload.fd_work_branch.trim();
        if !branch.is_empty() {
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
                format!("+refs/heads/{branch}:refs/remotes/origin/{branch}"),
            ]);
            let has_unpushed = match git_open(git, &fetch, token) {
                Ok(_) => match git_open(
                    git,
                    &[
                        "-C".to_string(),
                        dir_text.clone(),
                        "rev-list".to_string(),
                        "--count".to_string(),
                        format!("refs/remotes/origin/{branch}..HEAD"),
                    ],
                    token,
                ) {
                    Ok(text) => text
                        .trim()
                        .parse::<u64>()
                        .map(|count| count > 0)
                        .unwrap_or(true),
                    Err(_) => true,
                },
                Err(_) => git_open(
                    git,
                    &[
                        "-C".to_string(),
                        dir_text.clone(),
                        "merge-base".to_string(),
                        "--is-ancestor".to_string(),
                        "HEAD".to_string(),
                        format!("refs/remotes/origin/{base_branch}"),
                    ],
                    token,
                )
                .is_err(),
            };
            if has_unpushed {
                return Ok("kept:存在未推送的本地提交，未删除目录".to_string());
            }
        }
    }
    let bare = resolve_bare(&dir, git, token)?;
    let bare_text = bare.to_string_lossy().into_owned();
    let mut remove = vec!["-C".to_string(), bare_text.clone()];
    remove.extend(["worktree".to_string(), "remove".to_string()]);
    if force {
        remove.push("--force".to_string());
    }
    remove.push(dir_text);
    git_open(git, &remove, token)?;
    let branch = payload.fd_work_branch.trim();
    let branch_note = if branch.is_empty() {
        String::new()
    } else {
        match git_open(
            git,
            &[
                "-C".to_string(),
                bare_text,
                "branch".to_string(),
                "-D".to_string(),
                branch.to_string(),
            ],
            token,
        ) {
            Ok(_) => String::new(),
            Err(error) => format!("\n分支 {branch} 删除失败：{error}"),
        }
    };
    Ok(format!("removed:工作目录已清理{branch_note}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Mutex;

    static TEST_ID: AtomicU64 = AtomicU64::new(1);

    fn temp_root(name: &str) -> PathBuf {
        let id = TEST_ID.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("foundry-ws-{name}-{}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn config(root: &Path) -> Config {
        Config {
            hub: "http://127.0.0.1:1".to_string(),
            name: "devbox".to_string(),
            work_dir: root.to_path_buf(),
            bin_path: root.join("fdnode"),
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
            fd_attachments: Vec::new(),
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
                    return Err(
                        "fatal: could not read from https://user:super-secret@example.invalid"
                            .to_string(),
                    );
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
        let plain = resolve_work_dir(&request, &cfg).unwrap();
        assert!(plain.starts_with(root.join("default")));
        assert!(!plain.to_string_lossy().contains(".."));
        request.fd_project_id = "p/1".to_string();
        let project = resolve_work_dir(&request, &cfg).unwrap();
        assert!(project.starts_with(root.join("projects").join("p_1")));
        request.fd_git_url = "https://example.invalid/a/b.git".to_string();
        let worktree = resolve_work_dir(&request, &cfg).unwrap();
        assert!(worktree.starts_with(root.join("worktrees").join("p_1")));
        let inside = root.join("worktrees").join("p_1").join("kept");
        request.fd_work_dir = inside.to_string_lossy().into_owned();
        assert_eq!(resolve_work_dir(&request, &cfg).unwrap(), inside);
        request.fd_work_dir = root.join("../outside").to_string_lossy().into_owned();
        assert!(resolve_work_dir(&request, &cfg).is_err());
        request.fd_work_dir = root.to_string_lossy().into_owned();
        assert!(resolve_work_dir(&request, &cfg).is_err());
        request.fd_work_dir = "/tmp/explicit-dir".to_string();
        assert!(resolve_work_dir(&request, &cfg).is_err());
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
        assert!(clone
            .iter()
            .any(|arg| arg == "https://github.com/acme/app.git"));
        assert!(!clone
            .iter()
            .any(|arg| arg.contains("super-secret") && !arg.contains("extraHeader")));
        let fetch = calls
            .iter()
            .find(|args| args.iter().any(|a| a == "fetch"))
            .unwrap();
        assert!(fetch
            .iter()
            .any(|arg| arg == "+refs/heads/*:refs/remotes/origin/*"));
        let add = calls
            .iter()
            .find(|args| args.iter().any(|arg| arg == "worktree"))
            .unwrap();
        assert!(add.iter().any(|arg| arg == "-b"));
        assert!(add.iter().any(|arg| arg == "fd/Foundry/abcdefgh"));
        assert!(add.iter().any(|arg| arg == sha));
        assert!(git.envs.lock().unwrap().iter().all(|env| env
            .iter()
            .any(|(k, v)| k == "GIT_TERMINAL_PROMPT" && v == "0")));
    }

    #[test]
    fn existing_worktree_is_reused_without_another_worktree_add() {
        let root = temp_root("reuse");
        let cfg = config(&root);
        let mut request = git_request("abcdefgh12345678");
        let cwd = resolve_work_dir(&request, &cfg).unwrap();
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::create_dir_all(cwd.join(".git")).unwrap();
        let git = FakeGit::new("0123456789abcdef0123456789abcdef01234567");
        let resolved = prepare_workspace(&request, &cfg, &git).unwrap();
        assert_eq!(resolved.cwd, cwd);
        let calls = git.calls.lock().unwrap();
        assert!(!calls
            .iter()
            .any(|args| args.iter().any(|arg| arg == "worktree")));
        assert!(!calls
            .iter()
            .any(|args| args.iter().any(|arg| arg == "clone" || arg == "fetch")));
        drop(calls);

        // If the local rev-parse fails, fall back to the branch and commit
        // recorded by the Hub instead of blocking on the remote.
        let mut failing = FakeGit::new("0123456789abcdef0123456789abcdef01234567");
        failing.fail_on = Some("rev-parse".to_string());
        request.fd_work_branch = "fd/custom".to_string();
        let resolved = prepare_workspace(&request, &cfg, &failing).unwrap();
        assert_eq!(resolved.work_branch, "fd/custom");
        assert!(resolved.base_commit.is_empty());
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

        let mut later = FakeGit::new("0123456789abcdef0123456789abcdef01234567");
        later.fail_on = Some("worktree".to_string());
        let error = prepare_workspace(&git_request("abcdefgh87654321"), &cfg, &later).unwrap_err();
        assert!(error.contains("***"));
        assert!(!error.contains("super-secret"));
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
        run(
            &["remote", "add", "origin", origin.to_str().unwrap()],
            &seed,
        );
        run(&["push", "origin", "main"], &seed);

        let cfg = Config {
            work_dir: root.join("work"),
            base: root.clone(),
            ..config(&root)
        };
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
            fd_project_id: String::new(),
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
        let fetch = calls
            .iter()
            .position(|args| args.iter().any(|a| a == "fetch"))
            .unwrap();
        let rebase = calls
            .iter()
            .position(|args| args.iter().any(|a| a == "rebase"))
            .unwrap();
        assert!(fetch < rebase);
        let rebase_args = &calls[rebase];
        assert!(rebase_args.iter().any(|a| a == "user.name=Foundry"));
        assert!(rebase_args
            .iter()
            .any(|a| a == "user.email=foundry@localhost"));
        let fetch_args = &calls[fetch];
        assert!(fetch_args
            .iter()
            .any(|a| a.contains("Authorization: Bearer tok")));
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
        run(
            &["remote", "add", "origin", origin.to_str().unwrap()],
            &seed,
        );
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
        run(
            &["config", "user.email", "test@example.invalid"],
            &prepared.cwd,
        );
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

    fn run_git(args: &[&str], cwd: &Path) -> String {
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
    }

    fn real_origin(root: &Path) -> (PathBuf, PathBuf) {
        let origin = root.join("origin.git");
        let seed = root.join("seed");
        std::fs::create_dir_all(&seed).unwrap();
        run_git(&["init", "--bare", origin.to_str().unwrap()], root);
        run_git(&["init", "-b", "main"], &seed);
        run_git(&["config", "user.email", "test@example.invalid"], &seed);
        run_git(&["config", "user.name", "Test"], &seed);
        std::fs::write(seed.join("a.txt"), "base").unwrap();
        run_git(&["add", "."], &seed);
        run_git(&["commit", "-m", "base"], &seed);
        run_git(
            &["remote", "add", "origin", origin.to_str().unwrap()],
            &seed,
        );
        run_git(&["push", "origin", "main"], &seed);
        (origin, seed)
    }

    fn commit_file(dir: &Path, name: &str, content: &str, message: &str) {
        std::fs::write(dir.join(name), content).unwrap();
        run_git(&["config", "user.email", "test@example.invalid"], dir);
        run_git(&["config", "user.name", "Test"], dir);
        run_git(&["add", "."], dir);
        run_git(&["commit", "-m", message], dir);
    }

    fn real_session(
        root: &Path,
        origin: &Path,
        session: &str,
    ) -> (Config, ResolvedWorkspace, GitCommandPayload) {
        let cfg = Config {
            work_dir: root.join("work"),
            base: root.to_path_buf(),
            ..config(root)
        };
        let mut request = git_request(session);
        request.fd_git_url = origin.to_string_lossy().into_owned();
        request.fd_git_token = String::new();
        let ws = prepare_workspace(&request, &cfg, &ProcessGitExec).unwrap();
        let payload = GitCommandPayload {
            session_id: session.to_string(),
            title: "t".to_string(),
            fd_project_id: "p/1".to_string(),
            fd_work_dir: ws.cwd.to_string_lossy().into_owned(),
            fd_base_branch: "main".to_string(),
            fd_work_branch: ws.work_branch.clone(),
            fd_base_commit: ws.base_commit.clone(),
            fd_git_url: origin.to_string_lossy().into_owned(),
            fd_git_token: String::new(),
            fd_git_kind: "github".to_string(),
            fd_merge_strategy: "local_merge".to_string(),
            fd_force_cleanup: false,
            fd_repo_key: String::new(),
        };
        (cfg, ws, payload)
    }

    struct FnGit<F> {
        f: F,
        calls: Mutex<Vec<Vec<String>>>,
    }

    impl<F> GitExec for FnGit<F>
    where
        F: Fn(&[String]) -> Result<String, String> + Send + Sync,
    {
        fn run(&self, args: &[String], _envs: &[(String, String)]) -> Result<String, String> {
            self.calls.lock().unwrap().push(args.to_vec());
            (self.f)(args)
        }
    }

    fn has(args: &[String], needle: &str) -> bool {
        args.iter().any(|arg| arg == needle)
    }

    #[test]
    fn real_git_push_branch_reports_dirty_and_pushes() {
        let root = temp_root("push");
        let (origin, _seed) = real_origin(&root);
        let (_cfg, ws, payload) = real_session(&root, &origin, "push1111");
        commit_file(&ws.cwd, "s.txt", "from session", "session change");
        let detail = push_branch(&payload, &ProcessGitExec).unwrap();
        assert!(detail.contains("已推送分支"));
        let ref_output = run_git(
            &["show-ref", &format!("refs/heads/{}", ws.work_branch)],
            &origin,
        );
        assert!(!ref_output.is_empty());
        std::fs::write(ws.cwd.join("dirty.txt"), "dirty").unwrap();
        let error = push_branch(&payload, &ProcessGitExec).unwrap_err();
        assert!(error.contains("未提交改动"));
    }

    #[test]
    fn real_git_local_merge_succeeds_and_rejects_conflicts() {
        let root = temp_root("merge-ok");
        let (origin, _seed) = real_origin(&root);
        let (cfg, ws, payload) = real_session(&root, &origin, "merge111");
        commit_file(&ws.cwd, "s.txt", "from session", "session change");
        let detail = local_merge(&payload, &ProcessGitExec).unwrap();
        assert!(detail.contains("已本地合并"));
        assert_eq!(run_git(&["show", "main:s.txt"], &origin), "from session");
        let leftovers = std::fs::read_dir(cfg.work_dir.join("repos"))
            .unwrap()
            .filter_map(|entry| entry.ok())
            .any(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("tmp-merge-")
            });
        assert!(!leftovers);

        let root = temp_root("merge-conflict");
        let (origin, seed) = real_origin(&root);
        let (_cfg, ws, payload) = real_session(&root, &origin, "merge222");
        commit_file(&ws.cwd, "a.txt", "ours", "ours");
        commit_file(&seed, "a.txt", "theirs", "theirs");
        run_git(&["push", "origin", "main"], &seed);
        let error = local_merge(&payload, &ProcessGitExec).unwrap_err();
        assert!(error.contains("合入冲突"));
        assert!(error.contains("a.txt"));
        assert_eq!(run_git(&["show", "main:a.txt"], &origin), "theirs");
    }

    #[test]
    fn real_git_local_merge_never_forces_over_a_rejected_push() {
        let root = temp_root("merge-reject");
        let (origin, _seed) = real_origin(&root);
        let (cfg, ws, payload) = real_session(&root, &origin, "merge333");
        commit_file(&ws.cwd, "s.txt", "from session", "session change");
        let before = run_git(&["rev-parse", "main"], &origin);
        let hook = origin.join("hooks/pre-receive");
        std::fs::write(&hook, "#!/bin/sh\necho 'non-fast-forward' >&2\nexit 1\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let error = local_merge(&payload, &ProcessGitExec).unwrap_err();
        assert!(error.contains("已更新"));
        assert_eq!(run_git(&["rev-parse", "main"], &origin), before);
        let leftovers = std::fs::read_dir(cfg.work_dir.join("repos"))
            .unwrap()
            .filter_map(|entry| entry.ok())
            .any(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("tmp-merge-")
            });
        assert!(!leftovers);
    }

    #[test]
    fn real_git_cleanup_worktree_covers_clean_dirty_unpushed_force_and_boundary() {
        let root = temp_root("cleanup");
        let (origin, _seed) = real_origin(&root);
        let (cfg, ws, payload) = real_session(&root, &origin, "clean111");
        commit_file(&ws.cwd, "s.txt", "x", "session");
        push_branch(&payload, &ProcessGitExec).unwrap();
        let removed = cleanup_worktree(&payload, false, &cfg.work_dir, &ProcessGitExec).unwrap();
        assert!(removed.starts_with("removed:"));
        assert!(!ws.cwd.exists());

        let (_cfg2, ws2, payload2) = real_session(&root, &origin, "clean222");
        let removed = cleanup_worktree(&payload2, false, &cfg.work_dir, &ProcessGitExec).unwrap();
        assert!(removed.starts_with("removed:"));
        assert!(!ws2.cwd.exists());

        let (_cfg3, ws3, payload3) = real_session(&root, &origin, "clean333");
        std::fs::write(ws3.cwd.join("dirty.txt"), "dirty").unwrap();
        let kept = cleanup_worktree(&payload3, false, &cfg.work_dir, &ProcessGitExec).unwrap();
        assert!(kept.contains("未提交改动"));
        let removed = cleanup_worktree(&payload3, true, &cfg.work_dir, &ProcessGitExec).unwrap();
        assert!(removed.starts_with("removed:"));
        assert!(!ws3.cwd.exists());

        let missing = cleanup_worktree(&payload3, false, &cfg.work_dir, &ProcessGitExec).unwrap();
        assert!(missing.contains("工作目录已不存在"));

        let mut outside = payload.clone();
        outside.fd_work_dir = root.to_string_lossy().into_owned();
        let error = cleanup_worktree(&outside, false, &cfg.work_dir, &ProcessGitExec).unwrap_err();
        assert!(error.contains("不在节点工作根目录"));

        let mut at_root = payload.clone();
        at_root.fd_work_dir = cfg.work_dir.to_string_lossy().into_owned();
        let error = cleanup_worktree(&at_root, false, &cfg.work_dir, &ProcessGitExec).unwrap_err();
        assert!(error.contains("不在节点工作根目录"));

        let mut escaping = payload.clone();
        escaping.fd_work_dir = cfg
            .work_dir
            .join("..")
            .join("escape")
            .to_string_lossy()
            .into_owned();
        let error = cleanup_worktree(&escaping, false, &cfg.work_dir, &ProcessGitExec).unwrap_err();
        assert!(error.contains("不在节点工作根目录"));

        let plain = cfg.work_dir.join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        let mut plain_payload = payload.clone();
        plain_payload.fd_work_dir = plain.to_string_lossy().into_owned();
        plain_payload.fd_work_branch = String::new();
        let removed =
            cleanup_worktree(&plain_payload, false, &cfg.work_dir, &ProcessGitExec).unwrap();
        assert_eq!(removed, "removed:工作目录已清理");
        assert!(!plain.exists());

        let mut empty_dir = payload.clone();
        empty_dir.fd_work_dir = String::new();
        assert!(
            cleanup_worktree(&empty_dir, false, &cfg.work_dir, &ProcessGitExec)
                .unwrap_err()
                .contains("没有工作目录")
        );

        let file = cfg.work_dir.join("not-a-dir");
        std::fs::write(&file, "x").unwrap();
        let mut file_payload = payload.clone();
        file_payload.fd_work_dir = file.to_string_lossy().into_owned();
        assert!(cleanup_worktree(&file_payload, false, &cfg.work_dir, &ProcessGitExec).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn cleanup_worktree_rejects_symlinks_that_escape_the_root() {
        let root = temp_root("cleanup-symlink");
        let outside = temp_root("cleanup-symlink-outside");
        std::fs::write(outside.join("keep.txt"), "x").unwrap();
        let link = root.join("escape-link");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let mut payload = sync_payload();
        payload.fd_work_dir = link.to_string_lossy().into_owned();
        let error = cleanup_worktree(&payload, true, &root, &ProcessGitExec).unwrap_err();
        assert!(error.contains("不在节点工作根目录"));
        assert!(outside.join("keep.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn ensure_work_dir_rejects_a_symlink_that_resolves_to_the_root_itself() {
        let root = temp_root("root-self-link");
        let link = root.join("self-link");
        std::os::unix::fs::symlink(&root, &link).unwrap();
        let error = ensure_work_dir_within_root(&link, &root).unwrap_err();
        assert!(error.contains("不在节点工作根目录"));
        assert!(root.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn ensure_work_dir_rejects_nonexistent_children_under_an_escaping_symlink() {
        let root = temp_root("symlink-child");
        let outside = temp_root("symlink-child-outside");
        let link = root.join("escape-link");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let target = link.join("newdir");
        let error = ensure_work_dir_within_root(&target, &root).unwrap_err();
        assert!(error.contains("不在节点工作根目录"));
        assert!(!outside.join("newdir").exists());

        let mut request = git_request("s1");
        request.fd_project_id = String::new();
        request.fd_git_url = String::new();
        request.fd_work_dir = target.to_string_lossy().into_owned();
        let cfg = config(&root);
        assert!(prepare_workspace(&request, &cfg, &ProcessGitExec).is_err());
        assert!(!outside.join("newdir").exists());
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&outside).unwrap();
    }

    #[test]
    fn ensure_work_dir_rejects_an_unresolvable_work_root() {
        let root = temp_root("missing-root");
        let missing_root = root.join("missing-root");
        let target = missing_root.join("child");
        let error = ensure_work_dir_within_root(&target, &missing_root).unwrap_err();
        assert!(error.contains("无法解析节点工作根目录"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn push_and_merge_reject_early_input_errors() {
        let root = temp_root("push-errors");
        let ok = FakeGit::new("0123456789abcdef0123456789abcdef01234567");
        let mut payload = sync_payload();
        payload.fd_work_dir = String::new();
        assert!(push_branch(&payload, &ok)
            .unwrap_err()
            .contains("没有工作目录"));
        payload.fd_work_dir = root.join("nope").to_string_lossy().into_owned();
        assert!(push_branch(&payload, &ok).unwrap_err().contains("不存在"));
        payload.fd_work_dir = root.to_string_lossy().into_owned();
        payload.fd_work_branch = String::new();
        assert!(push_branch(&payload, &ok)
            .unwrap_err()
            .contains("没有工作分支"));
        payload.fd_work_branch = "fd/x".to_string();
        let failing = FnGit {
            f: |args: &[String]| {
                if has(args, "push") {
                    Err("boom tok".to_string())
                } else {
                    Ok(String::new())
                }
            },
            calls: Mutex::new(Vec::new()),
        };
        let error = push_branch(&payload, &failing).unwrap_err();
        assert!(error.contains("***"));
        assert!(!error.contains("tok"));

        payload.fd_work_dir = String::new();
        assert!(local_merge(&payload, &ok)
            .unwrap_err()
            .contains("没有工作目录"));
        payload.fd_work_dir = root.join("nope").to_string_lossy().into_owned();
        assert!(local_merge(&payload, &ok).unwrap_err().contains("不存在"));
        payload.fd_work_dir = root.to_string_lossy().into_owned();
        payload.fd_work_branch = String::new();
        assert!(local_merge(&payload, &ok)
            .unwrap_err()
            .contains("没有工作分支"));
    }

    #[test]
    fn local_merge_covers_fake_fetch_merge_and_push_failures() {
        let root = temp_root("merge-fake");
        let work = root.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let bare = root.join("bare.git");
        std::fs::create_dir_all(&bare).unwrap();
        let bare_text = bare.to_string_lossy().into_owned();
        let mut payload = sync_payload();
        payload.fd_work_dir = work.to_string_lossy().into_owned();

        let fetch_fail = FnGit {
            f: |args: &[String]| {
                if has(args, "--git-common-dir") {
                    return Ok(bare_text.clone());
                }
                if has(args, "fetch") {
                    return Err("fetch failed".to_string());
                }
                Ok(String::new())
            },
            calls: Mutex::new(Vec::new()),
        };
        assert!(local_merge(&payload, &fetch_fail)
            .unwrap_err()
            .contains("fetch failed"));

        let merge_fail = FnGit {
            f: |args: &[String]| {
                if has(args, "--git-common-dir") {
                    return Ok(bare_text.clone());
                }
                if has(args, "merge") && has(args, "--no-ff") {
                    return Err("cannot merge".to_string());
                }
                if has(args, "merge") && has(args, "--abort") {
                    return Err("abort failed".to_string());
                }
                Ok(String::new())
            },
            calls: Mutex::new(Vec::new()),
        };
        let error = local_merge(&payload, &merge_fail).unwrap_err();
        assert!(error.contains("合入失败"));
        assert!(error.contains("中止合并失败"));

        let push_fail = FnGit {
            f: |args: &[String]| {
                if has(args, "--git-common-dir") {
                    return Ok(bare_text.clone());
                }
                if has(args, "push") {
                    return Err("non-fast-forward".to_string());
                }
                if has(args, "remove") {
                    return Err("cannot remove".to_string());
                }
                Ok(String::new())
            },
            calls: Mutex::new(Vec::new()),
        };
        assert!(local_merge(&payload, &push_fail)
            .unwrap_err()
            .contains("已更新"));

        let add_fail = FnGit {
            f: |args: &[String]| {
                if has(args, "--git-common-dir") {
                    return Ok(bare_text.clone());
                }
                if has(args, "add") {
                    return Err("add failed".to_string());
                }
                Ok(String::new())
            },
            calls: Mutex::new(Vec::new()),
        };
        assert!(local_merge(&payload, &add_fail)
            .unwrap_err()
            .contains("add failed"));

        let empty_bare = FnGit {
            f: |_: &[String]| Ok(String::new()),
            calls: Mutex::new(Vec::new()),
        };
        assert!(local_merge(&payload, &empty_bare)
            .unwrap_err()
            .contains("无法解析仓库"));

        let root_bare = FnGit {
            f: |args: &[String]| {
                if has(args, "--git-common-dir") {
                    return Ok("/".to_string());
                }
                Ok(String::new())
            },
            calls: Mutex::new(Vec::new()),
        };
        assert!(local_merge(&payload, &root_bare)
            .unwrap_err()
            .contains("缺少父目录"));

        let relative = FnGit {
            f: |args: &[String]| {
                if has(args, "--git-common-dir") {
                    return Ok("bare.git".to_string());
                }
                Ok(String::new())
            },
            calls: Mutex::new(Vec::new()),
        };
        let mut no_base = payload.clone();
        no_base.fd_base_branch = String::new();
        assert!(local_merge(&no_base, &relative)
            .unwrap()
            .contains("已本地合并"));
        assert!(relative.calls.lock().unwrap().iter().any(|call| {
            call.iter().any(|arg| {
                arg.ends_with("bare.git") && arg.starts_with(&work.to_string_lossy().to_string())
            })
        }));
    }

    #[test]
    fn local_merge_cleans_a_stale_temp_dir_and_reports_cleanup_notes() {
        let root = temp_root("merge-tmp");
        let work = root.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let bare = root.join("bare.git");
        std::fs::create_dir_all(&bare).unwrap();
        let bare_text = bare.to_string_lossy().into_owned();
        let tmp = root.join(format!("tmp-merge-{}", short_session_id("sess0001")));
        let mut payload = sync_payload();
        payload.session_id = "sess0001".to_string();
        payload.fd_work_dir = work.to_string_lossy().into_owned();

        // A stale directory is removed before the new integration worktree.
        std::fs::create_dir_all(&tmp).unwrap();
        let stale = FnGit {
            f: |args: &[String]| {
                if has(args, "--git-common-dir") {
                    return Ok(bare_text.clone());
                }
                if has(args, "remove") && tmp.exists() {
                    std::fs::remove_dir_all(&tmp).unwrap();
                }
                Ok(String::new())
            },
            calls: Mutex::new(Vec::new()),
        };
        assert!(local_merge(&payload, &stale)
            .unwrap()
            .contains("已本地合并"));
        assert!(!tmp.exists());

        // A cleanup failure after a successful push is reported as a note.
        let tmp_path = tmp.clone();
        let cleanup_fail = FnGit {
            f: |args: &[String]| {
                if has(args, "--git-common-dir") {
                    return Ok(bare_text.clone());
                }
                if has(args, "add") {
                    std::fs::write(&tmp_path, "not a dir").unwrap();
                }
                if has(args, "remove") {
                    return Err("cannot remove".to_string());
                }
                Ok(String::new())
            },
            calls: Mutex::new(Vec::new()),
        };
        let detail = local_merge(&payload, &cleanup_fail).unwrap();
        assert!(detail.contains("清理临时目录失败"));

        // A stale temp path that cannot be removed rejects the merge up front.
        std::fs::write(&tmp, "not a dir").unwrap();
        let stale_fail = FnGit {
            f: |args: &[String]| {
                if has(args, "--git-common-dir") {
                    return Ok(bare_text.clone());
                }
                if has(args, "remove") {
                    return Err("cannot remove".to_string());
                }
                Ok(String::new())
            },
            calls: Mutex::new(Vec::new()),
        };
        assert!(local_merge(&payload, &stale_fail)
            .unwrap_err()
            .contains("无法清理残留临时目录"));
    }

    #[test]
    fn cleanup_worktree_covers_fake_status_and_branch_delete_failures() {
        let root = temp_root("cleanup-fake");
        let work = root.join("work");
        let bare = root.join("bare.git");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&bare).unwrap();
        let bare_text = bare.to_string_lossy().into_owned();
        let git_dir = work.join(".git");
        std::fs::create_dir_all(&git_dir).unwrap();
        let mut payload = sync_payload();
        payload.fd_work_dir = work.to_string_lossy().into_owned();
        payload.fd_work_branch = "fd/x".to_string();

        let status_fail = FnGit {
            f: |args: &[String]| {
                if has(args, "status") {
                    return Err("status failed".to_string());
                }
                if has(args, "--git-common-dir") {
                    return Ok(bare_text.clone());
                }
                Ok(String::new())
            },
            calls: Mutex::new(Vec::new()),
        };
        assert!(cleanup_worktree(&payload, false, &root, &status_fail)
            .unwrap_err()
            .contains("status failed"));
        payload.fd_work_branch = String::new();
        let forced = cleanup_worktree(&payload, true, &root, &status_fail).unwrap();
        assert_eq!(forced, "removed:工作目录已清理");

        payload.fd_work_branch = "fd/x".to_string();
        payload.fd_base_branch = String::new();
        let rev_list_fail = FnGit {
            f: |args: &[String]| {
                if has(args, "rev-list") {
                    return Err("rev-list failed".to_string());
                }
                Ok(String::new())
            },
            calls: Mutex::new(Vec::new()),
        };
        assert!(cleanup_worktree(&payload, false, &root, &rev_list_fail)
            .unwrap()
            .contains("未推送"));

        let branch_fail = FnGit {
            f: |args: &[String]| {
                if has(args, "--git-common-dir") {
                    return Ok(bare_text.clone());
                }
                if has(args, "branch") {
                    return Err("branch delete failed".to_string());
                }
                Ok(String::new())
            },
            calls: Mutex::new(Vec::new()),
        };
        let detail = cleanup_worktree(&payload, true, &root, &branch_fail).unwrap();
        assert!(detail.starts_with("removed:"));
        assert!(detail.contains("删除失败"));
    }

    #[test]
    fn process_git_exec_reports_a_missing_binary() {
        let error = run_git_process("fd-missing-git-binary-xyz", &[], &[]).unwrap_err();
        assert!(error.contains("无法执行"));
    }

    #[cfg(unix)]
    #[test]
    fn wait_for_child_reports_wait_failures() {
        let mut child = Command::new("sleep")
            .arg("5")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id() as i32;
        unsafe {
            libc::kill(pid, libc::SIGKILL);
            libc::waitpid(pid, std::ptr::null_mut(), 0);
        }
        let error = wait_for_child("sleep", &[], Duration::from_secs(1), &mut child).unwrap_err();
        assert!(error.contains("无法等待"), "{error}");
    }

    #[test]
    fn process_git_exec_times_out_and_reports_failed_commands() {
        let timeout = run_git_process_with_timeout(
            "sleep",
            &["5".to_string()],
            &[],
            Duration::from_millis(50),
        )
        .unwrap_err();
        assert!(timeout.contains("超时"));
        let failed = run_git_process(
            "/bin/sh",
            &["-c".to_string(), "echo boom >&2; exit 3".to_string()],
            &[],
        )
        .unwrap_err();
        assert!(failed.contains("失败"));
        assert!(failed.contains("boom"));
    }

    #[test]
    fn prepare_plain_dir_reports_file_and_creation_errors() {
        let root = temp_root("plain-errors");
        let cfg = config(&root);
        let mut request = git_request("s1");
        request.fd_project_id = String::new();
        request.fd_git_url = String::new();
        let file = root.join("plain-file");
        std::fs::write(&file, "x").unwrap();
        request.fd_work_dir = file.to_string_lossy().into_owned();
        let git = FakeGit::new("0123456789abcdef0123456789abcdef01234567");
        assert!(prepare_workspace(&request, &cfg, &git)
            .unwrap_err()
            .contains("不是目录"));
        request.fd_work_dir = file.join("child").to_string_lossy().into_owned();
        assert!(prepare_workspace(&request, &cfg, &git)
            .unwrap_err()
            .contains("无法创建工作目录"));
    }

    #[test]
    fn git_worktree_reports_cache_cwd_and_parent_errors() {
        let sha = "0123456789abcdef0123456789abcdef01234567";

        let root = temp_root("git-cache-error");
        let cfg = config(&root);
        std::fs::write(root.join("repos"), "x").unwrap();
        assert!(
            prepare_workspace(&git_request("s1"), &cfg, &FakeGit::new(sha))
                .unwrap_err()
                .contains("无法创建仓库缓存目录")
        );

        let root = temp_root("git-sha-error");
        let cfg = config(&root);
        let mut request = git_request("s2");
        request.fd_base_branch = String::new();
        let error = prepare_workspace(&request, &cfg, &FakeGit::new("not-a-sha")).unwrap_err();
        assert!(error.contains("origin/main"));

        let root = temp_root("git-cwd-file");
        let cfg = config(&root);
        let request = git_request("s3");
        let cwd = resolve_work_dir(&request, &cfg).unwrap();
        std::fs::create_dir_all(cwd.parent().unwrap()).unwrap();
        std::fs::write(&cwd, "x").unwrap();
        assert!(prepare_workspace(&request, &cfg, &FakeGit::new(sha))
            .unwrap_err()
            .contains("无法读取工作目录"));

        let root = temp_root("git-cwd-nonempty");
        let cfg = config(&root);
        let request = git_request("s4");
        let cwd = resolve_work_dir(&request, &cfg).unwrap();
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::write(cwd.join("keep.txt"), "x").unwrap();
        assert!(prepare_workspace(&request, &cfg, &FakeGit::new(sha))
            .unwrap_err()
            .contains("已存在且不是 git worktree"));

        // An existing empty directory is accepted and turned into a worktree.
        let root = temp_root("git-cwd-empty");
        let cfg = config(&root);
        let request = git_request("empty-cwd");
        let cwd = resolve_work_dir(&request, &cfg).unwrap();
        std::fs::create_dir_all(&cwd).unwrap();
        let resolved = prepare_workspace(&request, &cfg, &FakeGit::new(sha)).unwrap();
        assert_eq!(resolved.cwd, cwd);

        let root = temp_root("git-parent-error");
        let cfg = config(&root);
        std::fs::write(root.join("worktrees"), "x").unwrap();
        let request = git_request("s5");
        assert!(prepare_workspace(&request, &cfg, &FakeGit::new(sha))
            .unwrap_err()
            .contains("无法创建工作目录父级"));
    }

    #[test]
    fn git_worktree_adds_remote_and_uses_existing_branch() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let root = temp_root("git-remote-add");
        let cfg = config(&root);
        let mut request = git_request("s1");
        request.fd_work_branch = "custom/branch".to_string();
        let git = FnGit {
            f: |args: &[String]| {
                if has(args, "set-url") {
                    return Err("no origin".to_string());
                }
                if has(args, "rev-parse") {
                    return Ok("0123456789abcdef0123456789abcdef01234567".to_string());
                }
                if has(args, "show-ref") {
                    return Err("not found".to_string());
                }
                Ok(String::new())
            },
            calls: Mutex::new(Vec::new()),
        };
        let resolved = prepare_workspace(&request, &cfg, &git).unwrap();
        assert_eq!(resolved.work_branch, "custom/branch");
        let calls = git.calls.lock().unwrap();
        assert!(calls.iter().any(|args| has(args, "set-url")));
        assert!(calls
            .iter()
            .any(|args| has(args, "remote") && has(args, "add")));
        drop(calls);

        let root = temp_root("git-branch-exists");
        let cfg = config(&root);
        let git = FnGit {
            f: |args: &[String]| {
                if has(args, "rev-parse") {
                    return Ok("0123456789abcdef0123456789abcdef01234567".to_string());
                }
                Ok(String::new())
            },
            calls: Mutex::new(Vec::new()),
        };
        let resolved = prepare_workspace(&git_request("s2"), &cfg, &git).unwrap();
        assert_eq!(resolved.work_branch, "fd/Foundry/s2");
        let calls = git.calls.lock().unwrap();
        let add = calls.iter().find(|args| has(args, "worktree")).unwrap();
        assert!(!add.iter().any(|arg| arg == "-b"));
        assert!(add.iter().any(|arg| arg == "fd/Foundry/s2"));
        assert!(sha.len() == resolved.base_commit.len());
    }

    #[test]
    fn sync_branch_covers_input_fallbacks_and_abort_failure() {
        let git = FakeGit::new("0123456789abcdef0123456789abcdef01234567");
        let mut payload = sync_payload();
        payload.fd_work_dir = String::new();
        assert!(sync_branch(&payload, &git)
            .unwrap_err()
            .contains("没有工作目录"));
        payload.fd_work_dir = "/definitely/missing/workdir".to_string();
        assert!(sync_branch(&payload, &git).unwrap_err().contains("不存在"));

        let root = temp_root("sync-edges");
        payload.fd_work_dir = root.to_string_lossy().into_owned();
        payload.fd_base_branch = String::new();
        let conflict = FnGit {
            f: |args: &[String]| {
                if has(args, "status") {
                    return Ok(String::new());
                }
                if has(args, "--diff-filter=U") {
                    return Ok(String::new());
                }
                if has(args, "rebase") && has(args, "--abort") {
                    return Err("abort broke".to_string());
                }
                if has(args, "rebase") {
                    return Err("CONFLICT".to_string());
                }
                if has(args, "rev-parse") {
                    return Ok("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string());
                }
                Ok(String::new())
            },
            calls: Mutex::new(Vec::new()),
        };
        let error = sync_branch(&payload, &conflict).unwrap_err();
        assert!(error.contains("中止变基失败"));
        assert!(error.contains("（未知）"));
    }

    #[test]
    fn cleanup_worktree_handles_empty_branch_without_force() {
        let root = temp_root("cleanup-empty-branch");
        let work = root.join("work");
        let bare = root.join("bare.git");
        std::fs::create_dir_all(work.join(".git")).unwrap();
        std::fs::create_dir_all(&bare).unwrap();
        let bare_text = bare.to_string_lossy().into_owned();
        let mut payload = sync_payload();
        payload.fd_work_dir = work.to_string_lossy().into_owned();
        payload.fd_work_branch = String::new();
        let git = FnGit {
            f: |args: &[String]| {
                if has(args, "--git-common-dir") {
                    return Ok(bare_text.clone());
                }
                Ok(String::new())
            },
            calls: Mutex::new(Vec::new()),
        };
        let detail = cleanup_worktree(&payload, false, &root, &git).unwrap();
        assert_eq!(detail, "removed:工作目录已清理");
    }
}
