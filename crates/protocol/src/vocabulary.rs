//! Foundry wire vocabulary: project flags, session states and execution states.
//!
//! These constants are the single source of truth for the strings persisted by
//! storage, sent over the wire by the Hub/node, and mapped to labels by the UI.
//! No other layer should spell these values as string literals.

use std::fmt;

/// Legacy project layouts retained only so the API can reject them with one
/// stable message. They are never accepted as input and are not migrated.
pub const LEGACY_PROJECT_SHAPES: [&str; 3] = ["center", "mirror", "isolated"];
/// Stable rejection text for any legacy project-shape wire value.
pub const LEGACY_PROJECT_SHAPE_REJECTED: &str = "旧项目形态已取消，请用 has_code 决定代码区开关";
/// Stable rejection text for an unknown value in the removed `shape` field.
pub const PROJECT_SHAPE_FIELD_REJECTED: &str = "shape 字段已取消，请用 has_code 决定代码区开关";

/// Project is available for new tasks.
pub const PROJECT_STATUS_ACTIVE: &str = "active";
/// Project is archived: historical rows remain readable, no new tasks.
pub const PROJECT_STATUS_ARCHIVED: &str = "archived";

/// Task has been created but not queued for execution.
pub const TASK_STATE_PENDING: &str = "pending";
/// Task has an execution waiting to be dispatched.
pub const TASK_STATE_QUEUED: &str = "queued";
/// Task has an execution running on a device.
pub const TASK_STATE_RUNNING: &str = "running";
/// Task execution finished and awaits acceptance.
pub const TASK_STATE_REVIEW: &str = "review";
/// Task is accepted and closed.
pub const TASK_STATE_DONE: &str = "done";
/// Task failed; a reason is mandatory and it never auto-returns to pending.
pub const TASK_STATE_FAILED: &str = "failed";

/// Execution is created and waiting to be assigned.
pub const EXECUTION_STATE_PENDING: &str = "pending";
/// Execution has been queued for dispatch.
pub const EXECUTION_STATE_QUEUED: &str = "queued";
/// Execution is running on a device.
pub const EXECUTION_STATE_RUNNING: &str = "running";
/// Execution finished and awaits acceptance.
pub const EXECUTION_STATE_REVIEW: &str = "review";
/// Execution completed successfully.
pub const EXECUTION_STATE_DONE: &str = "done";
/// Execution failed; the reason is stored on the execution row.
pub const EXECUTION_STATE_FAILED: &str = "failed";

/// Error returned when a wire string does not match a known variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownStateError {
    pub kind: &'static str,
    pub value: String,
}

impl fmt::Display for UnknownStateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown {} state: {}", self.kind, self.value)
    }
}

impl std::error::Error for UnknownStateError {}

/// Reject a legacy project-shape wire value with the single stable message.
pub fn reject_legacy_project_shape(value: &str) -> Result<(), String> {
    if LEGACY_PROJECT_SHAPES.contains(&value) {
        Err(format!("{LEGACY_PROJECT_SHAPE_REJECTED}: {value}"))
    } else {
        Ok(())
    }
}

/// Reject any value supplied through the removed `shape` request field.
pub fn reject_project_shape_field(value: &str) -> Result<(), String> {
    if LEGACY_PROJECT_SHAPES.contains(&value) {
        Err(format!("{LEGACY_PROJECT_SHAPE_REJECTED}: {value}"))
    } else {
        Err(format!("{PROJECT_SHAPE_FIELD_REJECTED}: {value}"))
    }
}

/// Wire projection of the project code-area switch.
pub fn has_code_wire_value(has_code: bool) -> bool {
    has_code
}

/// True when `value` is one of the six task-state wire values used by `session.state`.
pub fn is_session_task_state(value: &str) -> bool {
    TaskState::from_wire(value).is_some()
}

/// Lifecycle status of a project row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectStatus {
    Active,
    Archived,
}

impl ProjectStatus {
    pub const ALL: [Self; 2] = [Self::Active, Self::Archived];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => PROJECT_STATUS_ACTIVE,
            Self::Archived => PROJECT_STATUS_ARCHIVED,
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            PROJECT_STATUS_ACTIVE => Some(Self::Active),
            PROJECT_STATUS_ARCHIVED => Some(Self::Archived),
            _ => None,
        }
    }
}

