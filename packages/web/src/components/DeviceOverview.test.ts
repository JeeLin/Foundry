import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import DeviceOverview from './DeviceOverview.vue'
import DeviceTable from './DeviceTable.vue'
import { AGENT_STATE_MISSING, AGENT_STATE_UNAVAILABLE } from '../agent-state'
import { DEVICE_STATUS_ONLINE, DEVICE_STATUS_OFFLINE, type DeviceView } from '../device-status'
import type { AgentView } from '../api'
import { agentFixture as agent } from '../fixtures.test-helper'
import { applyTheme, THEMES } from '../theme'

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

describe('DeviceOverview prototype-v2 alignment', () => {
  it('renders a device header with status chip, rescan-all and join', () => {
    const wrapper = mount(DeviceOverview, { props: baseProps })
    expect(wrapper.get('.fd-page__title').text()).toBe('设备')
    expect(wrapper.get('[data-device-status-chip]').text()).toBe('1 在线 · 1 离线')
    expect(wrapper.get('[data-device-rescan-all]').text()).toBe('重新扫描全部')
    expect(wrapper.get('[data-header-join]').text()).toBe('＋ 接入设备')
    expect(wrapper.findAll('[data-device-node]')).toHaveLength(2)
    expect(wrapper.text()).toContain('（未找到更多）')
  })

  it('never renders the old device table as the primary page', () => {
    const wrapper = mount(DeviceOverview, { props: baseProps })
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(false)
    expect(wrapper.find('table.fd-device-table').exists()).toBe(false)
    expect(wrapper.find('[data-page="device-overview"]').exists()).toBe(true)
  })

  it.each(THEMES)('keeps device version and phase under %s', (theme) => {
    applyTheme(theme, document.documentElement)
    const wrapper = mount(DeviceOverview, {
      props: {
        devices: [{ ...devices[0]!, node_version: '0.9.0', update_phase: 'downloading' }],
        loading: false,
      },
      attachTo: document.body,
    })
    expect(document.documentElement.dataset.theme).toBe(theme)
    expect(wrapper.get('[data-device-version]').text()).toContain('0.9.0 · 建议升级')
    expect(wrapper.get('[data-expanded-phase]').text()).toBe('下载中')
    wrapper.unmount()
    document.documentElement.removeAttribute('data-theme')
  })

  it('covers version fallbacks, unknown phase label and non-ready strip labels', () => {
    const wrapper = mount(DeviceOverview, {
      props: {
        ...baseProps,
        devices: [
          { ...devices[0]!, node_version: '0.10.0', update_phase: 'idle' },
          { ...devices[0]!, node_id: 'node-major', node_version: '1.9.0', update_phase: undefined },
          { ...devices[0]!, node_id: 'node-current', node_version: '0.11.1', update_phase: undefined },
          { ...devices[1]!, node_version: '1.2.3', update_phase: 'future-phase' },
        ],
        agents: [
          agent({ state: AGENT_STATE_UNAVAILABLE }),
          agent({ scan_id: 'scan-2', agent_id: 'ghost', state: AGENT_STATE_MISSING }),
        ],
        expandedNodeId: 'node-a',
      },
    })
    expect(wrapper.text()).toContain('0.10.0')
    expect(wrapper.text()).not.toContain('0.10.2 · 建议升级')
    expect(wrapper.text()).toContain('未知阶段：future-phase')
    expect(wrapper.text()).toContain('不可用')
  })

  it('marks only pre-0.10 versions as outdated', () => {
    const wrapper = mount(DeviceOverview, {
      props: {
        devices: [
          { ...devices[0]!, node_id: 'v-old', node_version: '0.9.9' },
          { ...devices[0]!, node_id: 'v-current', node_version: '0.10.2' },
          { ...devices[0]!, node_id: 'v-major', node_version: '1.0.0' },
        ],
        loading: false,
      },
    })
    const versions = wrapper.findAll('[data-device-version]').map((node) => node.text())
    expect(versions).toEqual([
      'node v-old · 在线 · 0.9.9 · 建议升级',
      'node v-curren · 在线 · 0.10.2',
      'node v-major · 在线 · 1.0.0',
    ])
  })

  it('renders agent cards inline under their owning device and opens chat directly', async () => {
    const wrapper = mount(DeviceOverview, {
      props: {
        ...baseProps,
        agents: [agent(), agent({ scan_id: 'scan-2', agent_id: 'other', node_id: 'node-b' })],
      },
    })
    const rows = wrapper.findAll('.fd-device-agent-row')
    expect(rows).toHaveLength(2)
    expect(rows[0]!.text()).toContain('dsh')
    expect(rows[0]!.get('[data-field="state"]').text()).toBe('可用')
    expect(rows[0]!.text()).toContain('session/list')

    const chat = rows[0]!.findAll('button').find((button) => button.text() === '在此对话 →')
    expect(chat).toBeDefined()
    await chat!.trigger('click')
    expect(wrapper.emitted('open-agent-chat')).toHaveLength(1)
    expect((wrapper.emitted('open-agent-chat')![0]![0] as AgentView).agent_id).toBe('dsh')
  })

  it('uses the prototype three-state wording and shared status classes', () => {
    const wrapper = mount(DeviceOverview, {
      props: {
        ...baseProps,
        agents: [
          agent(),
          agent({ scan_id: 'scan-2', agent_id: 'broken', state: AGENT_STATE_UNAVAILABLE }),
          agent({ scan_id: 'scan-3', agent_id: 'ghost', state: AGENT_STATE_MISSING }),
        ],
      },
    })
    const labels = wrapper.findAll('.fd-device-agent-row [data-field="state"]').map((node) => node.text())
    expect(labels).toEqual(['可用', '不可用', '未找到'])
    const classes = wrapper.findAll('.fd-device-agent-row').map((node) => node.classes().join(' '))
    expect(classes[0]).toContain('fd-agent-status--ready')
    expect(classes[1]).toContain('fd-agent-status--unavailable')
    expect(classes[2]).toContain('fd-agent-status--missing')
  })

  it('keeps the compact expanded strip for detail navigation and forwards its events', async () => {
    const wrapper = mount(DeviceOverview, {
      props: { ...baseProps, expandedNodeId: 'node-a', agents: [agent()] },
    })
    expect(wrapper.findAll('[data-agent-strip] [data-agent-id]')).toHaveLength(1)
    await wrapper.get('[data-agent-retry-button]').trigger('click')
    expect(wrapper.emitted('refresh-agents')).toEqual([['node-a']])
  })

  it('distinguishes loading, error and empty states without faking devices', () => {
    const loading = mount(DeviceOverview, { props: { ...baseProps, loading: true } })
    expect(loading.get('.fd-state-line').text()).toBe('加载中…')
    const failing = mount(DeviceOverview, { props: { ...baseProps, error: 'HTTP 500' } })
    expect(failing.get('.fd-error').text()).toBe('读取设备失败：HTTP 500')
    const empty = mount(DeviceOverview, { props: { ...baseProps, devices: [] } })
    expect(empty.get('[data-state="devices-empty"]').text()).toContain('还没有设备接入')
  })

  it('wires rescan-all and custom-bin through the owner', async () => {
    const wrapper = mount(DeviceOverview, {
      props: { ...baseProps, agents: [agent()] },
    })
    await wrapper.get('[data-device-rescan-all]').trigger('click')
    expect(wrapper.emitted('rescan-all')).toHaveLength(1)
    await wrapper.get('[data-agent-row-rescan="scan-1"]').trigger('click')
    expect(wrapper.emitted('rescan')).toEqual([[{ nodeId: 'node-a' }]])
  })

  it('covers rename cancel, join from empty state, and the inline custom-bin submit', async () => {
    const wrapper = mount(DeviceOverview, {
      props: { ...baseProps, devices: [], agents: [] },
    })
    await wrapper.get('[data-empty-join]').trigger('click')
    expect(wrapper.emitted('open-join')).toHaveLength(1)

    const withAgent = mount(DeviceOverview, {
      props: { ...baseProps, agents: [agent()] },
    })
    await withAgent.get('[data-device-rename]').trigger('click')
    await withAgent.get('[data-device-rename-input]').setValue('临时名')
    const cancel = withAgent.findAll('button').find((button) => button.text() === '取消')
    expect(cancel).toBeDefined()
    await cancel!.trigger('click')
    expect(withAgent.find('[data-device-rename-input]').exists()).toBe(false)

    await withAgent.get('[data-agent-bin-editor]').trigger('click')
    await withAgent.get('[data-agent-bin-input]').setValue('/opt/bin/custom')
    await withAgent.get('form[data-field="device-bin-form"]').trigger('submit')
    expect(withAgent.emitted('rescan')).toEqual([[{ nodeId: 'node-a', bin: '/opt/bin/custom' }]])
  })

  it('ignores a blank rename and wires the header join action', async () => {
    const wrapper = mount(DeviceOverview, { props: baseProps })
    await wrapper.get('[data-header-join]').trigger('click')
    expect(wrapper.emitted('open-join')).toHaveLength(1)
    await wrapper.get('[data-device-rename]').trigger('click')
    await wrapper.get('[data-device-rename-input]').setValue('   ')
    await wrapper.get('form.fd-device-rename').trigger('submit')
    expect(wrapper.emitted('rename')).toBeUndefined()
  })

  it('shows the readable reason for an unavailable inline agent', async () => {
    const wrapper = mount(DeviceOverview, {
      props: { ...baseProps, agents: [agent({ state: AGENT_STATE_UNAVAILABLE })] },
    })
    const reasonButton = wrapper.findAll('button').find((button) => button.text() === '看原因')
    expect(reasonButton).toBeDefined()
    await reasonButton!.trigger('click')
    expect(wrapper.text()).toContain('最新扫描原因请到 agent 详情查看')
  })
})
