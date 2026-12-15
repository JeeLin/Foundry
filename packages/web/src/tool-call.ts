import {
  TOOL_CALL_COMPLETED,
  TOOL_CALL_FAILED,
  TOOL_CALL_IN_PROGRESS,
  TOOL_CALL_PENDING,
  type ToolCallView,
} from './api'

/** Renders a missing field as `—`; the card never invents a value. */
export const MISSING_VALUE = '—'

/** Node version not yet reported (FD-19): distinct from a truly missing field. */
export const VERSION_NOT_REPORTED = '未上报'

export interface ToolCallCardModel {
  toolName: string
  input: string
  output: string
  duration: string
  outcome: string
  outcomeTone: 'pending' | 'success' | 'danger'
}

/** Outcome wording stays one-to-one with the ACP state, never inferred. */
export function outcomeLabel(state: ToolCallView['state']): string {
  switch (state) {
    case TOOL_CALL_COMPLETED:
      return '完成'
    case TOOL_CALL_FAILED:
      return '失败'
    case TOOL_CALL_IN_PROGRESS:
      return '进行中'
    case TOOL_CALL_PENDING:
      return '等待中'
    default:
      return state
  }
}

function outcomeTone(state: ToolCallView['state']): ToolCallCardModel['outcomeTone'] {
  if (state === TOOL_CALL_COMPLETED) {
    return 'success'
  }
  if (state === TOOL_CALL_FAILED) {
    return 'danger'
  }
  return 'pending'
}

/**
 * Duration comes from the two `fd_` timestamps only. A running call has no
 * finish time, so it shows `—` rather than a live counter the page would have
 * to maintain itself.
 */
export function formatDuration(started: number | null, finished: number | null): string {
  if (started === null || finished === null) {
    return MISSING_VALUE
  }
  const elapsed = finished - started
  if (elapsed < 0) {
    return MISSING_VALUE
  }
  if (elapsed < 1000) {
    return `${elapsed}ms`
  }
  const seconds = (elapsed / 1000).toFixed(1)
  return `${seconds}s`
}

export function toCardModel(call: ToolCallView): ToolCallCardModel {
  return {
    toolName: call.title === '' ? MISSING_VALUE : call.title,
    input: call.input === '' ? MISSING_VALUE : call.input,
    output: call.output === null || call.output === '' ? MISSING_VALUE : call.output,
    duration: formatDuration(call.fd_started_at, call.fd_finished_at),
    outcome: outcomeLabel(call.state),
    outcomeTone: outcomeTone(call.state),
  }
}