impl fmt::Display for ProjectStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The six task states shared by Hub, node and UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    Pending,
    Queued,
    Running,
    Review,
    Done,
    Failed,
}

impl TaskState {
    pub const ALL: [Self; 6] = [
        Self::Pending,
        Self::Queued,
        Self::Running,
        Self::Review,
        Self::Done,
        Self::Failed,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => TASK_STATE_PENDING,
            Self::Queued => TASK_STATE_QUEUED,
            Self::Running => TASK_STATE_RUNNING,
            Self::Review => TASK_STATE_REVIEW,
            Self::Done => TASK_STATE_DONE,
            Self::Failed => TASK_STATE_FAILED,
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            TASK_STATE_PENDING => Some(Self::Pending),
            TASK_STATE_QUEUED => Some(Self::Queued),
            TASK_STATE_RUNNING => Some(Self::Running),
            TASK_STATE_REVIEW => Some(Self::Review),
            TASK_STATE_DONE => Some(Self::Done),
            TASK_STATE_FAILED => Some(Self::Failed),
            _ => None,
        }
    }
}

impl fmt::Display for TaskState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The six execution states. Values mirror task states so a report can be
/// projected without a second lookup table, but the type stays distinct so a
/// task state can never be passed where an execution state is expected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionState {
    Pending,
    Queued,
    Running,
    Review,
    Done,
    Failed,
}

impl ExecutionState {
    pub const ALL: [Self; 6] = [
        Self::Pending,
        Self::Queued,
        Self::Running,
        Self::Review,
        Self::Done,
        Self::Failed,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => EXECUTION_STATE_PENDING,
            Self::Queued => EXECUTION_STATE_QUEUED,
            Self::Running => EXECUTION_STATE_RUNNING,
            Self::Review => EXECUTION_STATE_REVIEW,
            Self::Done => EXECUTION_STATE_DONE,
            Self::Failed => EXECUTION_STATE_FAILED,
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            EXECUTION_STATE_PENDING => Some(Self::Pending),
            EXECUTION_STATE_QUEUED => Some(Self::Queued),
            EXECUTION_STATE_RUNNING => Some(Self::Running),
            EXECUTION_STATE_REVIEW => Some(Self::Review),
            EXECUTION_STATE_DONE => Some(Self::Done),
            EXECUTION_STATE_FAILED => Some(Self::Failed),
            _ => None,
        }
    }
}

impl fmt::Display for ExecutionState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for ProjectStatus {
    type Err = UnknownStateError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::from_wire(value).ok_or_else(|| UnknownStateError {
            kind: "project status",
            value: value.to_owned(),
        })
    }
}

impl std::str::FromStr for TaskState {
    type Err = UnknownStateError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::from_wire(value).ok_or_else(|| UnknownStateError {
            kind: "task state",
            value: value.to_owned(),
        })
    }
}

