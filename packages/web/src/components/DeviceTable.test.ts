import { afterEach, describe, expect, it } from 'vitest'
import { mount, type VueWrapper } from '@vue/test-utils'
import DeviceTable from './DeviceTable.vue'
import { DEVICE_STATUS_ONLINE, type DeviceView } from '../device-status'
import { THEMES, type Theme } from '../theme'

const baseDevice: DeviceView = {
  node_id: 'node-a',
  fingerprint: 'aa:bb',
  display_name: '工作台',
  status: DEVICE_STATUS_ONLINE,
  last_heartbeat: '刚刚',
  created_at: '2026-12-01',
}

const mounted: VueWrapper[] = []

function mountTable(
  devices: DeviceView[],
  options: { theme?: Theme, expandedNodeId?: string } = {},
): VueWrapper {
  if (options.theme !== undefined) {
    document.documentElement.dataset.theme = options.theme
  }
  const wrapper = mount(DeviceTable, {
    props: {
      devices,
      loading: false,
      expandedNodeId: options.expandedNodeId,
    },
    attachTo: document.body,
  })
  mounted.push(wrapper)
  return wrapper
}

afterEach(() => {
  while (mounted.length > 0) {
    mounted.pop()?.unmount()
  }
  document.documentElement.removeAttribute('data-theme')
})

describe('DeviceTable node metadata', () => {
  it('renders the node version as read-only text and a dash when absent', () => {
    const wrapper = mountTable([
      { ...baseDevice, node_id: 'node-versioned', node_version: '0.9.0' },
      { ...baseDevice, node_id: 'node-legacy' },
    ])

    expect(wrapper.findAll('[data-device-version]').map((node) => node.text())).toEqual([
      '0.9.0 · 建议升级',
      '—',
    ])
    expect(wrapper.findAll('[data-device-version]').every((node) => node.element.tagName === 'CODE'))
      .toBe(true)
  })

  it('maps every documented discrete update phase to a read-only badge', () => {
    const phases = [
      ['requested', '检查更新中', 'fd-update-phase--active'],
      ['downloading', '下载中', 'fd-update-phase--active'],
      ['verifying', '校验中', 'fd-update-phase--active'],
      ['replacing', '替换中', 'fd-update-phase--active'],
      ['committed', '已是最新', 'fd-update-phase--committed'],
      ['rolling_back', '回滚中', 'fd-update-phase--rollback'],
      ['rolled_back', '已回滚', 'fd-update-phase--rollback'],
      ['failed', '更新失败', 'fd-update-phase--error'],
      ['error', '错误', 'fd-update-phase--error'],
    ] as const
    const wrapper = mountTable(
      phases.map(([phase], index) => ({
        ...baseDevice,
        node_id: `node-${index}`,
        update_phase: phase,
      })),
    )

    const badges = wrapper.findAll('[data-update-phase]')
    expect(badges.map((badge) => badge.text())).toEqual(phases.map(([, label]) => label))
    expect(badges.map((badge) => badge.classes())).toEqual(
      phases.map(([, , className]) => ['fd-update-phase', className]),
    )
    expect(wrapper.findAll('thead th').map((cell) => cell.text())).toContain('更新阶段')
  })

  it('hides idle and missing phases, but names an unknown phase without blanking', () => {
    const wrapper = mountTable([
      { ...baseDevice, node_id: 'node-idle', update_phase: 'idle' },
      { ...baseDevice, node_id: 'node-missing' },
      { ...baseDevice, node_id: 'node-unknown', update_phase: 'paused' },
    ])

    expect(wrapper.findAll('[data-update-phase]').map((badge) => badge.text())).toEqual([
      '未知阶段：paused',
    ])
    expect(wrapper.get('[data-update-phase]').classes()).toContain('fd-update-phase--unknown')
  })

  it('never renders a progress bar for an in-flight update', () => {
    const wrapper = mountTable([
      { ...baseDevice, node_version: '0.8.0', update_phase: 'downloading' },
    ])

    expect(wrapper.find('[role="progressbar"]').exists()).toBe(false)
    expect(wrapper.find('progress').exists()).toBe(false)
    expect(wrapper.text()).not.toMatch(/\d+\s*%/)
  })

  it.each(THEMES)('renders version and phase badge under the %s theme', (theme) => {
    const wrapper = mountTable(
      [{ ...baseDevice, node_version: '0.9.0', update_phase: 'verifying' }],
      { theme },
    )

    expect(document.documentElement.dataset.theme).toBe(theme)
    expect(wrapper.get('[data-device-version]').text()).toBe('0.9.0 · 建议升级')
    expect(wrapper.get('[data-update-phase]').text()).toBe('校验中')
    expect(wrapper.get('[data-update-phase]').classes()).toContain('fd-update-phase--active')
  })

  it('shows the same metadata in the expanded row without a hand-maintained field list', () => {
    const wrapper = mountTable(
      [
        { ...baseDevice, node_id: 'node-a', node_version: '0.9.0', update_phase: 'downloading' },
        { ...baseDevice, node_id: 'node-b', node_version: '0.8.0', update_phase: 'idle' },
      ],
      { expandedNodeId: 'node-b' },
    )

    const expanded = wrapper.get('[data-expanded-version]').element.closest('td')
    expect(expanded?.getAttribute('colspan')).toBe('8')
    expect(wrapper.findAll('[data-expanded-version]').map((node) => node.text())).toEqual(['0.8.0 · 建议升级'])
    expect(wrapper.findAll('[data-expanded-phase]').map((node) => node.text())).toEqual(['—'])

    wrapper.unmount()
    mounted.length = 0
    const withPhase = mountTable(
      [{ ...baseDevice, node_id: 'node-a', node_version: '0.9.0', update_phase: 'committed' }],
      { expandedNodeId: 'node-a' },
    )
    expect(withPhase.get('[data-expanded-version]').text()).toBe('0.9.0 · 建议升级')
    expect(withPhase.get('[data-expanded-phase]').text()).toBe('已是最新')
    expect(withPhase.get('[data-expanded-phase]').classes()).toContain('fd-update-phase--committed')
  })
})

