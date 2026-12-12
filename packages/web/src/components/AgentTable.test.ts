import { mount } from '@vue/test-utils'
import { describe, expect, it } from 'vitest'
import AgentTable from './AgentTable.vue'
import type { AgentView } from '../api'
import { AGENT_STATE_MISSING, AGENT_STATE_READY, AGENT_STATE_UNAVAILABLE, AGENT_STATE_UNKNOWN } from '../agent-state'

const agents: AgentView[] = [
  {
    scan_id: 'scan-ready',
    node_id: 'node-a',
    agent_id: 'agent-ready',
    state: AGENT_STATE_READY,
    capabilities: ['session/list', 'session/resume'],
    note: null,
    detected_bin: '/usr/bin/ready',
    is_custom: false,
    scanned_at: '2026-11-28T01:02:03.000Z',
  },
  {
    scan_id: 'scan-missing',
    node_id: 'node-a',
    agent_id: 'agent-missing',
    state: AGENT_STATE_MISSING,
    capabilities: [],
    note: '编译内扫描未命中',
    detected_bin: null,
    is_custom: true,
    scanned_at: '—',
  },
  {
    scan_id: 'scan-unavailable',
    node_id: 'node-a',
    agent_id: 'agent-unavailable',
    state: AGENT_STATE_UNAVAILABLE,
    capabilities: ['session/list'],
    note: 'initialize 握手超时',
    detected_bin: '/opt/bin/unavailable',
    is_custom: true,
    scanned_at: '2026-11-28T01:02:04.000Z',
  },
  {
    scan_id: 'scan-unknown',
    node_id: 'node-a',
    agent_id: 'agent-unknown',
    state: AGENT_STATE_UNKNOWN,
    capabilities: [],
    note: null,
    detected_bin: null,
    is_custom: false,
    scanned_at: '2026-11-28T01:02:05.000Z',
  },
]