impl std::str::FromStr for ExecutionState {
    type Err = UnknownStateError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::from_wire(value).ok_or_else(|| UnknownStateError {
            kind: "execution state",
            value: value.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn constants_are_distinct_single_source_values() {
        let project_statuses = [PROJECT_STATUS_ACTIVE, PROJECT_STATUS_ARCHIVED];
        let task_states = [
            TASK_STATE_PENDING,
            TASK_STATE_QUEUED,
            TASK_STATE_RUNNING,
            TASK_STATE_REVIEW,
            TASK_STATE_DONE,
            TASK_STATE_FAILED,
        ];
        let execution_states = [
            EXECUTION_STATE_PENDING,
            EXECUTION_STATE_QUEUED,
            EXECUTION_STATE_RUNNING,
            EXECUTION_STATE_REVIEW,
            EXECUTION_STATE_DONE,
            EXECUTION_STATE_FAILED,
        ];
        assert_eq!(LEGACY_PROJECT_SHAPES, ["center", "mirror", "isolated"]);
        assert_eq!(project_statuses, ["active", "archived"]);
        assert_eq!(
            task_states,
            ["pending", "queued", "running", "review", "done", "failed"]
        );
        assert_eq!(execution_states, task_states);
        assert_eq!(TASK_STATE_FAILED, "failed");
        assert_eq!(EXECUTION_STATE_FAILED, "failed");
    }

    #[test]
    fn legacy_project_shapes_are_all_rejected_with_one_message() {
        for value in LEGACY_PROJECT_SHAPES {
            let error = reject_legacy_project_shape(value)
                .expect_err("legacy project shape must be rejected");
            assert_eq!(error, format!("{LEGACY_PROJECT_SHAPE_REJECTED}: {value}"));
            let field_error =
                reject_project_shape_field(value).expect_err("legacy shape field must be rejected");
            assert_eq!(
                field_error,
                format!("{LEGACY_PROJECT_SHAPE_REJECTED}: {value}")
            );
        }
        assert_eq!(reject_legacy_project_shape("shared"), Ok(()));
        assert_eq!(
            reject_project_shape_field("triangle"),
            Err(format!("{PROJECT_SHAPE_FIELD_REJECTED}: triangle"))
        );
        assert_eq!(has_code_wire_value(true), true);
        assert_eq!(has_code_wire_value(false), false);
        assert!(is_session_task_state(TASK_STATE_PENDING));
        assert!(!is_session_task_state("cancelled"));
    }

    #[test]
    fn task_state_all_has_exactly_six_distinct_literals() {
        let states = TaskState::ALL;
        assert_eq!(states.len(), 6);
        assert_eq!(
            [
                states[0].as_str(),
                states[1].as_str(),
                states[2].as_str(),
                states[3].as_str(),
                states[4].as_str(),
                states[5].as_str(),
            ],
            ["pending", "queued", "running", "review", "done", "failed"]
        );
    }

    #[test]
    fn project_status_round_trips_all_values() {
        for status in ProjectStatus::ALL {
            assert_eq!(ProjectStatus::from_str(status.as_str()), Ok(status));
            assert_eq!(ProjectStatus::from_wire(&status.to_string()), Some(status));
        }
        assert_eq!(ProjectStatus::from_wire("deleted"), None);
        assert_eq!(
            ProjectStatus::from_str("deleted"),
            Err(UnknownStateError {
                kind: "project status",
                value: "deleted".to_owned(),
            })
        );
        assert!(ProjectStatus::from_str("deleted")
            .expect_err("unknown status")
            .to_string()
            .contains("deleted"));
    }

    #[test]
    fn task_state_round_trips_all_twelve_wire_values() {
        let values = [
            TASK_STATE_PENDING,
            TASK_STATE_QUEUED,
            TASK_STATE_RUNNING,
            TASK_STATE_REVIEW,
            TASK_STATE_DONE,
            TASK_STATE_FAILED,
            EXECUTION_STATE_PENDING,
            EXECUTION_STATE_QUEUED,
            EXECUTION_STATE_RUNNING,
            EXECUTION_STATE_REVIEW,
            EXECUTION_STATE_DONE,
            EXECUTION_STATE_FAILED,
        ];
        for value in values {
            assert_eq!(
                TaskState::from_wire(value),
                ExecutionState::from_wire(value).map(|s| match s {
                    ExecutionState::Pending => TaskState::Pending,
                    ExecutionState::Queued => TaskState::Queued,
                    ExecutionState::Running => TaskState::Running,
                    ExecutionState::Review => TaskState::Review,
                    ExecutionState::Done => TaskState::Done,
                    ExecutionState::Failed => TaskState::Failed,
                })
            );
        }
        for state in TaskState::ALL {
            assert_eq!(TaskState::from_str(state.as_str()), Ok(state));
            assert_eq!(TaskState::from_wire(&state.to_string()), Some(state));
        }
        assert_eq!(TaskState::from_wire("cancelled"), None);
        assert_eq!(
            TaskState::from_str("cancelled"),
            Err(UnknownStateError {
                kind: "task state",
                value: "cancelled".to_owned(),
            })
        );
        assert!(TaskState::from_str("cancelled")
            .expect_err("unknown task state")
            .to_string()
            .contains("cancelled"));
    }

    #[test]
    fn execution_state_round_trips_all_values() {
        for state in ExecutionState::ALL {
            assert_eq!(ExecutionState::from_str(state.as_str()), Ok(state));
            assert_eq!(ExecutionState::from_wire(&state.to_string()), Some(state));
        }
        assert_eq!(ExecutionState::from_wire("cancelled"), None);
        assert_eq!(
            ExecutionState::from_str("cancelled"),
            Err(UnknownStateError {
                kind: "execution state",
                value: "cancelled".to_owned(),
            })
        );
        assert!(ExecutionState::from_str("cancelled")
            .expect_err("unknown execution state")
            .to_string()
            .contains("cancelled"));
    }
}