describe('DeviceTable outdated node version', () => {
  it('marks a node older than the Hub as outdated without inventing progress', () => {
    const wrapper = mountTable([
      { ...baseDevice, node_id: 'node-old', node_version: '0.9.2' },
      { ...baseDevice, node_id: 'node-current', node_version: '0.10.0' },
      { ...baseDevice, node_id: 'node-unknown' },
    ], { expandedNodeId: 'node-old' })

    expect(wrapper.findAll('[data-device-version]').map((node) => node.text())).toEqual([
      '0.9.2 · 建议升级',
      '0.10.0',
      '—',
    ])
    const old = wrapper.get('[data-device-version]')
    expect(old.classes()).toContain('fd-version-tag--outdated')
    expect(old.attributes('title')).toContain('旧版 fdnode')
    expect(wrapper.get('[data-expanded-version]').text()).toBe('0.9.2 · 建议升级')
    expect(wrapper.text()).not.toContain('%')
  })

  it('compares different major versions and treats a missing minor component as zero', () => {
    const wrapper = mountTable(
      [
        { ...baseDevice, node_id: 'node-major', node_version: '1' },
        { ...baseDevice, node_id: 'node-short', node_version: '0.10' },
        { ...baseDevice, node_id: 'node-weird', node_version: '0.9' },
      ],
      { expandedNodeId: 'node-major' },
    )
    expect(wrapper.findAll('[data-device-version]').map((node) => node.text())).toEqual([
      '1',
      '0.10',
      '0.9 · 建议升级',
    ])
    expect(wrapper.get('[data-device-version]').classes()).toContain('fd-version-tag--current')
  })
})