describe('AgentTable', () => {
  it('scopes the panel to its node and keeps an empty bin input by default', () => {
    const wrapper = mount(AgentTable, {
      props: { agents: [], loading: false, nodeId: 'node-a' },
    })
    expect(wrapper.get('[data-agent-panel]').attributes('aria-label')).toBe('node-a 的 agent')
    expect((wrapper.get('[data-agent-bin-input]').element as HTMLInputElement).value).toBe('')
  })

  it('renders an error state from an absent rescan feedback without duplicate status', () => {
    const wrapper = mount(AgentTable, {
      props: { agents: [], loading: false, nodeId: 'node-a', rescanning: false },
    })
    expect(wrapper.find('[data-agent-rescan-feedback]').exists()).toBe(false)
  })

  it('renders all agent states with explicit classes, labels, and state dots', () => {
    const wrapper = mount(AgentTable, {
      props: { agents, loading: false, nodeId: 'node-a' },
    })
    const rows = wrapper.findAll('.fd-agent-table tbody tr')
    expect(rows).toHaveLength(4)
    expect(rows.map((row) => row.find('.fd-status').classes())).toEqual([
      expect.arrayContaining(['fd-status', 'fd-agent-status--ready']),
      expect.arrayContaining(['fd-status', 'fd-agent-status--missing']),
      expect.arrayContaining(['fd-status', 'fd-agent-status--unavailable']),
      expect.arrayContaining(['fd-status', 'fd-agent-status--unknown']),
    ])
    expect(rows.map((row) => row.find('.fd-status').text())).toEqual(['可用', '未找到', '不可用', '未知状态'])
    expect(wrapper.findAll('.fd-status-dot[aria-hidden="true"]')).toHaveLength(4)
  })

  it('renders capabilities, notes, detected bins, and timestamps without hiding missing data', () => {
    const wrapper = mount(AgentTable, {
      props: { agents, loading: false, nodeId: 'node-a' },
    })
    const rows = wrapper.findAll('.fd-agent-table tbody tr')
    expect(rows[0]?.findAll('td').map((cell) => cell.text())).toEqual([
      'node-a',
      'agent-ready',
      '可用',
      '/usr/bin/ready',
      '—',
      'session/list、session/resume',
      '2026-11-28T01:02:03.000Z',
      '重扫',
    ])
    expect(rows[1]?.text()).toContain('编译内扫描未命中')
    expect(rows[1]?.text()).toContain('手填')
    expect(rows[1]?.text()).toContain('—')
    expect(rows[2]?.text()).toContain('initialize 握手超时')
    expect(rows[3]?.text()).toContain('未知状态')
  })

  it('names the owning device in a dedicated column so the Hub-wide list stays readable', () => {
    const crossDevice: AgentView[] = [
      agents[0]!,
      { ...agents[1]!, node_id: 'node-b', scan_id: 'scan-other' },
    ]
    const wrapper = mount(AgentTable, {
      props: { agents: crossDevice, loading: false, nodeId: '所有设备' },
    })
    expect(wrapper.findAll('th').map((header) => header.text())).toEqual([
      '归属设备',
      'agent ID',
      '状态',
      '检测到的 bin',
      '备注',
      '能力',
      '扫描时间',
      '操作',
    ])
    expect(wrapper.findAll('.fd-agent-table tbody tr').map((row) => row.findAll('td')[0]?.text())).toEqual([
      'node-a',
      'node-b',
    ])
  })

  it('rescans the row own node on the all-agents page', async () => {
    const wrapper = mount(AgentTable, {
      props: { agents: [agents[0]!], loading: false, nodeId: '所有设备' },
    })
    await wrapper.get('[data-agent-row-rescan]').trigger('click')
    // The scope label is not a device; the row is.
    expect(wrapper.emitted('rescan')).toEqual([[{ nodeId: 'node-a' }]])
  })

  it('rescans the panel node from the toolbar, which has no row to borrow from', async () => {
    const wrapper = mount(AgentTable, {
      props: { agents: [], loading: false, nodeId: 'node-a' },
    })
    await wrapper.get('[data-agent-rescan-button]').trigger('click')
    expect(wrapper.emitted('rescan')).toEqual([[{ nodeId: 'node-a' }]])
  })

  it('keeps the row action disabled while a rescan is in flight', () => {
    const wrapper = mount(AgentTable, {
      props: { agents: [agents[0]!], loading: false, nodeId: 'node-a', rescanning: true },
    })
    expect(wrapper.get('[data-agent-row-rescan]').attributes('disabled')).toBeDefined()
    expect(wrapper.get('[data-agent-row-rescan]').attributes('aria-label')).toBe('重扫 agent-ready @ node-a')
  })

  it('shows an empty state and a loading state without a table', () => {
    const empty = mount(AgentTable, {
      props: { agents: [], loading: false, nodeId: 'node-a' },
    })
    expect(empty.get('[data-state="agent-list-empty"]').text()).toBe('还没有 agent')
    expect(empty.find('table').exists()).toBe(false)

    const loading = mount(AgentTable, {
      props: { agents, loading: true, nodeId: 'node-a' },
    })
    expect(loading.get('.fd-empty').text()).toBe('加载中…')
    expect(loading.find('table').exists()).toBe(false)
  })

  it('shows a readable error and emits retry from the error block', async () => {
    const wrapper = mount(AgentTable, {
      props: { agents: [], loading: false, error: 'HTTP 500', nodeId: 'node-a' },
    })
    const block = wrapper.get('.fd-error-block')
    expect(wrapper.find('.fd-error-block').exists()).toBe(true)
    expect(block.get('[role="alert"]').attributes('role')).toBe('alert')
    expect(block.get('[role="alert"]').text()).toBe('读取 agent 失败：HTTP 500')
    expect(wrapper.get('[role="alert"]').text()).toBe('读取 agent 失败：HTTP 500')
    const retry = wrapper.get('[data-agent-retry-button]')
    expect(retry.text()).toBe('重试')
    await retry.trigger('click')
    expect(wrapper.emitted('retry')).toEqual([[]])
  })

  it('emits a compiled-in rescan payload for an empty bin input', async () => {
    const wrapper = mount(AgentTable, {
      props: { agents, loading: false, nodeId: 'node-a' },
    })
    await wrapper.get('[data-agent-rescan-button]').trigger('click')
    expect(wrapper.emitted('rescan')).toEqual([[{ nodeId: 'node-a' }]])
  })

  it('emits a trimmed manual-bin rescan payload from the local bin field', async () => {
    const wrapper = mount(AgentTable, {
      props: { agents: [], loading: false, nodeId: 'node-b' },
    })
    const input = wrapper.get('[data-agent-bin-input]')
    ;(input.element as HTMLInputElement).value = '  /opt/bin/custom  '
    await input.trigger('input')
    await wrapper.get('[data-agent-rescan-button]').trigger('click')
    expect(wrapper.emitted('rescan')).toEqual([
      [{ nodeId: 'node-b', bin: '/opt/bin/custom' }],
    ])
  })

  it('disables the controls while a rescan is in flight and shows visible feedback', () => {
    const wrapper = mount(AgentTable, {
      props: {
        agents,
        loading: false,
        nodeId: 'node-a',
        rescanning: true,
        rescanFeedback: '重扫提交中…',
      },
    })
    const input = wrapper.get('[data-agent-bin-input]')
    const button = wrapper.get('[data-agent-rescan-button]')
    expect((input.element as HTMLInputElement).disabled).toBe(true)
    expect((button.element as HTMLButtonElement).disabled).toBe(true)
    expect(button.attributes('aria-busy')).toBe('true')
    expect(wrapper.get('[data-agent-rescan-feedback]').text()).toBe('重扫提交中…')
  })

  it('treats a non-boolean rescanning prop as idle', async () => {
    const wrapper = mount(AgentTable, {
      props: {
        agents,
        loading: false,
        nodeId: 'node-a',
        rescanning: undefined,
      },
    })
    const button = wrapper.get('[data-agent-rescan-button]')
    expect((button.element as HTMLButtonElement).disabled).toBe(false)
    expect(button.attributes('aria-busy')).toBe('false')
    await button.trigger('click')
    expect(wrapper.emitted('rescan')).toEqual([[{ nodeId: 'node-a' }]])
  })

  it('does not emit a rescan while one is already in flight', async () => {
    const wrapper = mount(AgentTable, {
      props: { agents, loading: false, nodeId: 'node-a', rescanning: true },
    })
    // Dispatch on the DOM directly: Vue Test Utils skips `trigger` on a
    // disabled element, so this proves the function guard, not the template.
    ;(wrapper.get('[data-agent-rescan-button]').element as HTMLButtonElement).disabled = false
    ;(wrapper.get('[data-agent-row-rescan]').element as HTMLButtonElement).disabled = false
    await wrapper.get('[data-agent-rescan-button]').trigger('click')
    await wrapper.get('[data-agent-row-rescan]').trigger('click')
    expect(wrapper.emitted('rescan')).toBeUndefined()
  })
})
