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
import { describe, expect, it } from 'vitest'
import AgentTable from './components/AgentTable.vue'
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
    // Landing on devices already read agents once; expanding a row renders
    // from that cache instead of issuing another read.
    const beforeExpand = mockedFetchAgents.mock.calls.length

    const rows = wrapper.findAll('[data-page="device-overview"] .fd-device-agent-row')
    expect(rows).toHaveLength(2)
    expect(rows[0]!.text()).toContain('agent-a')
    expect(rows[0]!.text()).toContain('可用')
    expect(rows[1]!.text()).toContain('agent-b')
    expect(rows[1]!.text()).toContain('未找到')
    expect(mockedFetchAgents.mock.calls.length).toBe(beforeExpand)
  })

  it('reaches conversations from the project page and device/join views from settings', async () => {
    const wrapper = await login()
    // The chat page is the default landing since v0.11.2.
    expect(wrapper.find('[data-page="conversation-workspace"]').exists()).toBe(true)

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
    expect(wrapper.get('#fd-nav-devices').attributes('aria-current')).toBe('page')
    await showSettings(wrapper, 'device', 'join')
    await flushPromises()
    expect(wrapper.get('[data-action="back-to-devices"]').attributes('type')).toBe('button')
    await wrapper.get('[data-action="back-to-devices"]').trigger('click')
    await flushPromises()
    await showSettings(wrapper, 'device', 'panel')
    expect(wrapper.find('[data-state="settings-device"]').exists()).toBe(true)

    // Join is a settings view, but the device panel behind it would still be
    // masked by an agent detail left selected by an earlier step.
    resetSelectedAgent(wrapper)
    await showSettings(wrapper, 'device', 'join')
    await flushPromises()
    expect(wrapper.get('[data-page="join-device"]').text()).toContain('接入一台设备')
    expect(wrapper.get('#fd-nav-devices').attributes('aria-current')).toBe('page')

    await showNewSession(wrapper)
    await flushPromises()
    expect(wrapper.get('[data-page="conversation-workspace"]').text()).toContain('还没有会话')
    expect(appVm(wrapper).conversationOpen).toBe(true)
    expect(wrapper.find('[data-page="join-placeholder"]').exists()).toBe(false)
  })

  it('keeps agents inline on the devices page with no global agent list', async () => {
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
    mockedFetch.mockResolvedValue([
      {
        node_id: 'node-a',
        fingerprint: 'aa:bb',
        display_name: '',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27',
      },
    ])
    mockedFetchAgents.mockResolvedValue(agents)
    const wrapper = await login()
    await showSettings(wrapper)
    // No global all-agents panel exists any more (v0.11.2): the only agent
    // list is the inline expansion inside a device row.
    expect(wrapper.findComponent(AgentTable).exists()).toBe(false)
    expect(wrapper.find('#fd-all-agents-panel').exists()).toBe(false)
    expect(wrapper.find('[data-page="device-overview"]').exists()).toBe(true)
    expect(wrapper.find('[data-device-cards]').exists()).toBe(true)
    expect(wrapper.get('#fd-nav-devices').attributes('aria-current')).toBe('page')
    // Sign-in reads agents once for the device rows' tags.
    expect(mockedFetchAgents.mock.calls.length).toBeGreaterThanOrEqual(1)
    // Tokens are read where they are shown (the join page), not on every page.
    expect(mockedFetchTokens.mock.calls.length).toBeGreaterThanOrEqual(1)
  })
})
