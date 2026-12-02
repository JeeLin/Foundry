import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import ToolCallCard from './ToolCallCard.vue'
import {
  MISSING_VALUE,
  formatDuration,
  outcomeLabel,
  toCardModel,
} from '../tool-call'
import {
  TOOL_CALL_COMPLETED,
  TOOL_CALL_FAILED,
  TOOL_CALL_IN_PROGRESS,
  TOOL_CALL_PENDING,
  type ToolCallView,
} from '../api'

const call = (overrides: Partial<ToolCallView> = {}): ToolCallView => ({
  tool_call_id: 'call-1',
  title: 'read_file',
  input: '{"path":"a.txt"}',
  output: 'hello',
  state: TOOL_CALL_COMPLETED,
  fd_started_at: 1_000,
  fd_finished_at: 1_250,
  ...overrides,
})

describe('formatDuration', () => {
  it('derives the duration from the two fd timestamps only', () => {
    expect(formatDuration(1_000, 1_250)).toBe('250ms')
    expect(formatDuration(0, 999)).toBe('999ms')
    expect(formatDuration(0, 1_000)).toBe('1.0s')
    expect(formatDuration(0, 12_345)).toBe('12.3s')
  })

  it('renders a placeholder instead of a made-up value', () => {
    // A running call has no finish time: the card must not start a live timer.
    expect(formatDuration(1_000, null)).toBe(MISSING_VALUE)
    expect(formatDuration(null, 1_000)).toBe(MISSING_VALUE)
    expect(formatDuration(null, null)).toBe(MISSING_VALUE)
    // Clock skew is not a duration; showing a negative one would be a lie.
    expect(formatDuration(2_000, 1_000)).toBe(MISSING_VALUE)
  })
})

describe('outcomeLabel', () => {
  it('maps every ACP state to its own wording', () => {
    expect(outcomeLabel(TOOL_CALL_PENDING)).toBe('等待中')
    expect(outcomeLabel(TOOL_CALL_IN_PROGRESS)).toBe('进行中')
    expect(outcomeLabel(TOOL_CALL_COMPLETED)).toBe('完成')
    expect(outcomeLabel(TOOL_CALL_FAILED)).toBe('失败')
  })

  it('passes an unknown state through instead of guessing one', () => {
    expect(outcomeLabel('cancelled' as ToolCallView['state'])).toBe('cancelled')
  })
})

describe('toCardModel', () => {
  it('keeps all five elements for a finished call', () => {
    const model = toCardModel(call())
    expect(model).toEqual({
      toolName: 'read_file',
      input: '{"path":"a.txt"}',
      output: 'hello',
      duration: '250ms',
      outcome: '完成',
      outcomeTone: 'success',
    })
  })

  it('substitutes the placeholder for every empty field', () => {
    const model = toCardModel(call({ title: '', input: '', output: null }))
    expect(model.toolName).toBe(MISSING_VALUE)
    expect(model.input).toBe(MISSING_VALUE)
    expect(model.output).toBe(MISSING_VALUE)
    expect(model.output).toBe('—')
  })

  it('tones failed and running calls differently from finished ones', () => {
    expect(toCardModel(call({ state: TOOL_CALL_FAILED })).outcomeTone).toBe('danger')
    expect(toCardModel(call({ state: TOOL_CALL_PENDING })).outcomeTone).toBe('pending')
    expect(toCardModel(call({ state: TOOL_CALL_IN_PROGRESS })).outcomeTone).toBe('pending')
  })
})

describe('ToolCallCard', () => {
  it('renders the five elements for a finished call', () => {
    const wrapper = mount(ToolCallCard, { props: { call: call() } })
    expect(wrapper.get('.fd-toolcall__name').text()).toBe('read_file')
    expect(wrapper.get('[data-field="input"]').text()).toBe('{"path":"a.txt"}')
    expect(wrapper.get('[data-field="output"]').text()).toBe('hello')
    expect(wrapper.get('[data-field="duration"]').text()).toBe('250ms')
    expect(wrapper.get('.fd-toolcall__outcome').text()).toBe('完成')
    expect(wrapper.get('.fd-toolcall__outcome').classes()).toContain('fd-toolcall__outcome--success')
    expect(wrapper.get('.fd-toolcall').attributes('data-state')).toBe(TOOL_CALL_COMPLETED)
  })

  it('shows the placeholder rather than undefined when the duration is missing', () => {
    const wrapper = mount(ToolCallCard, {
      props: { call: call({ state: TOOL_CALL_IN_PROGRESS, fd_finished_at: null, output: null }) },
    })
    const duration = wrapper.get('[data-field="duration"]').text()
    expect(duration).toBe(MISSING_VALUE)
    expect(duration).not.toContain('undefined')
    expect(wrapper.get('[data-field="output"]').text()).toBe(MISSING_VALUE)
    expect(wrapper.get('.fd-toolcall__outcome').text()).toBe('进行中')
    expect(wrapper.get('.fd-toolcall__outcome').classes()).toContain('fd-toolcall__outcome--pending')
  })

  it('marks a failed call with the danger tone', () => {
    const wrapper = mount(ToolCallCard, { props: { call: call({ state: TOOL_CALL_FAILED }) } })
    expect(wrapper.get('.fd-toolcall__outcome').text()).toBe('失败')
    expect(wrapper.get('.fd-toolcall__outcome').classes()).toContain('fd-toolcall__outcome--danger')
  })
})
