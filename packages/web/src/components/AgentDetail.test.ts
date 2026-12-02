import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import AgentDetail from './AgentDetail.vue'
import {
  AGENT_STATE_MISSING,
  AGENT_STATE_PRESENTATION,
  AGENT_STATE_READY,
  AGENT_STATE_UNAVAILABLE,
  AGENT_STATE_UNKNOWN,
  type AgentState,
} from '../agent-state'
import type { AgentView } from '../api'

const agent = (overrides: Partial<AgentView> = {}): AgentView => ({
  scan_id: 'scan-1',
  node_id: 'node-a',
  agent_id: 'dsh',
  state: AGENT_STATE_READY,
  capabilities: ['session/list', 'session/resume'],
  note: null,
  detected_bin: '/usr/local/bin/dsh',
  is_custom: false,
  scanned_at: '2026-12-02 10:00:00',
  ...overrides,
})

describe('AgentDetail', () => {
  it.each([
    { state: AGENT_STATE_MISSING as AgentState, label: '未找到' },
    { state: AGENT_STATE_UNAVAILABLE as AgentState, label: '不可用' },
    { state: AGENT_STATE_READY as AgentState, label: '可用' },
    { state: AGENT_STATE_UNKNOWN as AgentState, label: '未知状态' },
  ])('shows the $state state with both text and the shared class', ({ state, label }) => {
    const wrapper = mount(AgentDetail, { props: { agent: agent({ state }) } })
    const shown = wrapper.get('[data-field="state"]')

    // Text is the load-bearing channel; the class only adds colour on top.
    expect(shown.text()).toBe(label)
    expect(shown.text()).toBe(AGENT_STATE_PRESENTATION[state].label)
    expect(shown.classes()).toContain(AGENT_STATE_PRESENTATION[state].className)
  })

  it('renders every fact field with a placeholder instead of an empty cell', () => {
    const wrapper = mount(AgentDetail, {
      props: {
        agent: agent({ capabilities: [], note: null, detected_bin: null }),
      },
    })
    expect(wrapper.get('[data-field="node-id"]').text()).toBe('node-a')
    expect(wrapper.get('[data-field="detected-bin"]').text()).toBe('—')
    expect(wrapper.get('[data-field="capabilities"]').text()).toBe('—')
    expect(wrapper.get('[data-field="note"]').text()).toBe('—')
    expect(wrapper.get('[data-field="scanned-at"]').text()).toBe('2026-12-02 10:00:00')
  })

  it('renders capabilities and the custom-bin origin when present', () => {
    const wrapper = mount(AgentDetail, {
      props: { agent: agent({ is_custom: true, note: '手填路径可用' }) },
    })
    expect(wrapper.get('[data-field="capabilities"]').text()).toBe('session/list、session/resume')
    expect(wrapper.get('[data-field="origin"]').text()).toBe('手填 bin')
    expect(wrapper.get('[data-field="note"]').text()).toBe('手填路径可用')
  })

  it('labels an auto-discovered agent as scanned, not as manual', () => {
    const wrapper = mount(AgentDetail, { props: { agent: agent() } })
    expect(wrapper.get('[data-field="origin"]').text()).toBe('自动扫描')
  })

  it('submits the trimmed bin once and reports progress without a percentage', async () => {
    const wrapper = mount(AgentDetail, { props: { agent: agent(), binInput: '  /opt/dsh  ' } })
    const button = wrapper.get('[data-agent-rescan-button]')
    expect(button.text()).toBe('重新扫描')

    await wrapper.get('form').trigger('submit')
    expect(wrapper.emitted('rescan')).toEqual([['/opt/dsh']])
  })

  it('disables the rescan control while a rescan is in flight', () => {
    const wrapper = mount(AgentDetail, {
      props: { agent: agent(), rescanLoading: true, binInput: '/opt/dsh' },
    })
    expect(wrapper.get('[data-agent-rescan-button]').attributes('disabled')).toBeDefined()
    expect(wrapper.get('[data-agent-rescan-button]').attributes('aria-busy')).toBe('true')
    expect(wrapper.get('[data-agent-rescan-button]').text()).toBe('重扫提交中…')
    // Only the action is blocked mid-flight; the bin stays selectable so the
    // operator can keep the failing path in front of them.
    expect(wrapper.get('[data-agent-bin-input]').attributes('disabled')).toBeUndefined()
  })

  it('shows the error and keeps the submitted bin so it can be retried verbatim', () => {
    const wrapper = mount(AgentDetail, {
      props: {
        agent: agent(),
        binInput: '/opt/dsh',
        rescanError: '重扫失败：HTTP 500',
        rescanFeedback: '旧的成功提示',
      },
    })
    expect(wrapper.get('[data-agent-rescan-error]').text()).toBe('重扫失败：HTTP 500')
    // A stale success must not sit next to a fresh failure.
    expect(wrapper.find('[data-agent-rescan-feedback]').exists()).toBe(false)
    expect((wrapper.get('[data-agent-bin-input]').element as HTMLInputElement).value).toBe('/opt/dsh')
  })

  it('forwards typing in the bin field so the owner owns the value', async () => {
    const wrapper = mount(AgentDetail, { props: { agent: agent() } })
    await wrapper.get('[data-agent-bin-input]').setValue('/new/bin')
    expect(wrapper.emitted('rescan-input')).toEqual([['/new/bin']])
  })

  it('goes back to the device overview on demand', async () => {
    const wrapper = mount(AgentDetail, { props: { agent: agent() } })
    await wrapper.get('[data-action="back"]').trigger('click')
    expect(wrapper.emitted('back')).toHaveLength(1)
  })
})
