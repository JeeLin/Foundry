/**
 * Stage 1 wire vocabulary projected into the web app. The strings mirror
 * `crates/protocol/src/stage1.rs`; the browser bundle cannot import Rust, so
 * these constants are the single UI source for task/execution state labels.
 */
export const TASK_STATE_PENDING = 'pending'
export const TASK_STATE_QUEUED = 'queued'
export const TASK_STATE_RUNNING = 'running'
export const TASK_STATE_REVIEW = 'review'
export const TASK_STATE_DONE = 'done'
export const TASK_STATE_FAILED = 'failed'

export const TASK_STATES: readonly string[] = [
  TASK_STATE_PENDING,
  TASK_STATE_QUEUED,
  TASK_STATE_RUNNING,
  TASK_STATE_REVIEW,
  TASK_STATE_DONE,
  TASK_STATE_FAILED,
]

/** Canonical badge labels for the six task states, keyed by wire value. */
export const TASK_STATE_LABELS: Readonly<Record<string, string>> = {
  [TASK_STATE_PENDING]: '待派发',
  [TASK_STATE_QUEUED]: '已排队',
  [TASK_STATE_RUNNING]: '执行中',
  [TASK_STATE_REVIEW]: '待验收',
  [TASK_STATE_DONE]: '已完成',
  [TASK_STATE_FAILED]: '失败',
}

export function taskStateLabel(state: string): string {
  return TASK_STATE_LABELS[state] ?? state
}

/** Execution badges use the same six-state vocabulary and wording as tasks. */
export const EXECUTION_STATE_LABELS: Readonly<Record<string, string>> = TASK_STATE_LABELS

export function executionStateLabel(state: string): string {
  return taskStateLabel(state)
}

export const PROJECT_SHAPE_CENTER = 'center'
export const PROJECT_SHAPE_MIRROR = 'mirror'
export const PROJECT_SHAPE_ISOLATED = 'isolated'

export const PROJECT_SHAPES: readonly string[] = [
  PROJECT_SHAPE_CENTER,
  PROJECT_SHAPE_MIRROR,
  PROJECT_SHAPE_ISOLATED,
]

/** Layout labels stay short: this select sits beside a dense project form. */
export const PROJECT_SHAPE_LABELS: Readonly<Record<string, string>> = {
  [PROJECT_SHAPE_CENTER]: '中心式',
  [PROJECT_SHAPE_MIRROR]: '镜像式',
  [PROJECT_SHAPE_ISOLATED]: '隔离式',
}

export function projectShapeLabel(shape: string): string {
  return PROJECT_SHAPE_LABELS[shape] ?? shape
}

export const PROJECT_STATUS_ACTIVE = 'active'
export const PROJECT_STATUS_ARCHIVED = 'archived'
