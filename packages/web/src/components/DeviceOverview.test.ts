import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import DeviceOverview from './DeviceOverview.vue'
import DeviceTable from './DeviceTable.vue'
import { AGENT_STATE_MISSING, AGENT_STATE_UNAVAILABLE } from '../agent-state'
import { DEVICE_STATUS_ONLINE, DEVICE_STATUS_OFFLINE, type DeviceView } from '../device-status'
import type { AgentView } from '../api'
import { agentFixture as agent } from '../fixtures.test-helper'
import { THEMES } from '../theme'

const devices: DeviceView[] = [
  {
    node_id: 'node-a',
    display_name: 'mac-mini',
    fingerprint: 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
    status: DEVICE_STATUS_ONLINE,
    last_heartbeat: '刚刚',
    created_at: '2026-12-01 09:00:00',
  },
  {
    node_id: 'node-b',
    display_name: '',
    fingerprint: 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
    status: DEVICE_STATUS_OFFLINE,
    last_heartbeat: '3 小时前',
    created_at: '2026-12-01 10:00:00',
  },
]

const baseProps = { devices, loading: false }

describe('DeviceOverview', () => {
  it('renders the shared device table rather than a second implementation', () => {
    const wrapper = mount(DeviceOverview, { props: baseProps })
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(true)
    expect(wrapper.find('[data-page="device-overview"]').exists()).toBe(true)
  })

  it.each(THEMES)('forwards version and phase to the expanded row under %s', (theme) => {
    document.documentElement.dataset.theme = theme
    const wrapper = mount(DeviceOverview, {
      props: {
        devices: [{ ...devices[0]!, node_version: '0.9.0', update_phase: 'downloading' }],
        loading: false,
        expandedNodeId: 'node-a',
      },
      attachTo: document.body,
    })

    expect(document.documentElement.dataset.theme).toBe(theme)
    expect(wrapper.get('[data-device-version]').text()).toBe('0.9.0 · 建议升级')
    expect(wrapper.get('[data-update-phase]').text()).toBe('下载中')
    expect(wrapper.get('[data-expanded-version]').text()).toBe('0.9.0 · 建议升级')
    expect(wrapper.get('[data-expanded-phase]').text()).toBe('下载中')
    wrapper.unmount()
    document.documentElement.removeAttribute('data-theme')
  })

  it('hides the agent strip until a device is expanded', () => {
    const wrapper = mount(DeviceOverview, { props: baseProps })
    expect(wrapper.find('[data-agent-strip]').exists()).toBe(false)
  })

  it('lists only the expanded device agents and opens one on click', async () => {
    const wrapper = mount(DeviceOverview, {
      props: {
        ...baseProps,
        expandedNodeId: 'node-a',
        agents: [agent(), agent({ scan_id: 'scan-2', agent_id: 'other', node_id: 'node-b' })],
      },
    })
    const items = wrapper.findAll('[data-agent-id]')
    expect(items).toHaveLength(1)
    expect(items[0]!.attributes('data-agent-id')).toBe('dsh')
    expect(items[0]!.get('[data-field="state"]').text()).toBe('可用')

    await items[0]!.trigger('click')
    expect(wrapper.emitted('open-agent')).toHaveLength(1)
    expect((wrapper.emitted('open-agent')![0]![0] as AgentView).agent_id).toBe('dsh')
  })

  it('shows one state label per agent with the shared class', () => {
    const wrapper = mount(DeviceOverview, {
      props: {
        ...baseProps,
        expandedNodeId: 'node-a',
        agents: [
          agent(),
          agent({ scan_id: 'scan-2', agent_id: 'broken', state: AGENT_STATE_UNAVAILABLE }),
          agent({ scan_id: 'scan-3', agent_id: 'ghost', state: AGENT_STATE_MISSING }),
        ],
      },
    })
    const labels = wrapper.findAll('[data-field="state"]').map((node) => node.text())
    expect(labels).toEqual(['可用', '不可用', '未找到'])
    const classes = wrapper.findAll('[data-agent-id]').map((node) => node.classes().join(' '))
    expect(classes[0]).toContain('fd-agent-status--ready')
    expect(classes[1]).toContain('fd-agent-status--unavailable')
    expect(classes[2]).toContain('fd-agent-status--missing')
  })

  it('distinguishes loading, error and an empty device, without pretending', () => {
    const loading = mount(DeviceOverview, {
      props: { ...baseProps, expandedNodeId: 'node-a', agentsLoading: true },
    })
    expect(loading.get('[data-state="agents-loading"]').text()).toBe('正在读取 agent…')

    const failing = mount(DeviceOverview, {
      props: { ...baseProps, expandedNodeId: 'node-a', agentsError: 'HTTP 500' },
    })
    expect(failing.get('.fd-error').text()).toBe('读取 agent 失败：HTTP 500')

    const empty = mount(DeviceOverview, {
      props: { ...baseProps, expandedNodeId: 'node-a', agents: [] },
    })
    expect(empty.get('[data-state="agents-empty"]').text()).toBe('这台设备上还没有发现 agent')
    expect(empty.findAll('[data-agent-id]')).toHaveLength(0)
  })

  it('forwards the table events unchanged', async () => {
    const wrapper = mount(DeviceOverview, { props: baseProps })
    const table = wrapper.findComponent(DeviceTable)

    table.vm.$emit('toggle-agents', 'node-a')
    table.vm.$emit('refresh-agents', 'node-a')
    table.vm.$emit('rescan', { nodeId: 'node-a', bin: '/opt/dsh' })
    table.vm.$emit('rename', { nodeId: 'node-a', displayName: 'mac' })
    table.vm.$emit('retry')
    table.vm.$emit('open-join')
    await wrapper.vm.$nextTick()

    expect(wrapper.emitted('toggle-agents')).toEqual([['node-a']])
    expect(wrapper.emitted('refresh-agents')).toEqual([['node-a']])
    expect(wrapper.emitted('rescan')).toEqual([[{ nodeId: 'node-a', bin: '/opt/dsh' }]])
    expect(wrapper.emitted('rename')).toEqual([[{ nodeId: 'node-a', displayName: 'mac' }]])
    expect(wrapper.emitted('retry')).toHaveLength(1)
    expect(wrapper.emitted('open-join')).toHaveLength(1)
  })
})
