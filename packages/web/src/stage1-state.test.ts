import { describe, expect, it } from 'vitest'
import {
  executionStateLabel,
  projectShapeLabel,
  TASK_STATES,
  TASK_STATE_LABELS,
  taskStateLabel,
} from './stage1-state'

describe('stage 1 UI vocabulary', () => {
  it('labels exactly the six wire states', () => {
    expect(TASK_STATES).toHaveLength(6)
    for (const state of TASK_STATES) {
      expect(TASK_STATE_LABELS[state]).toBeTypeOf('string')
      expect(taskStateLabel(state)).toBe(TASK_STATE_LABELS[state])
      expect(executionStateLabel(state)).toBe(TASK_STATE_LABELS[state])
    }
    expect(taskStateLabel('future-state')).toBe('future-state')
  })

  it('labels shapes and falls back to the wire value for unknown shapes', () => {
    expect(projectShapeLabel('center')).toBe('中心式')
    expect(projectShapeLabel('mirror')).toBe('镜像式')
    expect(projectShapeLabel('isolated')).toBe('隔离式')
    expect(projectShapeLabel('future-shape')).toBe('future-shape')
  })
})
