import {
  registerAppTestReset,
  mockedFetch,
  mockedFetchAgents,
  mockedFetchTokens,
  showSettings,
  appVm,
  resetSelectedAgent,
  login,
  showNewSession,
} from './App.test-support'

import { flushPromises } from '@vue/test-utils'
import { describe, expect, it, vi } from 'vitest'
import AgentTable from './components/AgentTable.vue'
import DeviceTable from './components/DeviceTable.vue'
import ProjectPage from './components/ProjectPage.vue'
import type { AgentView } from './api'
import { DEVICE_STATUS_OFFLINE, DEVICE_STATUS_ONLINE } from './device-status'
import { AGENT_STATE_MISSING, AGENT_STATE_READY } from './agent-state'

registerAppTestReset()

describe('App', () => {
  it('loads Hub agents once when an online device panel is expanded and filters by node_id', async () => {
    // Settings owns the device panel; the default page is the project page.
    const agents: AgentView[] = [
      {
        scan_id: 'scan-a',
        node_id: 'node-a',
        agent_id: 'agent-a',
        state: AGENT_STATE_READY,
        capabilities: ['session/list'],
        note: null,
        detected_bin: '/usr/bin/a',
        is_custom: false,
        scanned_at: '2026-11-28T01:02:03.000Z',
      },
      {
        scan_id: 'scan-b',
        node_id: 'node-b',
        agent_id: 'agent-b',
        state: AGENT_STATE_MISSING,
        capabilities: [],
        note: null,
        detected_bin: null,
        is_custom: false,
        scanned_at: '2026-11-28T01:02:04.000Z',
      },
    ]
    mockedFetch.mockResolvedValue([
      {
        node_id: 'node-a',
        fingerprint: 'aa:bb',
        display_name: '',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27',
      },
      {
        node_id: 'node-b',
        fingerprint: 'cc:dd',
        display_name: '',
        status: DEVICE_STATUS_OFFLINE,
        last_heartbeat: '—',
        created_at: '2026-11-27',
      },
    ])
    mockedFetchAgents.mockResolvedValue(agents)
    const wrapper = await login()
    await showSettings(wrapper)
    // Sign-in and the settings landing already read the agent list; what this
    // case pins is that expanding a row and collapsing it make no extra read.
    const beforeExpand = mockedFetchAgents.mock.calls.length

    const toggle = wrapper.get('button[aria-controls="fd-agents-node-a"]')
    expect(toggle.text()).toBe('查看 agent')
    await toggle.trigger('click')
    await vi.waitFor(() => expect(mockedFetchAgents.mock.calls.length).toBe(beforeExpand + 1))
    // The single-device list comes from the Hub's whole list, filtered here.
    expect(mockedFetchAgents).toHaveBeenLastCalledWith()

    const panel = wrapper.getComponent(AgentTable)
    expect(panel.props('nodeId')).toBe('node-a')
    expect(panel.props('agents')).toEqual([agents[0]])
    expect(panel.text()).toContain('agent-a')
    expect(panel.text()).not.toContain('agent-b')
    expect(wrapper.findAll('button[aria-controls="fd-agents-node-b"]')).toHaveLength(0)

    await wrapper.get('button[aria-controls="fd-agents-node-a"]').trigger('click')
    expect(wrapper.findComponent(AgentTable).exists()).toBe(false)
    // Collapsing reuses the expanded rows; it must not trigger another read.
    expect(mockedFetchAgents.mock.calls.length).toBe(beforeExpand + 1)
  })

  it('reaches conversations from the project page and device/join views from settings', async () => {
    const wrapper = await login()
    expect(wrapper.find('[data-page="conversation-workspace"]').exists()).toBe(false)

    await showNewSession(wrapper)
    await flushPromises()
    expect(wrapper.get('[data-page="conversation-workspace"]').text()).toContain('还没有会话')
    expect(appVm(wrapper).conversationOpen).toBe(true)
    expect(wrapper.findComponent(ProjectPage).exists()).toBe(false)

    // The empty-state guide moves management into the settings page. That
    // entry now opens the agent section of settings ("去设备概览" = agent list),
    // so return to the device section through the settings tab, as a user would.
    // The guide also has a "新建会话" button first; pick the browse entry by
    // its data attribute so the click target stays the settings entry.
    await wrapper.get('[data-state="no-session"] [data-empty-browse]').trigger('click')
    await flushPromises()
    expect(wrapper.get('#fd-nav-settings').attributes('aria-current')).toBe('page')
    await wrapper.get('#fd-settings-device').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-state="settings-device"]').exists()).toBe(true)
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(true)

    // Join is a settings view, but the device panel behind it would still be
    // masked by an agent detail left selected by an earlier step.
    resetSelectedAgent(wrapper)
    await showSettings(wrapper, 'device', 'join')
    await flushPromises()
    expect(wrapper.get('[data-page="join-device"]').text()).toContain('接入一台设备')
    expect(wrapper.get('#fd-nav-settings').attributes('aria-current')).toBe('page')
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(false)
    expect(wrapper.find('#fd-settings-device').attributes('aria-current')).toBe('true')

    await showNewSession(wrapper)
    await flushPromises()
    expect(wrapper.get('[data-page="conversation-workspace"]').text()).toContain('还没有会话')
    expect(appVm(wrapper).conversationOpen).toBe(true)
    expect(wrapper.find('[data-page="join-placeholder"]').exists()).toBe(false)
  })

  it('offers a page-level agent list after login and can return to devices', async () => {
    const agents: AgentView[] = [
      {
        scan_id: 'scan-a',
        node_id: 'node-a',
        agent_id: 'agent-a',
        state: AGENT_STATE_READY,
        capabilities: [],
        note: null,
        detected_bin: null,
        is_custom: false,
        scanned_at: '2026-11-28T01:02:03.000Z',
      },
      {
        scan_id: 'scan-b',
        node_id: 'node-b',
        agent_id: 'agent-b',
        state: AGENT_STATE_MISSING,
        capabilities: [],
        note: null,
        detected_bin: null,
        is_custom: false,
        scanned_at: '2026-11-28T01:02:04.000Z',
      },
    ]
    mockedFetchAgents.mockResolvedValue(agents)
    const wrapper = await login()
    await showSettings(wrapper)
    expect(wrapper.findComponent(AgentTable).exists()).toBe(false)

    // Sign-in already read the agent list; clicking the tab must add exactly
    // one fresh read rather than leaving the panel on stale rows.
    const beforeAgentTab = mockedFetchAgents.mock.calls.length
    await wrapper.get('#fd-settings-agent').trigger('click')
    await vi.waitFor(() => expect(mockedFetchAgents.mock.calls.length).toBe(beforeAgentTab + 1))
    const panel = wrapper.getComponent(AgentTable)
    expect(panel.props('nodeId')).toBe('所有设备')
    expect(panel.props('agents')).toEqual(agents)
    expect(panel.text()).toContain('agent-a')
    expect(panel.text()).toContain('agent-b')
    expect(wrapper.find('[data-page="device-overview"]').exists()).toBe(false)
    expect(wrapper.get('#fd-settings-agent').attributes('aria-current')).toBe('true')
    expect(wrapper.get('#fd-nav-settings').attributes('aria-current')).toBe('page')

    resetSelectedAgent(wrapper)
    await showSettings(wrapper, 'device')
    await flushPromises()
    expect(wrapper.find('[data-page="device-overview"]').exists()).toBe(true)
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(true)
    expect(wrapper.findComponent(AgentTable).exists()).toBe(false)
    // Sign-in reads agents once for the device overview's per-node rows.
    expect(mockedFetchAgents.mock.calls.length).toBeGreaterThanOrEqual(1)
    // Tokens are read where they are shown (the join page), not on every page.
    expect(mockedFetchTokens.mock.calls.length).toBeGreaterThanOrEqual(1)
  })
})
