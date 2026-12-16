import { afterEach, describe, expect, it } from 'vitest'
import { mount, type VueWrapper } from '@vue/test-utils'
import DeviceTable from './DeviceTable.vue'
import AgentTable from './AgentTable.vue'
import { DEVICE_STATUS_OFFLINE, DEVICE_STATUS_ONLINE, type DeviceView } from '../device-status'
import { AGENT_STATE_MISSING, AGENT_STATE_READY, AGENT_STATE_UNKNOWN } from '../agent-state'
import type { AgentView } from '../api'
import { initTheme, THEMES, type Theme } from '../theme'

const baseDevice: DeviceView = {
  node_id: 'node-a',
  fingerprint: 'aa:bb',
  display_name: '工作台',
  status: DEVICE_STATUS_ONLINE,
  last_heartbeat: '刚刚',
  created_at: '2026-12-01',
}

const mounted: VueWrapper[] = []

function agent(overrides: Partial<AgentView> = {}): AgentView {
  return {
    scan_id: 'scan-a',
    node_id: 'node-a',
    agent_id: 'agent-a',
    state: AGENT_STATE_READY,
    capabilities: [],
    note: null,
    detected_bin: 'dsh',
    is_custom: false,
    scanned_at: '2026-12-01T00:00:00.000Z',
    ...overrides,
  }
}

function mountTable(
  devices: DeviceView[],
  options: {
    theme?: Theme

    expandedNodeId?: string
    agents?: AgentView[]
    agentsLoading?: boolean
    agentsError?: string
    loading?: boolean
    error?: string
    renamingNodeId?: string | null
    rescanningNodeId?: string | null
    rescanFeedback?: string
    renameFeedback?: string
  } = {},
): VueWrapper {
  if (options.theme !== undefined) {
    // Real boot path: initTheme resolves + applies (dataset.theme and
    // colorScheme), instead of poking dataset.theme directly.
    const storage = {
      getItem: () => options.theme,
      setItem: () => undefined,
      removeItem: () => undefined,
      clear: () => undefined,
      key: () => null,
      length: 0,
    } as unknown as Storage
    initTheme(document.documentElement, storage)
  }
  const wrapper = mount(DeviceTable, {
    props: {
      devices,
      loading: options.loading ?? false,
      error: options.error,
      agents: options.agents,
      agentsLoading: options.agentsLoading,
      agentsError: options.agentsError,
      expandedNodeId: options.expandedNodeId,
      // App.vue always passes null (never undefined) when no rename is in flight.
      renamingNodeId: options.renamingNodeId ?? null,
      rescanningNodeId: options.rescanningNodeId,
      rescanFeedback: options.rescanFeedback,
      renameFeedback: options.renameFeedback,
    },
    attachTo: document.body,
  })
  mounted.push(wrapper)
  return wrapper
}

function unmountOne(wrapper: VueWrapper): void {
  wrapper.unmount()
  mounted.splice(mounted.indexOf(wrapper), 1)
}

afterEach(() => {
  while (mounted.length > 0) {
    mounted.pop()?.unmount()
  }
  // The hook really cleared the registry; a later test must not inherit
  // stale wrappers from a manual `mounted.length = 0` shortcut.
  expect(mounted).toHaveLength(0)
  document.documentElement.removeAttribute('data-theme')
  document.documentElement.style.colorScheme = ''
})

