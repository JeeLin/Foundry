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
//!
//! Since v0.11.1 this file is only the module shell: real code lives in
//! [`engine`] (executor + bare-repo operations), [`outbox`] (durable
//! outward actions) and [`http`] (web code-area handlers), re-exported
//! here so every existing `crate::git::…` call site stays unchanged.
//!
//! `GitCommandOutput` / `GitInvocation` are re-exported at this wide
//! facade even though no in-repo caller currently reaches them through
//! `hub::git::…`: the paths are part of the documented public surface
//! (v0.11.1 interface design) and stay for downstream compatibility.

pub mod engine;
pub mod http;
pub mod outbox;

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

pub use self::engine::{
    CappedGitOutput, GitCommandOutput, GitEngine, GitExecutor, GitInvocation, ProcessGitExecutor,
};
pub(crate) use self::http::create_repo_impl;
pub use self::http::routes;
pub(crate) use self::outbox::OUTBOX_POLL_SECS;
pub use self::outbox::{
    enqueue_push_branch, record_task_branch, run_outbox_pass, run_outbox_pass_all,
    PushBranchBundle, OUTBOX_PUSH_BRANCH, OUTBOX_SYNC_REMOTE,
};
