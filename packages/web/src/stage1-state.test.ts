import { describe, expect, it } from 'vitest'
import {
  executionStateLabel,
  TASK_STATE_LABELS,
  taskStateLabel,
} from './stage1-state'

describe('stage 1 UI vocabulary', () => {
  it('labels the six wire states with hand-written literals', () => {
    // Independent literal expectations: a product label change must fail here,
    // not silently re-derive the expectation from the code under test.
    const expected: Array<[string, string]> = [
      ['pending', '待派发'],
      ['queued', '已排队'],
      ['running', '执行中'],
      ['review', '待验收'],
      ['done', '已完成'],
      ['failed', '失败'],
    ]
    for (const [state, label] of expected) {
      expect(TASK_STATE_LABELS[state]).toBe(label)
      expect(taskStateLabel(state)).toBe(label)
      expect(executionStateLabel(state)).toBe(label)
    }
    expect(taskStateLabel('future-state')).toBe('future-state')
  })
})