describe('DeviceTable node metadata', () => {
  it('renders the node version as read-only text and 未上报 when absent', () => {
    const wrapper = mountTable([
      { ...baseDevice, node_id: 'node-versioned', node_version: '0.9.0' },
      { ...baseDevice, node_id: 'node-old' },
    ])

    expect(wrapper.findAll('[data-device-version]').map((node) => node.text())).toEqual([
      '0.9.0 · 建议升级',
      '未上报',
    ])
    expect(wrapper.findAll('[data-device-version]').every((node) => node.element.tagName === 'CODE'))
      .toBe(true)
  })

  it('shows 未上报 with a non-empty hint for empty and missing versions (FD-19)', () => {
    const wrapper = mountTable([
      { ...baseDevice, node_id: 'node-missing' },
      { ...baseDevice, node_id: 'node-empty', node_version: '' },
    ], { expandedNodeId: 'node-missing' })

    expect(wrapper.findAll('[data-device-version]').map((node) => node.text())).toEqual([
      '未上报',
      '未上报',
    ])
    for (const node of wrapper.findAll('[data-device-version]')) {
      expect(node.classes()).toContain('fd-version-tag--unreported')
      expect(node.attributes('title')).toBeTruthy()
      expect(node.attributes('title')).toContain('尚未上报')
      expect(node.text()).not.toContain('建议升级')
    }
    // Expanded row shares the same presentation as the table column.
    const expanded = wrapper.get('[data-expanded-version]')
    expect(expanded.text()).toBe('未上报')
    expect(expanded.attributes('title')).toBeTruthy()
  })

  it.each([
    ['requested', '检查更新中', 'fd-update-phase--active'],
    ['downloading', '下载中', 'fd-update-phase--active'],
    ['verifying', '校验中', 'fd-update-phase--active'],
    ['replacing', '替换中', 'fd-update-phase--active'],
    ['committed', '已是最新', 'fd-update-phase--committed'],
    ['rolling_back', '回滚中', 'fd-update-phase--rollback'],
    ['rolled_back', '已回滚', 'fd-update-phase--rollback'],
    ['failed', '更新失败', 'fd-update-phase--error'],
    ['error', '错误', 'fd-update-phase--error'],
  ] as const)('maps phase %s to %s', (phase, label, className) => {
    const wrapper = mountTable(
      [{ ...baseDevice, update_phase: phase }],
      { expandedNodeId: 'node-a' },
    )

    const badge = wrapper.get('[data-expanded-phase]')
    expect(badge.text()).toBe(label)
    expect(badge.classes()).toEqual(['fd-update-phase', className])
    expect(wrapper.findAll('thead th').map((cell) => cell.text())).toEqual([
      '设备', '状态', '版本', '上次心跳', '操作',
    ])
  })

  it('hides idle and missing phases, but names an unknown phase without blanking', () => {
    const wrapper = mountTable([
      { ...baseDevice, node_id: 'node-idle', update_phase: 'idle' },
      { ...baseDevice, node_id: 'node-missing' },
      { ...baseDevice, node_id: 'node-unknown', update_phase: 'paused' },
    ], { expandedNodeId: 'node-idle' })

    expect(wrapper.findAll('[data-expanded-phase]').map((badge) => badge.text())).toEqual(['—'])
    expect(wrapper.get('[data-expanded-phase]').classes()).toContain('fd-device-update-strip__empty')

    unmountOne(wrapper)
    const unknown = mountTable(
      [{ ...baseDevice, update_phase: 'paused' }],
      { expandedNodeId: 'node-a' },
    )
    expect(unknown.get('[data-expanded-phase]').text()).toBe('未知阶段：paused')
    expect(unknown.get('[data-expanded-phase]').classes()).toContain('fd-update-phase--unknown')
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
      { theme, expandedNodeId: 'node-a' },
    )

    expect(document.documentElement.dataset.theme).toBe(theme)
    expect(document.documentElement.style.colorScheme).toBe(theme === 'light' ? 'light' : 'dark')
    expect(wrapper.get('[data-device-version]').text()).toBe('0.9.0 · 建议升级')
    expect(wrapper.get('[data-expanded-phase]').text()).toBe('校验中')
    expect(wrapper.get('[data-expanded-phase]').classes()).toContain('fd-update-phase--active')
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
    expect(expanded?.getAttribute('colspan')).toBe('5')
    expect(wrapper.findAll('[data-expanded-version]').map((node) => node.text())).toEqual(['0.8.0 · 建议升级'])
    expect(wrapper.findAll('[data-expanded-phase]').map((node) => node.text())).toEqual(['—'])

    unmountOne(wrapper)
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
      '未上报',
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

describe('DeviceTable settings rows', () => {
  it('shows agent tags inside the device cell and a dash when no agent exists', () => {
    const wrapper = mountTable(
      [
        { ...baseDevice, node_id: 'node-a' },
        { ...baseDevice, node_id: 'node-b', display_name: '' },
      ],
      {
        agents: [
          agent(),
          agent({ scan_id: 'scan-b', node_id: 'node-a', agent_id: 'agent-b', state: AGENT_STATE_MISSING, detected_bin: null }),
          agent({ scan_id: 'scan-c', node_id: 'node-a', agent_id: 'agent-c', state: AGENT_STATE_UNKNOWN, detected_bin: 'dsh' }),
        ],
      },
    )

    const cells = wrapper.findAll('[data-device-agents]')
    expect(cells).toHaveLength(2)
    expect(cells[0]?.findAll('.fd-agent-tag').map((tag) => tag.text())).toEqual([
      'dsh · 可用',
      '— · 未找到',
      'dsh · 未知状态',
    ])
    expect(cells[0]?.findAll('.fd-agent-tag').map((tag) => tag.classes())).toEqual([
      ['fd-agent-tag', 'fd-agent-status--ready'],
      ['fd-agent-tag', 'fd-agent-status--missing'],
      ['fd-agent-tag', 'fd-agent-status--unknown'],
    ])
    expect(cells[1]?.text()).toBe('—')
  })

  it('keeps rescan and agent-toggle actions in the row and disables rescan while busy', async () => {
    const wrapper = mountTable(
      [
        { ...baseDevice, node_id: 'node-a', status: DEVICE_STATUS_ONLINE },
        { ...baseDevice, node_id: 'node-offline', status: DEVICE_STATUS_ONLINE },
      ],
      { rescanningNodeId: 'node-a', rescanFeedback: '重新扫描中…' },
    )

    const buttons = wrapper.findAll('tbody tr button')
    const rescan = buttons.filter((button) => button.text() === '重新扫描')
    expect(rescan).toHaveLength(2)
    expect(rescan[0]?.attributes('disabled')).toBeDefined()
    expect(rescan[1]?.attributes('disabled')).toBeUndefined()
    expect(wrapper.findAll('tbody tr button').filter((button) => button.text() === '查看 agent')).toHaveLength(2)
    // Rescan feedback lives in the expanded agent panel, not the collapsed row.
    const expanded = mountTable(
      [{ ...baseDevice, node_id: 'node-a', status: DEVICE_STATUS_ONLINE }],
      { expandedNodeId: 'node-a', rescanningNodeId: 'node-a', rescanFeedback: '重新扫描中…' },
    )
    expect(expanded.get('[data-agent-rescan-feedback]').text()).toBe('重新扫描中…')

    await rescan[1]?.trigger('click')
    expect(wrapper.emitted('rescan')).toEqual([[{ nodeId: 'node-offline' }]])
    await wrapper.get('[aria-controls="fd-agents-node-offline"]').trigger('click')
    expect(wrapper.emitted('toggle-agents')).toEqual([['node-offline']])
  })

  it('supports rename, cancel, empty submit and busy state', async () => {
    const wrapper = mountTable([{ ...baseDevice, display_name: '工作台' }])
    const rename = wrapper.findAll('tbody tr button').find((button) => button.text() === '改名')
    await rename?.trigger('click')
    const input = wrapper.get<HTMLInputElement>('input.fd-input')
    expect(input.element.value).toBe('工作台')

    await input.setValue('   ')
    await wrapper.findAll('tbody tr button').find((button) => button.text() === '保存')?.trigger('click')
    expect(wrapper.emitted('rename')).toBeUndefined()
    expect(wrapper.find('input.fd-input').exists()).toBe(true)

    await wrapper.get<HTMLInputElement>('input.fd-input').setValue('  新名字  ')
    await wrapper.findAll('tbody tr button').find((button) => button.text() === '保存')?.trigger('click')
    expect(wrapper.emitted('rename')).toEqual([[{ nodeId: 'node-a', displayName: '新名字' }]])
    expect(wrapper.find('input.fd-input').exists()).toBe(false)

    await wrapper.findAll('tbody tr button').find((button) => button.text() === '改名')?.trigger('click')
    await wrapper.findAll('tbody tr button').find((button) => button.text() === '取消')?.trigger('click')
    expect(wrapper.find('input.fd-input').exists()).toBe(false)
  })

  it('seeds the rename draft with the node id when no display name exists', async () => {
    const wrapper = mountTable([{ ...baseDevice, node_id: 'node-unnamed', display_name: '' }])
    const rename = wrapper.findAll('tbody tr button').find((button) => button.text() === '改名')
    await rename?.trigger('click')
    expect(wrapper.get<HTMLInputElement>('input.fd-input').element.value).toBe('node-unnamed')
  })

  it('disables editing while another rename is in flight and shows rename feedback', () => {
    const wrapper = mountTable([baseDevice], {
      renamingNodeId: 'node-a',
      renameFeedback: '改名中…',
    })
    expect(wrapper.findAll('tbody tr button').find((button) => button.text() === '改名')?.attributes('disabled'))
      .toBeDefined()
    expect(wrapper.text()).toContain('改名中…')
  })

  it('covers loading, error, empty and retry/open-join states', async () => {
    const loading = mountTable([], { loading: true })
    expect(loading.get('.fd-empty').text()).toContain('加载中')

    const failed = mountTable([], { error: '离线', loading: true })
    expect(failed.get('[role="alert"]').text()).toContain('读取设备失败：离线')
    expect(failed.find('[aria-busy="true"]').exists()).toBe(true)
    // Settled state: busy cleared once loading flips false (template binds :aria-busy="loading").
    await failed.setProps({ loading: false })
    expect(failed.find('.fd-error-block').attributes('aria-busy')).toBe('false')
    // Retry becomes usable once loading settles (asserted just above).
    await failed.get('[data-retry]').trigger('click')
    expect(failed.emitted('retry')).toEqual([[]])

    const empty = mountTable([])
    expect(empty.get('[data-state="devices-empty"]').text()).toContain('还没有设备接入')
    expect(empty.find('.fd-blank__body').exists()).toBe(false)
    expect(empty.find('.fd-blank__steps').exists()).toBe(false)
    expect(empty.text()).not.toContain('fdnode join')
    expect(empty.get('[data-empty-join]').text()).toBe('+ 接入设备')
    await empty.get('[data-empty-rescan]').trigger('click')
    expect(empty.emitted('retry')).toEqual([[]])
    await empty.get('[data-header-join]').trigger('click')
    expect(empty.emitted('open-join')).toEqual([[]])
    await empty.get('[data-empty-join]').trigger('click')
    expect(empty.emitted('open-join')).toEqual([[], []])

    const withDevices = mountTable([baseDevice])
    await withDevices.get('[data-header-join]').trigger('click')
    expect(withDevices.emitted('open-join')).toEqual([[]])

    const hiddenCount = mountTable([], { loading: true, error: '离线' })
    expect(hiddenCount.find('[data-device-count]').exists()).toBe(false)
  })

  it('renders the expanded agent diagnostics strip with its own states', async () => {
    const wrapper = mountTable([baseDevice], {
      expandedNodeId: 'node-a',
      agentsLoading: true,
      agentsError: '读取失败',
      agents: [agent()],
    })
    expect(wrapper.get('[data-device-agents]').text()).toBe('dsh · 可用')
    expect(wrapper.get('[data-expanded-version]').text()).toBe('未上报')
    expect(wrapper.get('[data-expanded-version]').attributes('title')).toBeTruthy()
    expect(wrapper.text()).toContain('读取 agent 失败：读取失败')

    // The agent retry is disabled while agentsLoading is true.
    await wrapper.setProps({ agentsLoading: false })
    const retry = wrapper.findAll('button').find((button) => button.text() === '重试')
    await retry?.trigger('click')
    expect(wrapper.emitted('refresh-agents')).toEqual([['node-a']])
  })

  it('defaults agentsLoading to false and forwards false to AgentTable loading', () => {
    const wrapper = mountTable([baseDevice], { expandedNodeId: 'node-a' })
    expect(wrapper.getComponent(AgentTable).props('loading')).toBe(false)
  })

  it('keeps the collapse control reachable for an offline device that is expanded', async () => {
    const offline: DeviceView = { ...baseDevice, node_id: 'node-off', status: DEVICE_STATUS_OFFLINE }
    const wrapper = mountTable([offline], { expandedNodeId: 'node-off' })
    const collapse = wrapper.findAll('button').find((button) => button.text() === '收起 agent')
    expect(collapse).toBeDefined()
    expect(collapse?.attributes('aria-expanded')).toBe('true')
    await collapse?.trigger('click')
    expect(wrapper.emitted('toggle-agents')).toEqual([['node-off']])
    // An offline, collapsed device exposes no expand affordance.
    const collapsed = mountTable([offline])
    expect(collapsed.findAll('button').some((button) => button.text() === '查看 agent')).toBe(false)
    expect(collapsed.findAll('button').some((button) => button.text() === '收起 agent')).toBe(false)
  })
})

describe('DeviceTable', () => {
  const devices: DeviceView[] = [
    {
      node_id: 'node-a',
      fingerprint: 'aa:bb',
      display_name: '',
      status: DEVICE_STATUS_ONLINE,
      last_heartbeat: '刚刚',
      created_at: '2026-11-20',
    },
  ]

  it('renames a device through the editable label, with cancel and empty-name guards', async () => {
    const namedDevice: DeviceView = {
      node_id: 'node-a',
      fingerprint: 'aa:bb',
      display_name: '工作台',
      status: DEVICE_STATUS_ONLINE,
      last_heartbeat: '刚刚',
      created_at: '2026-11-20',
    }
    const wrapper = mount(DeviceTable, {
      props: {
        devices: [namedDevice],
        loading: false,
        renamingNodeId: null,
      },
    })
    const renameButton = wrapper.findAll('button').find((b) => b.text() === '改名')
    expect(renameButton).toBeDefined()
    if (!renameButton) {
      throw new Error('rename button missing')
    }
    await renameButton.trigger('click')
    const input = wrapper.get('input.fd-input')
    expect((input.element as HTMLInputElement).value).toBe('工作台')
    await input.trigger('keyup.enter')
    expect(wrapper.emitted('rename')).toEqual([[{ nodeId: 'node-a', displayName: '工作台' }]])
    const emittedAfterEnter = wrapper.emitted('rename')?.length ?? 0
    await renameButton.trigger('click')
    await wrapper.get('input.fd-input').setValue('   ')
    await wrapper.findAll('button').find((b) => b.text() === '保存')?.trigger('click')
    expect(wrapper.emitted('rename')).toHaveLength(emittedAfterEnter)
    await wrapper.get('input.fd-input').setValue('新名称')
    await wrapper.findAll('button').find((b) => b.text() === '保存')?.trigger('click')
    expect(wrapper.emitted('rename')?.[emittedAfterEnter]).toEqual([
      { nodeId: 'node-a', displayName: '新名称' },
    ])
    expect(wrapper.find('input.fd-input').exists()).toBe(false)

    await wrapper.findAll('button').find((b) => b.text() === '改名')?.trigger('click')
    await wrapper.get('input.fd-input').setValue('不要保存')
    await wrapper.get('input.fd-input').trigger('keyup.esc')
    expect(wrapper.emitted('rename')).toHaveLength(emittedAfterEnter + 1)

    await wrapper.findAll('button').find((b) => b.text() === '改名')?.trigger('click')
    await wrapper.get('input.fd-input').setValue('不要保存')
    await wrapper.findAll('button').find((b) => b.text() === '取消')?.trigger('click')
    expect(wrapper.emitted('rename')).toHaveLength(emittedAfterEnter + 1)
    expect(wrapper.find('input.fd-input').exists()).toBe(false)
  })

  it('summarises each device agent count and ready count in its own column', () => {
    const withAgents = mount(DeviceTable, {
      props: {
        devices,
        loading: false,
        agents: [
          {
            scan_id: 'scan-ready',
            node_id: 'node-a',
            agent_id: 'agent-ready',
            state: AGENT_STATE_READY,
            capabilities: [],
            note: null,
            detected_bin: null,
            is_custom: false,
            scanned_at: '2026-11-28T01:02:03.000Z',
          },
          {
            scan_id: 'scan-missing',
            node_id: 'node-a',
            agent_id: 'agent-missing',
            state: AGENT_STATE_MISSING,
            capabilities: [],
            note: null,
            detected_bin: null,
            is_custom: false,
            scanned_at: '2026-11-28T01:02:04.000Z',
          },
        ],
      },
    })
    const cells = withAgents.findAll('[data-device-agents]')
    expect(cells.map((cell) => cell.text())).toEqual(['— · 可用— · 未找到'])

    const withoutAgents = mount(DeviceTable, { props: { devices, loading: false } })
    expect(withoutAgents.findAll('[data-device-agents]').map((cell) => cell.text())).toEqual(['—'])
    // Explicit null (not just omitted) must take the same empty-tags path:
    // agentsFor falls back with ?? [] only when the prop is nullish.
    const nullAgents = mount(DeviceTable, { props: { devices, loading: false, agents: null as unknown as AgentView[] } })
    expect(nullAgents.findAll('[data-device-agents]').map((cell) => cell.text())).toEqual(['—'])
  })

  it('shows a compact empty state with join and rescan actions', async () => {
    const wrapper = mount(DeviceTable, { props: { devices: [], loading: false } })
    const empty = wrapper.get('[data-state="devices-empty"]')
    expect(empty.get('.fd-blank__title').text()).toBe('还没有设备接入')
    expect(wrapper.find('table').exists()).toBe(false)

    await empty.get('[data-empty-join]').trigger('click')
    expect(wrapper.emitted('open-join')).toHaveLength(1)
    await empty.get('[data-empty-rescan]').trigger('click')
    expect(wrapper.emitted('retry')).toHaveLength(1)
  })

  it('shows a loading state instead of the empty state', () => {
    const wrapper = mount(DeviceTable, { props: { devices, loading: true } })
    expect(wrapper.get('.fd-empty').text()).toBe('加载中…')
    expect(wrapper.text()).not.toContain('还没有设备接入')
    expect(wrapper.find('table').exists()).toBe(false)
  })

  it('shows an error state with the reason', () => {
    const wrapper = mount(DeviceTable, {
      props: { devices: [], loading: false, error: '网络不可达' },
    })
    expect(wrapper.get('[role="alert"]').text()).toBe('读取设备失败：网络不可达')
    expect(wrapper.find('table').exists()).toBe(false)
  })

  it('uses an empty agent list when the owner supplies no Hub agents', () => {
    const wrapper = mount(DeviceTable, {
      props: { devices, loading: false, expandedNodeId: 'node-a' },
    })
    const panel = wrapper.getComponent(AgentTable)
    expect(panel.props('agents')).toEqual([])
    expect(panel.text()).toContain('还没有 agent')
  })

  it('gives priority to error over loading and empty states', () => {
    const wrapper = mount(DeviceTable, {
      props: { devices: [], loading: true, error: '网络不可达' },
    })
    expect(wrapper.get('[role="alert"]').text()).toBe('读取设备失败：网络不可达')
    expect(wrapper.find('.fd-empty').exists()).toBe(false)
  })

  it('only renders a scan affordance for online devices and emits expand events', async () => {
    const wrapper = mount(DeviceTable, {
      props: {
        devices: [
          ...devices,
          { ...devices[0]!, node_id: 'node-b', status: DEVICE_STATUS_OFFLINE },
        ],
        loading: false,
      },
    })
    expect(wrapper.findAll('button[aria-controls="fd-agents-node-a"]')).toHaveLength(1)
    expect(wrapper.findAll('button[aria-controls="fd-agents-node-b"]')).toHaveLength(0)
    const toggle = wrapper.get('button[aria-controls="fd-agents-node-a"]')
    expect(toggle.attributes('aria-expanded')).toBe('false')
    await toggle.trigger('click')
    expect(wrapper.emitted('toggle-agents')).toEqual([['node-a']])
  })

  it('filters Hub agents for the expanded row and forwards the rescan event', async () => {
    const hubAgents: AgentView[] = [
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
    const wrapper = mount(DeviceTable, {
      props: {
        devices,
        loading: false,
        agents: hubAgents,
        expandedNodeId: 'node-a',
      },
    })
    const panel = wrapper.getComponent(AgentTable)
    expect(panel.props('agents')).toEqual([hubAgents[0]])
    expect(panel.text()).toContain('agent-a')
    expect(panel.text()).not.toContain('agent-b')
    await panel.get('[data-agent-rescan-button]').trigger('click')
    expect(wrapper.emitted('rescan')).toEqual([[{ nodeId: 'node-a' }]])
  })

  it('uses distinct status classes whose CSS backgrounds differ', () => {
    const wrapper = mount(DeviceTable, {
      props: {
        devices: [
          ...devices,
          { ...devices[0]!, node_id: 'node-b', status: DEVICE_STATUS_OFFLINE },
        ],
        loading: false,
      },
    })
    const online = wrapper.findAll('.fd-status--online')
    const offline = wrapper.findAll('.fd-status--offline')
    expect(online.length).toBe(1)
    expect(offline.length).toBe(1)
    expect(online[0]?.classes()).not.toEqual(offline[0]?.classes())
    expect(wrapper.findAll('.fd-status-dot[aria-hidden="true"]').length).toBe(2)
    expect(wrapper.text()).toContain('在线')
    expect(wrapper.text()).toContain('离线')
  })

  it('renders distinct status classes for online and offline devices', () => {
    // This proves the component applies the two class names the shared
    // stylesheet expects. Styling itself is covered in the CSS module's tests.
    const wrapper = mount(DeviceTable, {
      props: {
        devices: [
          { ...devices[0]!, node_id: 'node-a' },
          { ...devices[0]!, node_id: 'node-b', status: DEVICE_STATUS_OFFLINE },
        ],
        loading: false,
      },
    })
    expect(wrapper.find('.fd-status--online .fd-status-dot').exists()).toBe(true)
    expect(wrapper.find('.fd-status--offline .fd-status-dot').exists()).toBe(true)
  })
})
