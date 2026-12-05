//! Stage 1 project / task / execution wire vocabulary.
//!
//! These constants are the single source of truth for the strings persisted by
//! storage, sent over the wire by the Hub/node, and mapped to labels by the UI.
//! No other layer should spell these values as string literals.

use std::fmt;

/// Project layout: a single shared workspace.
pub const PROJECT_SHAPE_CENTER: &str = "center";
/// Project layout: each device mirrors the same workspace.
pub const PROJECT_SHAPE_MIRROR: &str = "mirror";
/// Project layout: every task gets an isolated workspace.
pub const PROJECT_SHAPE_ISOLATED: &str = "isolated";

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

/// The three supported project layouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectShape {
    Center,
    Mirror,
    Isolated,
}

impl ProjectShape {
    pub const ALL: [Self; 3] = [Self::Center, Self::Mirror, Self::Isolated];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Center => PROJECT_SHAPE_CENTER,
            Self::Mirror => PROJECT_SHAPE_MIRROR,
            Self::Isolated => PROJECT_SHAPE_ISOLATED,
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            PROJECT_SHAPE_CENTER => Some(Self::Center),
            PROJECT_SHAPE_MIRROR => Some(Self::Mirror),
            PROJECT_SHAPE_ISOLATED => Some(Self::Isolated),
            _ => None,
        }
    }
}

impl fmt::Display for ProjectShape {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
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

impl std::str::FromStr for ProjectShape {
    type Err = UnknownStateError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::from_wire(value).ok_or_else(|| UnknownStateError {
            kind: "project shape",
            value: value.to_owned(),
        })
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
        let shapes = [
            PROJECT_SHAPE_CENTER,
            PROJECT_SHAPE_MIRROR,
            PROJECT_SHAPE_ISOLATED,
        ];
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
        assert_eq!(shapes, ["center", "mirror", "isolated"]);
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
    fn project_shape_round_trips_all_values() {
        for shape in ProjectShape::ALL {
            assert_eq!(ProjectShape::from_str(shape.as_str()), Ok(shape));
            assert_eq!(ProjectShape::from_wire(&shape.to_string()), Some(shape));
        }
        assert_eq!(ProjectShape::from_wire("shared"), None);
        assert_eq!(
            ProjectShape::from_str("shared"),
            Err(UnknownStateError {
                kind: "project shape",
                value: "shared".to_owned(),
            })
        );
        assert!(ProjectShape::from_str("shared")
            .expect_err("unknown shape")
            .to_string()
            .contains("shared"));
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
