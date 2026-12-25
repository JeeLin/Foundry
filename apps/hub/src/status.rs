//! The status words stored in the database and shown in the UI.
//!
//! They are user-visible text and appear both in SQL and in Rust branches, so
//! every comparison and every query interpolates the same constant. Renaming
//! one is then a single edit instead of a search for matching literals.

/// A command is waiting for its node to pick it up.
pub const COMMAND_PENDING: &str = "待下发";
/// A node picked the command up and has not reported a result yet.
pub const COMMAND_DELIVERED: &str = "已下发";
/// A newer sync round replaced the command before it reported.
pub const COMMAND_SUPERSEDED: &str = "已取代";
/// The node reported that the command succeeded.
pub const COMMAND_DONE: &str = "完成";
/// The node reported that the command failed.
pub const COMMAND_FAILED: &str = "失败";

/// The node heartbeat is recent.
pub const NODE_ONLINE: &str = "在线";
/// The node heartbeat is stale.
pub const NODE_OFFLINE: &str = "离线";

/// Session statuses. They are persisted and shown verbatim, so a typo in a
/// literal would silently create a status no filter or count ever matches.
pub const TASK_RUNNING: &str = "在跑";
pub const TASK_REVIEW: &str = "待验收";
pub const TASK_FAILED: &str = "失败";
pub const TASK_DONE: &str = "已完成";

/// Intermediate merge/cleanup steps stored in `chat_sessions.fd_merge_state`.
/// They never replace the five-state session status.
pub const MERGE_PUSHING: &str = "pushing";
pub const MERGE_CREATING_PR: &str = "creating_pr";
pub const MERGE_PR_OPEN: &str = "pr_open";
pub const MERGE_MERGING_LOCAL: &str = "merging_local";
pub const MERGE_CLEANING: &str = "cleaning";

/// Outcomes recorded in the audit log and used as notification kinds. They are
/// stored verbatim next to command and task results, so every writer reads the
/// same words from here.
pub const OUTCOME_OK: &str = "成功";
pub const OUTCOME_FAILED: &str = "失败";
