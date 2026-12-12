/**
 * Stage 1 wire vocabulary projected into the web app. The strings mirror
 * `crates/protocol/src/vocabulary.rs`; the browser bundle cannot import Rust, so
 * these constants are the single UI source for task/execution state labels.
 */
export const TASK_STATE_PENDING = 'pending'
export const TASK_STATE_QUEUED = 'queued'
export const TASK_STATE_RUNNING = 'running'
export const TASK_STATE_REVIEW = 'review'
export const TASK_STATE_DONE = 'done'
export const TASK_STATE_FAILED = 'failed'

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

export const PROJECT_STATUS_ARCHIVED = 'archived'
