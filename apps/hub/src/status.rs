//! The status words stored in the database and shown in the UI.
//!
//! They are user-visible text and appear both in SQL and in Rust branches, so
//! every comparison and every query interpolates the same constant. Renaming
//! one is then a single edit instead of a search for matching literals.

/// Environment configuration changed and has not been queued to nodes yet.
pub const SYNC_PENDING: &str = "待同步";
/// Commands for the environment are queued or delivered.
pub const SYNC_QUEUED: &str = "已下发";
/// Every node reported that it applied the configuration.
pub const SYNC_DONE: &str = "已同步";
/// A node reported that applying the configuration failed.
pub const SYNC_FAILED: &str = "同步失败";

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

/// Task-board statuses. They are persisted and shown verbatim, so a typo in a
/// literal would silently create a status no filter or count ever matches.
pub const TASK_TODO: &str = "待办";
pub const TASK_RUNNING: &str = "在跑";
pub const TASK_PENDING_DECISION: &str = "等你决定";
pub const TASK_PENDING_ACCEPTANCE: &str = "待验收";
pub const TASK_FAILED: &str = "失败";
pub const TASK_DONE: &str = "完成";

/// Outcomes recorded in the audit log and used as notification kinds. They are
/// stored verbatim next to command and task results, so every writer reads the
/// same words from here.
pub const OUTCOME_OK: &str = "成功";
pub const OUTCOME_FAILED: &str = "失败";

/// Task decisions. The chosen word is stored as the notification kind, so the
/// UI, the Hub and the valid set read it from the same constants.
pub const TASK_DECISION_APPROVE: &str = "审批";
pub const TASK_DECISION_REJECT: &str = "拒绝";
