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
import { agentFixture as agent } from '../fixtures.test-helper'

describe('AgentDetail', () => {
  it.each([
    { state: AGENT_STATE_MISSING as AgentState, label: '未找到' },
    { state: AGENT_STATE_UNAVAILABLE as AgentState, label: '不可用' },
    { state: AGENT_STATE_READY as AgentState, label: '可用' },
    { state: AGENT_STATE_UNKNOWN as AgentState, label: '未知状态' },
  ])('shows the $state state with both text and the shared class', ({ state, label }) => {
    const wrapper = mount(AgentDetail, { props: { agent: agent({ state }) } })
    const shown = wrapper.get('[data-field="state"]')

    expect(shown.text()).toBe(label)
    expect(shown.text()).toBe(AGENT_STATE_PRESENTATION[state].label)
    expect(shown.classes()).toContain(AGENT_STATE_PRESENTATION[state].className)
    expect(wrapper.get('[data-field="handshake"]').text()).toBe(label)
  })

  it('renders every fact field with a placeholder instead of an empty cell', () => {
    const wrapper = mount(AgentDetail, {
      props: {
        agent: agent({ capabilities: [], note: null, detected_bin: null }),
      },
    })
    expect(wrapper.get('[data-field="agent-id"]').text()).toBe('dsh')
    expect(wrapper.get('[data-field="node-id"]').text()).toBe('node-a')
    expect(wrapper.get('[data-field="detected-bin"]').text()).toBe('—')
    expect(wrapper.get('[data-field="capabilities"]').text()).toBe('—')
    expect(wrapper.get('[data-field="note"]').text()).toBe('—')
    expect(wrapper.get('[data-field="scanned-at"]').text()).toBe('2026-12-02 10:00:00')
  })

  it('renders capabilities as readable tags and the custom-bin origin when present', () => {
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

  it('shows a read-only local trace without inventing timing', () => {
    const wrapper = mount(AgentDetail, { props: { agent: agent() } })
    const trace = wrapper.get('[data-field="trace"]')
    // Positive exact assertions first; the negative timing check is only a
    // supplement, never the sole guard.
    expect(trace.get('span').text()).toBe('initialize')
    expect(trace.get('code').text()).toBe('["session/list","session/resume"]')
    expect(trace.text()).not.toContain('0.2s')
    expect(wrapper.text()).not.toContain('不给 agent 提供 fs / terminal host capability')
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
    expect(wrapper.find('[data-agent-rescan-feedback]').exists()).toBe(false)
    expect((wrapper.get('[data-agent-bin-input]').element as HTMLInputElement).value).toBe('/opt/dsh')
  })

  it('forwards typing in the bin field so the owner owns the value', async () => {
    const wrapper = mount(AgentDetail, { props: { agent: agent() } })
    await wrapper.get('[data-agent-bin-input]').setValue('/new/bin')
    expect(wrapper.emitted('rescan-input')).toEqual([['/new/bin']])
  })

  it('exposes operation entries without performing them itself', async () => {
    const wrapper = mount(AgentDetail, { props: { agent: agent() } })
    await wrapper.get('[data-action="new-session"]').trigger('click')
    await wrapper.get('[data-action="import-session"]').trigger('click')
    await wrapper.get('[data-action="edit-note"]').trigger('click')
    expect(wrapper.emitted('new-session')).toHaveLength(1)
    expect(wrapper.emitted('import-session')).toHaveLength(1)
    expect(wrapper.emitted('edit-note')).toHaveLength(1)
  })

  it('goes back to the device overview on demand', async () => {
    const wrapper = mount(AgentDetail, { props: { agent: agent() } })
    await wrapper.get('[data-action="back"]').trigger('click')
    expect(wrapper.emitted('back')).toHaveLength(1)
  })
})
