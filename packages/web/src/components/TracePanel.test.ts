import { describe, expect, it, vi } from 'vitest'
import { mount } from '@vue/test-utils'
import {
  TOOL_CALL_COMPLETED,
  TOOL_CALL_FAILED,
  type ConversationEvent,
} from '../api'
import TracePanel from './TracePanel.vue'
import ConversationWorkspace from './ConversationWorkspace.vue'

function traceEvent(overrides: Partial<ConversationEvent> = {}): ConversationEvent {
  return {
    seq: 7,
    kind: 'tool_call',
    text: '',
    tool_call: {
      tool_call_id: 'call-7',
      title: 'read_file',
      input: '{"path":"a.txt"}',
      output: 'hello',
      state: TOOL_CALL_COMPLETED,
      fd_started_at: 1_760_000_000_000,
      fd_finished_at: 1_760_000_000_350,
    },
    node_id: 'node-a',
    fd_started_at: 1_760_000_000_000,
    fd_finished_at: 1_760_000_000_350,
    payload_json: '{"tool":"read_file"}',
    ...overrides,
  }
}

describe('TracePanel', () => {
  it('shows an empty state without a table when there are no events', () => {
    const wrapper = mount(TracePanel, { props: { events: [] } })
    expect(wrapper.get('[data-state="trace-empty"]').text()).toBe('这个会话还没有轨迹。')
    expect(wrapper.find('table').exists()).toBe(false)
  })

  it('renders all six trace elements from backend fields', () => {
    const wrapper = mount(TracePanel, { props: { events: [traceEvent()] } })
    const row = wrapper.get('[data-seq="7"]')
    expect(row.attributes('data-kind')).toBe('tool_call')
    expect(row.get('[data-field="seq"]').text()).toBe('7')
    expect(row.get('[data-field="node"]').text()).toBe('node-a')
    expect(row.get('[data-field="kind"]').text()).toBe('tool_call')
    expect(row.get('[data-field="started-at"]').text()).toBe(new Date(1_760_000_000_000).toISOString())
    expect(row.get('[data-field="finished-at"]').text()).toBe(new Date(1_760_000_000_350).toISOString())
    expect(row.get('[data-field="duration"]').text()).toBe('350ms')
    expect(row.get('[data-field="outcome"]').text()).toBe('完成')
    expect(row.get('[data-field="payload"]').text()).toBe('{"tool":"read_file"}')
  })

  it('uses a dash for missing start, finish, node, outcome and payload instead of inventing data', () => {
    const wrapper = mount(TracePanel, {
      props: {
        events: [traceEvent({
          node_id: undefined,
          fd_started_at: undefined,
          fd_finished_at: null,
          tool_call: null,
          payload_json: null,
        })],
      },
    })
    const row = wrapper.get('[data-seq="7"]')
    expect(row.get('[data-field="node"]').text()).toBe('—')
    expect(row.get('[data-field="started-at"]').text()).toBe('—')
    expect(row.get('[data-field="finished-at"]').text()).toBe('—')
    expect(row.get('[data-field="duration"]').text()).toBe('—')
    expect(row.get('[data-field="outcome"]').text()).toBe('—')
    expect(row.get('[data-field="payload"]').text()).toBe('—')
  })

  it('keeps outcome aligned with the raw tool-call state', () => {
    const wrapper = mount(TracePanel, {
      props: {
        events: [traceEvent({
          tool_call: {
            tool_call_id: 'call-8',
            title: 'write_file',
            input: '',
            output: null,
            state: TOOL_CALL_FAILED,
            fd_started_at: null,
            fd_finished_at: null,
          },
          fd_started_at: null,
          fd_finished_at: null,
        })],
      },
    })
    expect(wrapper.get('[data-field="outcome"]').text()).toBe('失败')
    expect(wrapper.get('[data-field="duration"]').text()).toBe('—')
  })

  it('never writes from the trace panel', () => {
    const fetchSpy = vi.fn()
    vi.stubGlobal('fetch', fetchSpy)
    try {
      const wrapper = mount(TracePanel, { props: { events: [traceEvent()] } })
      expect(wrapper.findAll('button')).toHaveLength(0)
      expect(fetchSpy).not.toHaveBeenCalled()
    } finally {
      vi.unstubAllGlobals()
    }
  })
})

describe('ConversationWorkspace trace view', () => {
  it('switches to trace and back without emitting conversation actions', async () => {
    const wrapper = mount(ConversationWorkspace, {
      props: {
        sessionId: 'sess-1',
        events: [traceEvent()],
        loading: false,
        sendable: true,
        draft: 'hello',
      },
    })
    expect(wrapper.find('[data-field="trace-panel"]').exists()).toBe(false)
    expect(wrapper.find('[data-field="composer"]').exists()).toBe(true)

    const tabs = wrapper.get('[data-field="view-switch"]')
    expect(tabs.get('[data-view="conversation"]').attributes('aria-selected')).toBe('true')
    expect(tabs.get('[data-view="trace"]').attributes('aria-selected')).toBe('false')

    await tabs.get('[data-view="trace"]').trigger('click')
    expect(wrapper.find('[data-field="trace-panel"]').exists()).toBe(true)
    expect(wrapper.find('[data-field="composer"]').exists()).toBe(false)
    expect(wrapper.get('[data-field="duration"]').text()).toBe('350ms')
    expect(wrapper.emitted('send')).toBeUndefined()

    await wrapper.get('[data-view="conversation"]').trigger('click')
    expect(wrapper.find('[data-field="trace-panel"]').exists()).toBe(false)
    expect(wrapper.find('[data-field="composer"]').exists()).toBe(true)
  })

  it('resets to the conversation view when a different session is opened', async () => {
    const wrapper = mount(ConversationWorkspace, {
      props: {
        sessionId: 'sess-1',
        events: [traceEvent()],
        loading: false,
      },
    })
    await wrapper.get('[data-view="trace"]').trigger('click')
    expect(wrapper.find('[data-field="trace-panel"]').exists()).toBe(true)

    await wrapper.setProps({ sessionId: 'sess-2' })
    expect(wrapper.find('[data-field="trace-panel"]').exists()).toBe(false)
    expect(wrapper.find('[data-field="composer"]').exists()).toBe(true)
    expect(wrapper.get('[data-view="conversation"]').attributes('aria-selected')).toBe('true')
  })

  it('hides the view switch when no session is selected', () => {
    const wrapper = mount(ConversationWorkspace, { props: { events: [], loading: false } })
    expect(wrapper.find('[data-field="view-switch"]').exists()).toBe(false)
  })
})
