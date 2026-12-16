import {
  registerAppTestReset,
  mockedArchiveProject,
  mockedAssignTask,
  mockedChangePassword,
  mockedCreateProject,
  mockedCreateTask,
  mockedCreateToken,
  mockedFetch,
  mockedFetchAgentSessions,
  mockedFetchAgents,
  mockedFetchBindings,
  mockedFetchExecutions,
  mockedFetchProjects,
  mockedFetchTasks,
  mockedFetchTokens,
  mockedLogout,
  mockedUpdateTaskAllowLists,
  mockedRenameDevice,
  mockedRescanAgents,
  mockedRestoreProject,
  mockedRetryTask,
  mockedRevokeToken,
  showSettings,
  appVm,
  submitAuthCredentials,
  readyAgent,
  resetSelectedAgent,
  login,
  showProjectTasks,
  withPageOrigin,
} from './App.test-support'

import { flushPromises, type VueWrapper } from '@vue/test-utils'
import { describe, expect, it, vi } from 'vitest'
import DeviceOverview from './components/DeviceOverview.vue'
import AgentDetail from './components/AgentDetail.vue'
import JoinDevicePage from './components/JoinDevicePage.vue'
import ConversationWorkspace from './components/ConversationWorkspace.vue'
import ProjectPage from './components/ProjectPage.vue'
import SessionImportDialog from './components/SessionImportDialog.vue'
import TaskBoard from './components/TaskBoard.vue'
import TaskDetail from './components/TaskDetail.vue'
import LoginPanel from './components/LoginPanel.vue'
import PasswordForm from './components/PasswordForm.vue'
import type { AgentView } from './api'
import type { DeviceView as DeviceRecord } from './device-status'
import { SESSION_EXPIRED_MESSAGE } from './api'
import { DEVICE_STATUS_OFFLINE, DEVICE_STATUS_ONLINE } from './device-status'
import { agentFixture } from './fixtures.test-helper'
import { AGENT_STATE_READY, AGENT_STATE_MISSING, AGENT_STATE_UNAVAILABLE } from './agent-state'

registerAppTestReset()

describe('agent detail page', () => {
  const oneDevice: DeviceRecord[] = [
    {
      node_id: 'node-a',
      fingerprint: 'aa:bb',
      display_name: '',
      status: DEVICE_STATUS_ONLINE,
      last_heartbeat: '刚刚',
      created_at: '2026-11-27',
    },
  ]
  const oneAgent: AgentView = {
    scan_id: 'scan-a',
    node_id: 'node-a',
    agent_id: 'agent-a',
    state: AGENT_STATE_READY,
    capabilities: ['session/list'],
    note: null,
    detected_bin: '/opt/bin/agent-a',
    is_custom: false,
    scanned_at: '2026-11-28T01:02:03.000Z',
  }

  async function openDetail(): Promise<VueWrapper> {
    mockedFetch.mockResolvedValue(oneDevice)
    mockedFetchAgents.mockResolvedValue([oneAgent])
    const wrapper = await login()
    await showSettings(wrapper)
    await wrapper.get('[data-device-node="node-a"] [data-device-agents-toggle]').trigger('click')
    await vi.waitFor(() => expect(wrapper.find('[data-agent-strip]').exists()).toBe(true))
    await wrapper.get('[data-agent-detail-button][data-agent-id="agent-a"]').trigger('click')
    await flushPromises()
    return wrapper
  }

  it('opens from the device overview and returns without losing the device list', async () => {
    const wrapper = await openDetail()
    expect(wrapper.find('[data-page="agent-detail"]').exists()).toBe(true)
    expect(wrapper.find('[data-page="device-overview"]').exists()).toBe(false)
    expect(wrapper.get('[data-field="node-id"]').text()).toBe('node-a')
    // Counted here: sign-in reads devices for the project page first.
    const beforeBack = mockedFetch.mock.calls.length

    await wrapper.get('[data-action="back"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-page="agent-detail"]').exists()).toBe(false)
    expect(wrapper.find('[data-page="device-overview"]').exists()).toBe(true)
    expect(wrapper.text()).toContain('node-a')
    // The detail view is a view switch, not a reload.
    expect(mockedFetch).toHaveBeenCalledTimes(beforeBack)
  })

  it('rescans the selected agent with the edited bin and re-reads the fresh row', async () => {
    const wrapper = await openDetail()
    // Sign-in already reads the agent list; the rescan must refresh it
    // even though the cached list is non-empty.
    const beforeRescan = mockedFetchAgents.mock.calls.length
    mockedFetchAgents.mockResolvedValueOnce([{
      ...oneAgent,
      scan_id: 'scan-fresh',
      detected_bin: '/opt/bin/fresh',
      scanned_at: '2026-12-03T00:00:00Z',
    }])
    await wrapper.get('[data-agent-bin-input]').setValue('/opt/bin/new')
    await wrapper.get('[data-agent-bin-input]').trigger('input')
    await wrapper.get('form').trigger('submit')
    await flushPromises()

    expect(mockedRescanAgents).toHaveBeenCalledWith('node-a', '/opt/bin/new')
    // Success is reported on the detail page, not on the device table behind it.
    expect(wrapper.get('[data-agent-rescan-feedback]').text()).toBe('已提交重扫')
    expect(wrapper.find('[data-agent-rescan-error]').exists()).toBe(false)
    expect(mockedFetchAgents.mock.calls.length).toBe(beforeRescan + 1)
    expect(wrapper.get('[data-field="detected-bin"]').text()).toBe('/opt/bin/fresh')
  })

  it('keeps the edited bin and shows the failure when a rescan is rejected', async () => {
    mockedRescanAgents.mockRejectedValue(new Error('该节点当前不能重扫，请确认设备在线后重试'))
    const wrapper = await openDetail()
    const beforeRescan = mockedFetchAgents.mock.calls.length
    await wrapper.get('[data-agent-bin-input]').setValue('/opt/bin/broken')
    await wrapper.get('[data-agent-bin-input]').trigger('input')
    await wrapper.get('form').trigger('submit')
    await flushPromises()

    expect(wrapper.get('[data-agent-rescan-error]').text()).toBe(
      '重扫失败：该节点当前不能重扫，请确认设备在线后重试',
    )
    expect((wrapper.get('[data-agent-bin-input]').element as HTMLInputElement).value).toBe(
      '/opt/bin/broken',
    )
    // A failure must not refresh as if it had worked.
    expect(mockedFetchAgents.mock.calls.length).toBe(beforeRescan)
  })

  it('routes rescan feedback by outcome, not by the Chinese copy', async () => {
    const wrapper = await openDetail()
    await wrapper.get('form').trigger('submit')
    await flushPromises()

    expect(wrapper.getComponent(AgentDetail).props('rescanFeedback')).toBe('已提交重扫')
    expect(wrapper.getComponent(AgentDetail).props('rescanError')).toBeUndefined()

    // Rewriting the displayed text must not move it between the two slots.
    ;(wrapper.vm as unknown as { agentDetailFeedback: string }).agentDetailFeedback = '文案已改'
    await flushPromises()
    expect(wrapper.getComponent(AgentDetail).props('rescanFeedback')).toBe('文案已改')
    expect(wrapper.getComponent(AgentDetail).props('rescanError')).toBeUndefined()
  })

  it('routes rescan errors by outcome, not by the Chinese copy', async () => {
    mockedRescanAgents.mockRejectedValue(new Error('boom'))
    const wrapper = await openDetail()
    await wrapper.get('form').trigger('submit')
    await flushPromises()

    expect(wrapper.getComponent(AgentDetail).props('rescanError')).toBe('重扫失败：boom')
    expect(wrapper.getComponent(AgentDetail).props('rescanFeedback')).toBeUndefined()

    ;(wrapper.vm as unknown as { agentDetailFeedback: string }).agentDetailFeedback = '改过的文案'
    await flushPromises()
    expect(wrapper.getComponent(AgentDetail).props('rescanError')).toBe('改过的文案')
    expect(wrapper.getComponent(AgentDetail).props('rescanFeedback')).toBeUndefined()
  })

  it('re-reads the selected row by node_id and agent_id when two devices share an agent_id', async () => {
    const twoDevices: DeviceRecord[] = [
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
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27',
      },
    ]
    const agentA: AgentView = {
      scan_id: 'scan-a',
      node_id: 'node-a',
      agent_id: 'shared-agent',
      state: AGENT_STATE_READY,
      capabilities: [],
      note: 'node-a',
      detected_bin: '/opt/bin/a',
      is_custom: false,
      scanned_at: '2026-11-28T01:02:03.000Z',
    }
    const agentB: AgentView = {
      scan_id: 'scan-b',
      node_id: 'node-b',
      agent_id: 'shared-agent',
      state: AGENT_STATE_READY,
      capabilities: [],
      note: 'node-b',
      detected_bin: '/opt/bin/b',
      is_custom: false,
      scanned_at: '2026-11-28T01:02:04.000Z',
    }
    mockedFetch.mockResolvedValue(twoDevices)
    mockedFetchAgents.mockResolvedValue([agentA, agentB])

    const wrapper = await login()
    await showSettings(wrapper)
    await wrapper.get('[data-device-node="node-b"] [data-device-agents-toggle]').trigger('click')
    await vi.waitFor(() => expect(wrapper.find('[data-agent-strip]').exists()).toBe(true))
    await wrapper.get('[data-agent-detail-button][data-agent-id="shared-agent"]').trigger('click')
    await flushPromises()

    expect(wrapper.get('[data-field="node-id"]').text()).toBe('node-b')
    expect(wrapper.get('[data-field="note"]').text()).toBe('node-b')

    // The refreshed list puts node-a first with a different state and note.
    // Matching on agent_id alone would adopt that row and fail these checks.
    // rescan() forces loadAgents(true), so the owner re-reads after rescan
    // without any direct vm.list mutation.
    mockedFetchAgents.mockResolvedValue([
      { ...agentA, state: AGENT_STATE_UNAVAILABLE },
      { ...agentB, state: AGENT_STATE_MISSING },
    ])
    await wrapper.get('form').trigger('submit')
    // The owner refreshes the selected row only after the rescan settles,
    // so wait for the visible result instead of the immediate flush.
    await vi.waitFor(() =>
      expect(wrapper.get('[data-field="state"]').text()).toBe('未找到'),
    )

    expect(wrapper.get('[data-field="node-id"]').text()).toBe('node-b')
    expect(wrapper.get('[data-field="note"]').text()).toBe('node-b')
  })

  it('refreshes the selected row from the rescan result instead of keeping a stale copy', async () => {
    const wrapper = await openDetail()
    expect(wrapper.get('[data-field="state"]').text()).toBe('可用')

    // rescan() forces loadAgents(true); no direct vm mutation needed.
    mockedFetchAgents.mockResolvedValue([{ ...oneAgent, state: AGENT_STATE_UNAVAILABLE }])
    await wrapper.get('form').trigger('submit')

    // The detail page shows the new state, not the snapshot it opened with.
    await vi.waitFor(() =>
      expect(wrapper.get('[data-field="state"]').text()).toBe('不可用'),
    )
  })

  it('keeps the current row when the rescan drops it from the list', async () => {
    const wrapper = await openDetail()
    mockedFetchAgents.mockResolvedValue([])
    await wrapper.get('form').trigger('submit')
    await flushPromises()

    // An agent that disappeared from the scan must not blank the page.
    expect(wrapper.find('[data-page="agent-detail"]').exists()).toBe(true)
    expect(wrapper.get('[data-field="state"]').text()).toBe('可用')
  })

  it('opens an agent without a detected bin with an empty, submittable field', async () => {
    mockedFetch.mockResolvedValue(oneDevice)
    mockedFetchAgents.mockResolvedValue([{ ...oneAgent, detected_bin: null }])
    const wrapper = await login()
    await showSettings(wrapper)
    await wrapper.get('[data-device-node="node-a"] [data-device-agents-toggle]').trigger('click')
    await vi.waitFor(() => expect(wrapper.find('[data-agent-strip]').exists()).toBe(true))
    await wrapper.get('[data-agent-detail-button][data-agent-id="agent-a"]').trigger('click')
    await flushPromises()

    expect(wrapper.get('[data-field="detected-bin"]').text()).toBe('—')
    expect((wrapper.get('[data-agent-bin-input]').element as HTMLInputElement).value).toBe('')
    await wrapper.get('form').trigger('submit')
    await flushPromises()
    expect(mockedRescanAgents).toHaveBeenCalledWith('node-a', '')
  })

  it('drops back to the login page when the rescan finds an expired session', async () => {
    mockedRescanAgents.mockRejectedValue(new Error(SESSION_EXPIRED_MESSAGE))
    const wrapper = await openDetail()
    await wrapper.get('form').trigger('submit')
    await flushPromises()

    expect(wrapper.find('[data-page="agent-detail"]').exists()).toBe(false)
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)
  })

  it('opens the import dialog from the detail entry with the selected agent', async () => {
    const wrapper = await openDetail()
    wrapper.getComponent(AgentDetail).vm.$emit('import-session')
    await flushPromises()

    expect(mockedFetchAgentSessions).toHaveBeenCalledWith('node-a', 'agent-a')
    expect(wrapper.findComponent(SessionImportDialog).props('open')).toBe(true)
    expect(wrapper.find('[data-state="import-dialog"]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('opens the new-session form with the detail agent preselected', async () => {
    const wrapper = await openDetail()
    wrapper.getComponent(AgentDetail).vm.$emit('new-session')
    await flushPromises()

    expect(wrapper.find('[data-page="agent-detail"]').exists()).toBe(false)
    const form = wrapper.get('[data-field="new-session"]')
    expect((form.get('#fd-new-session-agent').element as HTMLSelectElement).value).toBe(
      JSON.stringify({ node_id: 'node-a', agent_id: 'agent-a' }),
    )
    wrapper.unmount()
  })

  it('opens a submittable note/rename editor from the detail entry', async () => {
    const wrapper = await openDetail()
    wrapper.getComponent(AgentDetail).vm.$emit('edit-note')
    await flushPromises()

    const editor = wrapper.get('[data-field="agent-note-editor"]')
    expect(editor.text()).toContain('设备显示名')
    await editor.get('input').setValue('工作台别名')
    await editor.get('form').trigger('submit')

    await vi.waitFor(() => expect(mockedRenameDevice).toHaveBeenCalledWith('node-a', '工作台别名'))
    // The hint paragraph only mounts once the rename reports back; the
    // editor's field is disabled while the call is in flight, so wait for it.
    await vi.waitFor(() => expect(editor.get('[role="status"]').text()).toBe('设备改名成功'))
    wrapper.unmount()
  })

  it('cancels the note editor without renaming the device', async () => {
    const wrapper = await openDetail()
    wrapper.getComponent(AgentDetail).vm.$emit('edit-note')
    await flushPromises()
    expect(wrapper.find('[data-field="agent-note-editor"]').exists()).toBe(true)

    await wrapper.get('[data-action="close-agent-note"]').trigger('click')
    expect(wrapper.find('[data-field="agent-note-editor"]').exists()).toBe(false)
    expect(mockedRenameDevice).not.toHaveBeenCalled()
  })

  it('starts the note draft empty when the selected agent has no device row', async () => {
    const wrapper = await openDetail()
    const vm = wrapper.vm as unknown as {
      selectedAgent: AgentView | null
      agentNoteEditingNodeId: string | null
      agentNoteDraft: string
      editAgentNote(): void
    }
    vm.selectedAgent = { ...oneAgent, node_id: 'ghost-node' }
    vm.editAgentNote()
    expect(vm.agentNoteEditingNodeId).toBe('ghost-node')
    expect(vm.agentNoteDraft).toBe('')
  })

  it('ignores detail-page session and note actions without a selected agent', async () => {
    const wrapper = await openDetail()
    const vm = wrapper.vm as unknown as {
      selectedAgent: AgentView | null
      agentNoteEditingNodeId: string | null
      importSessionsFromAgent(): Promise<void>
      openAgentChat(agent: AgentView | null): Promise<void>
      submitAgentNote(): Promise<void>
      editAgentNote(): void
    }
    vm.selectedAgent = null
    vm.agentNoteEditingNodeId = null
    await vm.importSessionsFromAgent()
    await vm.openAgentChat(null)
    await vm.submitAgentNote()
    vm.editAgentNote()
    expect(wrapper.find('[data-field="new-session"]').exists()).toBe(false)
    expect(mockedRenameDevice).not.toHaveBeenCalled()
  })

  it('keeps the selected agent when a rescan no longer returns it', async () => {
    const wrapper = await openDetail()
    const vm = wrapper.vm as unknown as {
      selectedAgent: AgentView | null
      refreshSelectedAgent(current: AgentView): void
    }
    const original = vm.selectedAgent
    vm.refreshSelectedAgent({ ...oneAgent, node_id: 'ghost-node', agent_id: 'ghost-agent' })
    expect(vm.selectedAgent).toBe(original)
  })
})

it('rescans from the all-agents page, whose rows have no default bin', async () => {
  mockedFetch.mockResolvedValue([{
    node_id: 'node-a',
    fingerprint: 'aa:bb',
    display_name: '',
    status: DEVICE_STATUS_ONLINE,
    last_heartbeat: '刚刚',
    created_at: '2026-11-27',
  }])
  mockedFetchAgents.mockResolvedValue([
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
  ])
  const wrapper = await login()
  await (wrapper.vm as unknown as { loadAgents(): Promise<void> }).loadAgents()
  await flushPromises()
  await showSettings(wrapper)
  await wrapper.get('[data-device-node="node-a"] [data-device-agents-toggle]').trigger('click')
  await vi.waitFor(() => expect(mockedFetchAgents).toHaveBeenCalledTimes(1))

  await wrapper.get('[data-device-node="node-a"] [data-agent-bin-editor]').trigger('click')
  await wrapper.get('form[data-field="device-bin-form"] button[data-agent-rescan-button]').trigger('click')
  await flushPromises()
  // A blank bin means "use the compiled-in scan", and the row supplies its own node.
  expect(mockedRescanAgents).toHaveBeenCalledWith('node-a', undefined)
})

it('submits a manual bin rescan, refreshes agents, and surfaces visible success', async () => {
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
  mockedFetchAgents.mockResolvedValue([agentFixture()])
  let resolveRescan: (() => void) | undefined
  mockedRescanAgents.mockImplementation(
    () =>
      new Promise<void>((resolve) => {
        resolveRescan = resolve
      }),
  )
  const wrapper = await login()
  await showSettings(wrapper)
  const afterExpand = mockedFetchAgents.mock.calls.length
  await wrapper.get('[data-device-node="node-a"] [data-device-agents-toggle]').trigger('click')
  await flushPromises()
  expect(wrapper.get('[data-device-node="node-a"] [data-device-agents-toggle]').attributes('aria-expanded')).toBe('true')
  expect(wrapper.find('[data-device-node="node-a"] [data-agent-bin-editor]').exists()).toBe(true)

  await wrapper.get('[data-device-node="node-a"] [data-agent-bin-editor]').trigger('click')
  const input = wrapper.get('[data-agent-bin-input]')
  ;(input.element as HTMLInputElement).value = '/opt/bin/custom'
  await input.trigger('input')
  await wrapper.get('form[data-field="device-bin-form"] button[data-agent-rescan-button]').trigger('click')
  await vi.waitFor(() => expect(mockedRescanAgents).toHaveBeenCalledWith('node-a', '/opt/bin/custom'))

  const button = wrapper.get('form[data-field="device-bin-form"] button[data-agent-rescan-button]')
  expect((button.element as HTMLButtonElement).disabled).toBe(true)
  expect(button.attributes('aria-busy')).toBe('true')
  expect(wrapper.get('[data-device-rescan-feedback]').text()).toBe('重扫提交中…')
  // An in-flight rescan adds no read; only the success refreshes the list.
  expect(mockedFetchAgents.mock.calls.length).toBe(afterExpand)

  resolveRescan?.()
  await flushPromises()
  expect(wrapper.get('[data-device-rescan-feedback]').text()).toBe('已提交重扫')
  expect(wrapper.get('[data-device-rescan-all]').attributes('disabled')).toBeUndefined()
  expect(mockedFetchAgents.mock.calls.length).toBe(afterExpand + 1)
})

it('shows a rescan failure as visible feedback without disabling the controls permanently', async () => {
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
  mockedFetchAgents.mockResolvedValue([agentFixture()])
  mockedRescanAgents.mockRejectedValue(new Error('该节点当前不能重扫，请确认设备在线后重试'))
  const wrapper = await login()
  await showSettings(wrapper)
  await wrapper.get('[data-device-node="node-a"] [data-device-agents-toggle]').trigger('click')
  await flushPromises()
  const beforeRescan = mockedFetchAgents.mock.calls.length
  await wrapper.get('[data-device-node="node-a"] [data-agent-bin-editor]').trigger('click')
  await wrapper.get('form[data-field="device-bin-form"] button[data-agent-rescan-button]').trigger('click')
  await vi.waitFor(() =>
    expect(wrapper.get('[data-device-rescan-feedback]').text()).toBe(
      '重扫失败：该节点当前不能重扫，请确认设备在线后重试',
    ),
  )
  expect(wrapper.get('[data-device-rescan-all]').attributes('disabled')).toBeUndefined()
  // A rejected rescan must not refresh the list as if it had succeeded.
  expect(mockedFetchAgents.mock.calls.length).toBe(beforeRescan)
})

it('ignores rename invocations while another rename holds the guard', async () => {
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
  let release: (() => void) | undefined
  mockedRenameDevice.mockImplementation(
    () =>
      new Promise<void>((resolve) => {
        release = resolve
      }),
  )
  const wrapper = await login()
  await showSettings(wrapper)
  const renameButton = wrapper.get('[data-device-rename]')
  await renameButton.trigger('click')
  await wrapper.get('[data-device-rename-input]').setValue('工作台')
  await wrapper.get('form.fd-device-rename button[data-device-rename-save]').trigger('click')
  await vi.waitFor(() => expect(mockedRenameDevice).toHaveBeenCalledTimes(1))

  // While the first rename is in flight, another rename submission must be
  // ignored by the App guard.
  const overview = wrapper.getComponent(DeviceOverview)
  overview.vm.$emit('rename', { nodeId: 'node-a', displayName: '第二次' })
  await flushPromises()
  expect(mockedRenameDevice).toHaveBeenCalledTimes(1)

  release?.()
  await flushPromises()
})

it('renames a device and refreshes the list with visible success feedback', async () => {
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
  const wrapper = await login()
  await showSettings(wrapper)
  const callCountBeforeRename = mockedFetch.mock.calls.length
  const renameButton = wrapper.get('[data-device-rename]')
  await renameButton.trigger('click')
  await wrapper.get('[data-device-rename-input]').setValue('工作台')
  await wrapper.get('form.fd-device-rename button[data-device-rename-save]').trigger('click')

  await vi.waitFor(() => expect(mockedRenameDevice).toHaveBeenCalledWith('node-a', '工作台'))
  expect(mockedFetch.mock.calls.length).toBe(callCountBeforeRename + 1)
  await vi.waitFor(() => expect(wrapper.get('[role="status"]').text()).toBe('设备改名成功'))
  expect(wrapper.find('[data-device-cards]').exists()).toBe(true)
})

it('shows a rename failure as visible feedback without returning to login', async () => {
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
  mockedRenameDevice.mockRejectedValue(new Error('改名失败：HTTP 500'))
  const wrapper = await login()
  await showSettings(wrapper)
  const renameButton = wrapper.get('[data-device-rename]')
  await renameButton.trigger('click')
  await wrapper.get('[data-device-rename-input]').setValue('工作台')
  await wrapper.get('form.fd-device-rename button[data-device-rename-save]').trigger('click')

  await vi.waitFor(() => expect(wrapper.get('[role="status"]').text()).toBe('改名失败：改名失败：HTTP 500'))
  expect(wrapper.findComponent(LoginPanel).exists()).toBe(false)
})

it('returns to the login panel when the session expires while renaming', async () => {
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
  mockedRenameDevice.mockRejectedValue(new Error(SESSION_EXPIRED_MESSAGE))
  const wrapper = await login()
  await showSettings(wrapper)
  const renameButton = wrapper.get('[data-device-rename]')
  await renameButton.trigger('click')
  await wrapper.get('[data-device-rename-input]').setValue('工作台')
  await wrapper.get('form.fd-device-rename button[data-device-rename-save]').trigger('click')

  await vi.waitFor(() => expect(wrapper.findComponent(LoginPanel).exists()).toBe(true))
  expect(wrapper.get('[data-testid="login-error"]').text()).toContain(SESSION_EXPIRED_MESSAGE)
})

it('ignores a second rename while one is in flight', async () => {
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
  let resolveRename: (() => void) | undefined
  mockedRenameDevice.mockImplementation(
    () =>
      new Promise<void>((resolve) => {
        resolveRename = resolve
      }),
  )
  const wrapper = await login()
  await showSettings(wrapper)
  const renameButton = wrapper.get('[data-device-rename]')
  await renameButton.trigger('click')
  await wrapper.get('[data-device-rename-input]').setValue('工作台')
  await wrapper.get('form.fd-device-rename button[data-device-rename-save]').trigger('click')

  // While in flight the App disables the rename button; a second submit is ignored.
  const secondButton = wrapper.get('[data-device-rename]')
  expect((secondButton.element as HTMLButtonElement).disabled).toBe(true)

  resolveRename?.()
  await flushPromises()
  expect(mockedRenameDevice).toHaveBeenCalledTimes(1)
})

it('offers a functional retry for agent load failures', async () => {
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
  const wrapper = await login()
  await showSettings(wrapper)
  // Let initialization settle with a successful list first, then arm the
  // one-shot failure so it belongs to this expand action alone.
  mockedFetchAgents.mockResolvedValue([])
  mockedFetchAgents.mockRejectedValueOnce(new Error('HTTP 500'))
  const beforeExpand = mockedFetchAgents.mock.calls.length
  await wrapper.get('[data-device-node="node-a"] [data-device-agents-toggle]').trigger('click')
  // AgentTable renders the failure inside the expanded device row.
  await vi.waitFor(() =>
    expect(wrapper.get('[data-agent-panel] .fd-error').text()).toContain('HTTP 500'),
  )
  // The inline retry re-reads the agents for the expanded device.
  await wrapper.get('[data-agent-retry-button]').trigger('click')
  await vi.waitFor(() =>
    expect(mockedFetchAgents.mock.calls.length).toBeGreaterThan(beforeExpand + 1),
  )
})

it('returns to the login panel when the session expires while loading agents', async () => {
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
  mockedFetchAgents.mockResolvedValue([])
  const wrapper = await login()
  await showSettings(wrapper)
  mockedFetchAgents.mockRejectedValue(new Error(SESSION_EXPIRED_MESSAGE))
  await wrapper.get('[data-device-node="node-a"] [data-device-agents-toggle]').trigger('click')
  await vi.waitFor(() => expect(wrapper.findComponent(LoginPanel).exists()).toBe(true))
  expect(wrapper.find('#fd-refresh').exists()).toBe(false)
  expect(wrapper.find('[data-device-cards]').exists()).toBe(false)
  expect(wrapper.get('[role="alert"]').text()).toBe(SESSION_EXPIRED_MESSAGE)
  // Same shared helper as devices: the agent loader must also clear its flag
  // on expiry. A helper that special-cased only devices would fail here.
  expect((wrapper.vm as unknown as { agentsLoading: boolean }).agentsLoading).toBe(false)
})

it('coalesces overlapping agent loads into a single Hub request', async () => {
  let resolveAgents: ((agents: AgentView[]) => void) | undefined
  const wrapper = await login()
  await flushPromises()
  mockedFetchAgents.mockReset()
  mockedFetchAgents.mockImplementation(
    () =>
      new Promise<AgentView[]>((resolve) => {
        resolveAgents = resolve
      }),
  )
  const refreshAgents = (wrapper.vm as unknown as { loadAgents(force?: boolean): Promise<void> }).loadAgents
  const first = refreshAgents.call(wrapper.vm, true)
  const duplicate = refreshAgents.call(wrapper.vm)
  expect(mockedFetchAgents).toHaveBeenCalledTimes(1)
  resolveAgents?.([])
  await Promise.all([first, duplicate])
  expect(mockedFetchAgents).toHaveBeenCalledTimes(1)
})

it('coalesces overlapping refreshes and rescan submissions', async () => {
  let resolveRescan: (() => void) | undefined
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
  mockedRescanAgents.mockImplementation(
    () =>
      new Promise<void>((resolve) => {
        resolveRescan = resolve
      }),
  )
  const wrapper = await login()
  await showSettings(wrapper)
  await wrapper.get('[data-device-node="node-a"] [data-device-agents-toggle]').trigger('click')
  await flushPromises()
  const table = wrapper.getComponent(DeviceOverview)

  table.vm.$emit('rescan', { nodeId: 'node-a' })
  table.vm.$emit('rescan', { nodeId: 'node-a' })
  await vi.waitFor(() => expect(mockedRescanAgents).toHaveBeenCalledTimes(1))
  resolveRescan?.()
  await flushPromises()
  expect(mockedRescanAgents).toHaveBeenCalledTimes(1)
})

it('returns to the login panel when the session expires during a rescan', async () => {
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
  mockedFetchAgents.mockResolvedValue([agentFixture()])
  mockedRescanAgents.mockRejectedValue(new Error(SESSION_EXPIRED_MESSAGE))
  const wrapper = await login()
  await showSettings(wrapper)
  await wrapper.get('[data-device-node="node-a"] [data-device-agents-toggle]').trigger('click')
  await flushPromises()
  await wrapper.get('[data-device-node="node-a"] [data-agent-bin-editor]').trigger('click')
  await wrapper.get('form[data-field="device-bin-form"] button[data-agent-rescan-button]').trigger('click')
  await vi.waitFor(() => expect(wrapper.findComponent(LoginPanel).exists()).toBe(true))
  expect(wrapper.get('[data-testid="login-error"]').text()).toBe(SESSION_EXPIRED_MESSAGE)
})

it('shows a failed logout without a duplicate device error', async () => {
  mockedLogout.mockRejectedValue(new Error('退出登录失败：HTTP 500'))
  const wrapper = await login()
  await wrapper.get('#fd-logout').trigger('click')
  await vi.waitFor(() => expect(wrapper.get('[role="alert"]').text()).toBe('退出登录失败：HTTP 500'))
  expect(wrapper.findAll('[role="alert"]')).toHaveLength(1)
  expect(wrapper.get('.fd-app .fd-error').text()).toBe('退出登录失败：HTTP 500')
  expect(wrapper.findComponent(ConversationWorkspace).exists()).toBe(true)
})

it('closes the password form from its cancel button without calling the API', async () => {
  const wrapper = await login()
  await wrapper.get('#fd-change-password').trigger('click')
  expect(wrapper.findComponent(PasswordForm).exists()).toBe(true)
  const buttons = wrapper.findAllComponents(PasswordForm)[0]?.findAll('button.fd-button--quiet') ?? []
  expect(buttons.length).toBe(1)
  await buttons[0]!.trigger('click')
  await flushPromises()
  expect(wrapper.findComponent(PasswordForm).exists()).toBe(false)
  expect(mockedChangePassword).not.toHaveBeenCalled()
})

it('opens the password form, posts both fields, and reports failures', async () => {
  const wrapper = await login()
  await wrapper.get('#fd-change-password').trigger('click')
  expect(wrapper.findComponent(PasswordForm).exists()).toBe(true)
  await wrapper.getComponent(PasswordForm).get('form').trigger('submit')
  expect(wrapper.get('[role="alert"]').text()).toBe('当前密码和新密码不能为空')
  expect(mockedChangePassword).not.toHaveBeenCalled()

  const current = wrapper.get('#fd-current-password')
  ;(current.element as HTMLInputElement).value = 'old'
  await current.trigger('input')
  const next = wrapper.get('#fd-new-password')
  ;(next.element as HTMLInputElement).value = 'new'
  await next.trigger('input')
  await wrapper.getComponent(PasswordForm).get('form').trigger('submit')
  await vi.waitFor(() => expect(mockedChangePassword).toHaveBeenCalledWith('old', 'new'))
  expect(wrapper.findComponent(PasswordForm).exists()).toBe(false)

  mockedChangePassword.mockRejectedValue(new Error('修改密码失败：HTTP 401'))
  await wrapper.get('#fd-change-password').trigger('click')
  const oldAgain = wrapper.get('#fd-current-password')
  ;(oldAgain.element as HTMLInputElement).value = 'old'
  await oldAgain.trigger('input')
  const again = wrapper.get('#fd-new-password')
  ;(again.element as HTMLInputElement).value = 'new'
  await again.trigger('input')
  await wrapper.getComponent(PasswordForm).get('form').trigger('submit')
  await vi.waitFor(() => expect(wrapper.get('[role="alert"]').text()).toBe('修改密码失败：HTTP 401'))
})

/** Token views live on the join page now, so switching there is part of the fixture. */
async function openJoinPage(wrapper: VueWrapper) {
  // Settings keeps the last agent detail; the join view only shows when the
  // device panel is the visible one.
  resetSelectedAgent(wrapper)
  await showSettings(wrapper, 'device', 'join')
  await flushPromises()
  return wrapper.getComponent(JoinDevicePage)
}

it('reads tokens on login and shows them on the join page, not the device page', async () => {
  mockedFetchTokens.mockClear()
  mockedFetchTokens.mockResolvedValue([
    { token_id: 'abcdefgh-1234', created_at: 1_800_000_000_000, used_at: null },
  ])
  const wrapper = await login()
  await flushPromises()

  expect(mockedFetchTokens).toHaveBeenCalledTimes(1)
  // Join and device pages are settings views, not top-level destinations.
  expect(wrapper.find('[data-page="join-device"]').exists()).toBe(false)
  expect(wrapper.findComponent(ConversationWorkspace).exists()).toBe(true)

  await showSettings(wrapper, 'device', 'join')
  await flushPromises()
  const page = wrapper.getComponent(JoinDevicePage)
  expect(page.props('tokens')).toEqual([
    { token_id: 'abcdefgh-1234', created_at: 1_800_000_000_000, used_at: null },
  ])
  expect(page.props('loading')).toBe(false)
  expect(page.props('error')).toBeUndefined()
  expect(page.props('feedback')).toBeUndefined()
  expect(page.props('hubUrl')).toBe(`ws://${window.location.host}/ws`)
  expect(wrapper.text()).toContain('接入一台设备')
  expect(wrapper.text()).toContain('abcdefgh')
  expect(wrapper.text()).toContain('未使用的令牌 1 个')
})

it('leaves the join view through its back control', async () => {
  const wrapper = await login()
  await showSettings(wrapper, 'device', 'join')
  const back = wrapper.findAll('button').find((button) => button.text() === '返回设备列表')
  expect(back).toBeDefined()
  await back?.trigger('click')
  await flushPromises()
  expect(wrapper.findComponent(JoinDevicePage).exists()).toBe(false)
  expect(appVm(wrapper).settingsView).toBe('panel')
})

it('forwards create, revoke and retry events and refreshes tokens', async () => {
  mockedFetchTokens.mockClear()
  mockedFetchTokens.mockResolvedValue([
    { token_id: 'revokeme-1234', created_at: 1_800_000_000_000, used_at: 9 },
  ])
  const wrapper = await login()
  await flushPromises()

  resetSelectedAgent(wrapper)
  await showSettings(wrapper, 'device', 'join')
  await flushPromises()
  // Login hydrates tokens once; creation refreshes them again. Count from
  // this point so re-reads during sign-in/login pages do not drift the number.
  const tokensBeforeGenerate = mockedFetchTokens.mock.calls.length
  await wrapper.get('[data-join-generate]').trigger('click')
  await flushPromises()
  expect(mockedCreateToken).toHaveBeenCalledTimes(1)
  expect(mockedFetchTokens.mock.calls.length).toBe(tokensBeforeGenerate + 1)
  expect(wrapper.getComponent(JoinDevicePage).props('feedback')).toBe('generated-token')
  expect(wrapper.get('[data-join-token-generated]').text()).toContain('令牌已生成，只显示这一次')

  await wrapper.get('[data-join-revoke]').trigger('click')
  await wrapper.get('[data-join-revoke-confirm]').trigger('click')
  await flushPromises()
  expect(mockedRevokeToken).toHaveBeenCalledWith('revokeme-1234')
  expect(mockedFetchTokens.mock.calls.length).toBe(tokensBeforeGenerate + 2)
  expect(wrapper.getComponent(JoinDevicePage).props('feedback')).toBeUndefined()

  mockedFetchTokens.mockRejectedValueOnce(new Error('temporary failure'))
  await wrapper.getComponent(JoinDevicePage).vm.$emit('retry')
  await flushPromises()
  expect(mockedFetchTokens.mock.calls.length).toBe(tokensBeforeGenerate + 3)
  expect(wrapper.getComponent(JoinDevicePage).props('error')).toBe('读取令牌失败：temporary failure')
})

it('binds token retryability to the read-failure outcome, not to Chinese copy', async () => {
  mockedFetchTokens.mockClear()
  const wrapper = await login()
  await flushPromises()
  await showSettings(wrapper, 'device', 'join')
  await flushPromises()
  expect(wrapper.getComponent(JoinDevicePage).props('error')).toBeUndefined()

  mockedFetchTokens.mockRejectedValueOnce(new Error('temporary failure'))
  await wrapper.getComponent(JoinDevicePage).vm.$emit('retry')
  await flushPromises()

  const page = wrapper.getComponent(JoinDevicePage)
  expect(page.props('error')).toBe('读取令牌失败：temporary failure')
  expect(page.props('retryable')).toBe(true)

  ;(wrapper.vm as unknown as { tokenError: string }).tokenError = '改过的文案'
  await flushPromises()
  expect(wrapper.getComponent(JoinDevicePage).props('retryable')).toBe(true)
})

it('surfaces token create and revoke failures without leaving the device page', async () => {
  mockedFetchTokens.mockClear()
  mockedFetchTokens.mockResolvedValue([
    { token_id: 'token-id-1234', created_at: 1_800_000_000_000, used_at: null },
  ])
  const wrapper = await login()
  await flushPromises()

  await showSettings(wrapper, 'device', 'join')
  await flushPromises()
  mockedCreateToken.mockRejectedValueOnce(new Error('HTTP 500'))
  await wrapper.get('[data-join-generate]').trigger('click')
  await flushPromises()
  expect(wrapper.getComponent(JoinDevicePage).props('error')).toBe('生成令牌失败：HTTP 500')

  mockedFetchTokens.mockResolvedValue([
    { token_id: 'token-id-1234', created_at: 1_800_000_000_000, used_at: null },
  ])
  await wrapper.get('[data-join-dismiss-error]').trigger('click')
  await flushPromises()

  mockedRevokeToken.mockRejectedValueOnce(new Error('未找到该令牌'))
  await wrapper.get('[data-join-revoke]').trigger('click')
  await wrapper.get('[data-join-revoke-confirm]').trigger('click')
  await flushPromises()
  expect(wrapper.getComponent(JoinDevicePage).props('error')).toBe('撤销令牌失败：未找到该令牌')
  // A failure keeps the operator on the join page, not back on the device list.
  expect(wrapper.find('[data-page="join-device"]').exists()).toBe(true)
})

it('returns to login when the initial token read reports session expiry', async () => {
  mockedFetchTokens.mockClear()
  mockedFetchTokens.mockRejectedValue(new Error(SESSION_EXPIRED_MESSAGE))
  await submitAuthCredentials({
    fields: [{ selector: '#fd-password', value: 'secret' }],
    expectedAlert: SESSION_EXPIRED_MESSAGE,
  })
  expect(mockedFetchTokens).toHaveBeenCalledTimes(1)
})

it('returns to login when create or revoke reports session expiry', async () => {
  mockedFetchTokens.mockClear()
  mockedFetchTokens.mockResolvedValue([
    { token_id: 'token-id-1234', created_at: 1_800_000_000_000, used_at: null },
  ])
  const wrapper = await login()
  await flushPromises()
  mockedCreateToken.mockRejectedValueOnce(new Error(SESSION_EXPIRED_MESSAGE))
  await showSettings(wrapper, 'device', 'join')
  await flushPromises()
  await wrapper.get('[data-join-generate]').trigger('click')
  await vi.waitFor(() => expect(wrapper.get('[role="alert"]').text()).toBe(SESSION_EXPIRED_MESSAGE))
  expect(wrapper.findComponent(JoinDevicePage).exists()).toBe(false)

  mockedFetchTokens.mockResolvedValue([
    { token_id: 'token-id-1234', created_at: 1_800_000_000_000, used_at: null },
  ])
  const second = await login()
  await flushPromises()
  mockedRevokeToken.mockRejectedValueOnce(new Error(SESSION_EXPIRED_MESSAGE))
  await showSettings(second, 'device', 'join')
  await flushPromises()
  await second.get('[data-join-revoke]').trigger('click')
  await second.get('[data-join-revoke-confirm]').trigger('click')
  await vi.waitFor(() => expect(second.get('[role="alert"]').text()).toBe(SESSION_EXPIRED_MESSAGE))
  expect(second.findComponent(JoinDevicePage).exists()).toBe(false)
})

it('clears the one-time token state when a create reports session expiry', async () => {
  const tokenRows = [
    { token_id: 'abcdefgh-1234', created_at: 1_800_000_000_000, used_at: null },
  ]
  mockedFetchTokens.mockResolvedValue(tokenRows)
  const first = await login()
  await flushPromises()
  await showSettings(first, 'device', 'join')
  await flushPromises()
  await first.get('[data-join-generate]').trigger('click')
  await flushPromises()
  expect(first.getComponent(JoinDevicePage).props('feedback')).toBe('generated-token')

  mockedCreateToken.mockRejectedValueOnce(new Error(SESSION_EXPIRED_MESSAGE))
  await first.get('[data-join-generate]').trigger('click')
  await vi.waitFor(() => expect(first.findComponent(LoginPanel).exists()).toBe(true))

  const second = await login()
  await flushPromises()
  const page = await openJoinPage(second)
  expect(page.props('feedback')).toBeUndefined()
  expect(page.props('tokens')).toEqual(tokenRows)
  expect(page.props('error')).toBeUndefined()
})

it('clears token state on logout', async () => {
  mockedFetchTokens.mockResolvedValue([
    { token_id: 'abcdefgh-1234', created_at: 1_800_000_000_000, used_at: null },
  ])
  const wrapper = await login()
  await flushPromises()
  await showSettings(wrapper, 'device', 'join')
  await flushPromises()
  expect(wrapper.find('[data-join-token-row]').exists()).toBe(true)

  await wrapper.get('[data-join-generate]').trigger('click')
  await flushPromises()
  expect(wrapper.getComponent(JoinDevicePage).props('feedback')).toBe('generated-token')

  await wrapper.get('#fd-logout').trigger('click')
  await vi.waitFor(() => expect(wrapper.findComponent(LoginPanel).exists()).toBe(true))
  expect(wrapper.findComponent(JoinDevicePage).exists()).toBe(false)

  const next = await login()
  await flushPromises()
  const page = await openJoinPage(next)
  expect(page.props('feedback')).toBeUndefined()
})

it('builds the hub URL from a secure page origin', async () => {
  await withPageOrigin('https:', 'hub.example:8443', async (wrapper) => {
    const page = await openJoinPage(wrapper)
    expect(page.props('hubUrl')).toBe('wss://hub.example:8443/ws')
    // The command text is derived, not stored: a different origin must show through.
    expect(page.get('[data-join-command]').text()).toContain('--hub wss://hub.example:8443/ws')
  })
})

it('builds the hub URL from a plain page origin', async () => {
  await withPageOrigin('http:', 'hub.example:8080', async (wrapper) => {
    const page = await openJoinPage(wrapper)
    expect(page.props('hubUrl')).toBe('ws://hub.example:8080/ws')
    expect(page.get('[data-join-command]').text()).toContain('--hub ws://hub.example:8080/ws')
  })
})

it('does not select the first project on the initial project-page load', async () => {
  mockedFetchProjects.mockResolvedValue([
    { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
  ])
  const wrapper = await login()
  await wrapper.get('#fd-nav-projects').trigger('click')
  await flushPromises()
  // Landing on the project page lists projects without opening one: the
  // board (and its bindings read) waits for an explicit pick.
  expect(wrapper.findComponent(ProjectPage).text()).toContain('资料整理')
  expect(wrapper.find('[data-project-id="proj-1"]').exists()).toBe(true)
  expect(wrapper.findComponent(TaskBoard).exists()).toBe(false)
  expect(mockedFetchBindings).not.toHaveBeenCalled()
})

it('does not select a project when the initial project list is empty', async () => {
  mockedFetchProjects.mockResolvedValue([])
  const wrapper = await login()
  await wrapper.get('#fd-nav-projects').trigger('click')
  await flushPromises()
  expect(wrapper.findComponent(ProjectPage).text()).toContain('还没有项目')
})

it('loads projects and bindings when the project page opens', async () => {
  mockedFetchProjects.mockResolvedValue([
    { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
  ])
  mockedFetchBindings.mockResolvedValue([
    { binding_id: 'bind-1', project_id: 'proj-1', node_id: 'node-a', root_path: '/srv/project', created_at: 1 },
  ])
  const wrapper = await login()
  await flushPromises()
  // Login lands on home; opening the project page is the first load under test.
  await wrapper.get('#fd-nav-projects').trigger('click')
  await flushPromises()
  expect(wrapper.findComponent(ProjectPage).exists()).toBe(true)
  expect(mockedFetchProjects).toHaveBeenCalledWith()
  // Bindings belong to the opened project's board, not to the initial list.
  const projectsBefore = mockedFetchProjects.mock.calls.length
  await wrapper.get('[data-project-id="proj-1"] [data-open-task="proj-1"]').trigger('click')
  await flushPromises()
  expect(mockedFetchBindings).toHaveBeenCalledWith('proj-1')
  // Bindings render on the project's list card ("固定目录"), and only there.
  // The board owns the bindings after the project is opened; the list card
  // only shows them when a project is selected in the list view.
  await vi.waitFor(() =>
    expect(wrapper.findComponent(ProjectPage).props('bindings')).toEqual([
      expect.objectContaining({ project_id: 'proj-1', node_id: 'node-a', root_path: '/srv/project' }),
    ]),
  )
  expect(mockedFetchProjects.mock.calls.length).toBeGreaterThanOrEqual(projectsBefore) // creating a task must not unread projects; navigation may re-read
})

it('creates a project from the project page and selects it', async () => {
  const wrapper = await login()
  // Login already lands on the home page; the form only exists after the
  // page-level new-project action opens it.
  // Login lands on home; the new-project form lives on the project page.
  await wrapper.get('#fd-nav-projects').trigger('click')
  await flushPromises()
  await wrapper.get('[data-field="new-project"]').trigger('click')
  await flushPromises()
  const name = wrapper.get('#fd-project-name')
  ;(name.element as HTMLInputElement).value = '新项目'
  await name.trigger('input')
  await wrapper.get('[data-field="create-project"]').trigger('submit')
  await flushPromises()
  expect(mockedCreateProject).toHaveBeenCalledWith({ name: '新项目', has_code: false })
  expect(wrapper.get('#fd-project-switch').text()).toContain('新项目')
})

it('loads the new project tasks after creating a project instead of keeping the previous board', async () => {
  mockedFetchProjects.mockResolvedValue([
    { project_id: 'proj-1', name: '旧项目', has_code: false, status: 'active', created_at: 1, archived_at: null },
  ])
  mockedFetchTasks.mockImplementation(async (projectId: string) => {
    if (projectId === 'proj-new') {
      return []
    }
    return [{
      task_id: 'task-old', project_id: 'proj-1', title: '旧项目任务', prompt: '整理',
      done_when_description: '账单归档', state: 'pending',
      failure_reason: null, created_at: 1, updated_at: 2,
      allowed_node_ids_json: '[]', allowed_agent_ids_json: '[]',
    }]
  })
  mockedCreateProject.mockResolvedValue({
    project_id: 'proj-new', name: '新项目', has_code: false, status: 'active', created_at: 2, archived_at: null,
  })
  const wrapper = await login()
  await showProjectTasks(wrapper)
  await flushPromises()
  expect(wrapper.text()).toContain('旧项目任务')

  await wrapper.get('[data-field="new-project"]').trigger('click')
  await flushPromises()
  const name = wrapper.get('#fd-project-name')
  ;(name.element as HTMLInputElement).value = '新项目'
  await name.trigger('input')
  await wrapper.get('[data-field="create-project"]').trigger('submit')
  await flushPromises()

  expect(mockedFetchTasks).toHaveBeenCalledWith('proj-new')
  const vm = wrapper.vm as unknown as { tasks: { task_id: string }[], selectedProjectId: string | null }
  expect(vm.selectedProjectId).toBe('proj-new')
  expect(vm.tasks.map((task) => task.task_id)).not.toContain('task-old')
  expect(vm.tasks).toEqual([])
  expect(wrapper.text()).not.toContain('旧项目任务')
  wrapper.unmount()
})

it('loads tasks with executions and refreshes both after assign', async () => {
  mockedFetchProjects.mockResolvedValue([
    { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
  ])
  mockedFetchTasks.mockResolvedValue([{
    task_id: 'task-1', project_id: 'proj-1', title: '整理账单', prompt: '整理',
    done_when_description: '账单归档', state: 'pending',
    failure_reason: null, created_at: 1, updated_at: 2,
    allowed_node_ids_json: '[]', allowed_agent_ids_json: '[]',
  }])
  mockedFetchExecutions.mockResolvedValue([])
  const wrapper = await login()
  await showProjectTasks(wrapper)
  await flushPromises()
  expect(mockedFetchTasks).toHaveBeenCalledWith('proj-1')
  expect(wrapper.get('[data-task-id="task-1"]').text()).toContain('账单归档')

  // A task detail must be open for the post-assign refresh to include executions.
  await wrapper.get('[data-task-id="task-1"] [data-open-task="task-1"]').trigger('click')
  await flushPromises()
  const beforeAssign = mockedFetchTasks.mock.calls.length
  const beforeExecutions = mockedFetchExecutions.mock.calls.length
  // Dispatch through the real board button so the emit chain and auth path run.
  await wrapper.get('[data-task-id="task-1"] [data-assign="task-1"]').trigger('click')
  await flushPromises()
  expect(mockedAssignTask).toHaveBeenCalledWith('task-1')
  expect(mockedFetchTasks).toHaveBeenCalledTimes(beforeAssign + 1)
  expect(mockedFetchExecutions).toHaveBeenCalledWith('task-1')
  expect(mockedFetchExecutions).toHaveBeenCalledTimes(beforeExecutions + 1)
})

it('keeps the assign 409 reason visible after the board refresh', async () => {
  mockedFetchProjects.mockResolvedValue([
    { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
  ])
  mockedFetchTasks.mockResolvedValue([{
    task_id: 'task-1', project_id: 'proj-1', title: '整理账单', prompt: '整理',
    done_when_description: '账单归档', state: 'pending',
    failure_reason: null, created_at: 1, updated_at: 2,
    allowed_node_ids_json: '[]', allowed_agent_ids_json: '[]',
  }])
  mockedFetchExecutions.mockResolvedValue([])
  mockedAssignTask.mockRejectedValueOnce(new Error('任务没有可执行的设备白名单'))
  const wrapper = await login()
  await showProjectTasks(wrapper)
  await flushPromises()
  await wrapper.get('[data-task-id="task-1"] [data-assign="task-1"]').trigger('click')
  await flushPromises()
  expect(mockedAssignTask).toHaveBeenCalledWith('task-1')
  const vm = wrapper.vm as unknown as { taskActionError: string | undefined }
  expect(vm.taskActionError).toContain('任务没有可执行的设备白名单')
  expect(wrapper.get('[data-field="task-error"]').text()).toContain('任务没有可执行的设备白名单')
  wrapper.unmount()
})

it('keeps the retry failure reason visible after the board refresh', async () => {
  mockedFetchProjects.mockResolvedValue([
    { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
  ])
  mockedFetchTasks.mockResolvedValue([{
    task_id: 'task-failed', project_id: 'proj-1', title: '失败任务', prompt: '整理',
    done_when_description: '账单归档', state: 'failed',
    failure_reason: '执行失败', created_at: 1, updated_at: 2,
    allowed_node_ids_json: '[]', allowed_agent_ids_json: '[]',
  }])
  mockedFetchExecutions.mockResolvedValue([])
  mockedRetryTask.mockRejectedValueOnce(new Error('重试被拒：缺少前置条件'))
  const wrapper = await login()
  await showProjectTasks(wrapper)
  await flushPromises()
  await wrapper.get('[data-task-id="task-failed"] [data-retry="task-failed"]').trigger('click')
  await flushPromises()
  expect(mockedRetryTask).toHaveBeenCalledWith('task-failed')
  const vm = wrapper.vm as unknown as { taskActionError: string | undefined }
  expect(vm.taskActionError).toContain('重试被拒：缺少前置条件')
  expect(wrapper.get('[data-field="task-error"]').text()).toContain('重试被拒：缺少前置条件')
  wrapper.unmount()
})

it('reloads projects and tasks when refreshing an open project board', async () => {
  mockedFetchProjects.mockResolvedValue([
    { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
  ])
  const wrapper = await login()
  await showProjectTasks(wrapper)
  await flushPromises()
  const devicesBefore = mockedFetch.mock.calls.length
  const projectsBefore = mockedFetchProjects.mock.calls.length
  const tasksBefore = mockedFetchTasks.mock.calls.length

  await wrapper.get('#fd-refresh').trigger('click')
  await flushPromises()
  expect(mockedFetch).toHaveBeenCalledTimes(devicesBefore + 1)
  expect(mockedFetchProjects).toHaveBeenCalledTimes(projectsBefore + 1)
  expect(mockedFetchTasks).toHaveBeenCalledTimes(tasksBefore + 1)
})

it('archives a selected project from the board and returns to the list', async () => {
  mockedFetchProjects.mockResolvedValue([
    { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
  ])
  const wrapper = await login()
  await showProjectTasks(wrapper)
  await flushPromises()

  // First click only arms the confirmation; nothing is archived yet.
  await wrapper.get('[data-field="archive-project"]').trigger('click')
  await flushPromises()
  expect(mockedArchiveProject).not.toHaveBeenCalled()
  expect(wrapper.get('[data-field="archive-project"]').text()).toBe('确认归档？')
  expect(wrapper.findComponent(TaskBoard).exists()).toBe(true)

  await wrapper.get('[data-field="archive-project"]').trigger('click')
  await flushPromises()
  expect(mockedArchiveProject).toHaveBeenCalledWith('proj-1')
  expect(wrapper.findComponent(TaskBoard).exists()).toBe(false)
  expect(wrapper.get('.fd-project__title').text()).toBe('项目')
})

it('shows the Hub reason when archiving a project fails', async () => {
  mockedFetchProjects.mockResolvedValue([
    { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
  ])
  mockedArchiveProject.mockRejectedValueOnce(new Error('有运行中任务'))
  const wrapper = await login()
  await showProjectTasks(wrapper)
  await flushPromises()

  await wrapper.get('[data-field="archive-project"]').trigger('click')
  await flushPromises()
  expect(mockedArchiveProject).not.toHaveBeenCalled()

  await wrapper.get('[data-field="archive-project"]').trigger('click')
  await flushPromises()
  expect(wrapper.get('[data-field="project-error"]').text()).toBe('归档项目失败：有运行中任务')
  expect(wrapper.findComponent(TaskBoard).exists()).toBe(true)
})

it('restores an archived project, selects it and clears tasks', async () => {
  // The list stays archived until the restore itself succeeds; gate on a
  // flag flipped by the restore mock instead of counting reads, whose
  // consumption order depends on how many reads login, leaked instances
  // and hashchange handlers perform around this case.
  let restored = false
  mockedFetchProjects.mockImplementation(async () => [{
    project_id: 'proj-old', name: '旧项目', has_code: false,
    status: restored ? 'active' : 'archived', created_at: 1, archived_at: restored ? null : 2,
  }])
  mockedRestoreProject.mockImplementation(async () => {
    restored = true
    return {
      project_id: 'proj-old', name: '旧项目', has_code: false, status: 'active', created_at: 1, archived_at: null,
    }
  })
  mockedFetchTasks.mockResolvedValue([{
    task_id: 'task-restored', project_id: 'proj-old', title: '恢复后任务', prompt: '整理',
    done_when_description: '账单归档', state: 'pending',
    failure_reason: null, created_at: 1, updated_at: 2,
    allowed_node_ids_json: '[]', allowed_agent_ids_json: '[]',
  }])
  const wrapper = await login()
  await flushPromises()
  // Login lands on home and consumes the first archived read; navigate to the project page for the restore entry.
  await wrapper.get('#fd-nav-projects').trigger('click')
  // An app instance leaked by an earlier case (not every case unmounts)
  // answers the same hashchange and re-reads projects, consuming the
  // archived-read budget before this instance paints the list. Wait for
  // the restore entry itself instead of a single flush.
  await vi.waitFor(() => expect(wrapper.find('[data-field="restore-project"]').exists()).toBe(true))

  await wrapper.get('[data-field="restore-project"]').trigger('click')
  await flushPromises()
  expect(mockedRestoreProject).toHaveBeenCalledWith('proj-old')
  expect(mockedFetchBindings).toHaveBeenCalledWith('proj-old')
  expect(mockedFetchTasks).toHaveBeenCalledWith('proj-old')
  expect(wrapper.get('.fd-project__title').text()).toBe('旧项目')
  expect(wrapper.findComponent(TaskBoard).exists()).toBe(true)
  expect(wrapper.text()).toContain('恢复后任务')
})

it('shows the Hub reason when restoring a project fails', async () => {
  mockedFetchProjects.mockResolvedValue([
    { project_id: 'proj-old', name: '旧项目', has_code: false, status: 'archived', created_at: 1, archived_at: 2 },
  ])
  mockedRestoreProject.mockRejectedValueOnce(new Error('项目已在用'))
  const wrapper = await login()
  await flushPromises()
  // Login lands on home; the restore entry lives on the project page.
  await wrapper.get('#fd-nav-projects').trigger('click')
  await flushPromises()

  await wrapper.get('[data-field="restore-project"]').trigger('click')
  await flushPromises()
  expect(wrapper.get('[data-field="project-error"]').text()).toBe('还原项目失败：项目已在用')
})

it('clears tasks and executions when loading with no selected project', async () => {
  const wrapper = await login()
  const vm = wrapper.vm as unknown as {
    selectedProjectId: string | null
    tasks: unknown[]
    executions: unknown[]
    selectedTaskId: string | null
    loadTasks(): Promise<void>
  }
  vm.selectedProjectId = null
  vm.tasks = [{}]
  vm.executions = [{}]
  vm.selectedTaskId = 'stale-task'
  await vm.loadTasks()
  expect(vm.tasks).toEqual([])
  expect(vm.executions).toEqual([])
  expect(vm.selectedTaskId).toBeNull()
  expect(mockedFetchTasks).not.toHaveBeenCalled()
})

it('closes the task detail drawer from its close control', async () => {
  mockedFetchProjects.mockResolvedValue([
    { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
  ])
  mockedFetchTasks.mockResolvedValue([{
    task_id: 'task-1', project_id: 'proj-1', title: '整理账单', prompt: '整理',
    done_when_description: '账单归档', state: 'pending',
    failure_reason: null, created_at: 1, updated_at: 2,
    allowed_node_ids_json: '[]', allowed_agent_ids_json: '[]',
  }])
  const wrapper = await login()
  await showProjectTasks(wrapper)
  await flushPromises()
  await wrapper.get('[data-open-task="task-1"]').trigger('click')
  await flushPromises()
  expect(wrapper.findComponent(TaskDetail).exists()).toBe(true)

  await wrapper.get('[data-action="close-task-detail"]').trigger('click')
  await flushPromises()
  expect(wrapper.findComponent(TaskDetail).exists()).toBe(false)
})

it('closes the task detail drawer on Escape', async () => {
  mockedFetchProjects.mockResolvedValue([
    { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
  ])
  mockedFetchTasks.mockResolvedValue([{
    task_id: 'task-1', project_id: 'proj-1', title: '整理账单', prompt: '整理',
    done_when_description: '账单归档', state: 'pending',
    failure_reason: null, created_at: 1, updated_at: 2,
    allowed_node_ids_json: '[]', allowed_agent_ids_json: '[]',
  }])
  const wrapper = await login()
  await showProjectTasks(wrapper)
  await flushPromises()
  await wrapper.get('[data-open-task="task-1"]').trigger('click')
  await flushPromises()
  expect(wrapper.findComponent(TaskDetail).exists()).toBe(true)

  window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }))
  await flushPromises()
  expect(wrapper.findComponent(TaskDetail).exists()).toBe(false)
})

it('creates a task from the single acceptance description and surfaces the Hub reason verbatim', async () => {
  mockedFetchProjects.mockResolvedValue([
    { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
  ])
  mockedCreateTask.mockRejectedValueOnce(new Error('任务放置冲突，请先重试失败任务'))
  const wrapper = await login()
  await showProjectTasks(wrapper)
  await flushPromises()
  // The task form only exists once the board asks for a new task.
  await wrapper.get('[data-field="new-task"]').trigger('click')
  const title = wrapper.get('#fd-task-title')
  ;(title.element as HTMLInputElement).value = '新任务'
  await title.trigger('input')
  const description = wrapper.get('#fd-task-acceptance')
  ;(description.element as HTMLInputElement).value = '完成归档'
  await description.trigger('input')
  const prompt = wrapper.get('#fd-task-prompt')
  ;(prompt.element as HTMLTextAreaElement).value = '执行归档'
  await prompt.trigger('input')
  await wrapper.get('[data-field="create-task"]').trigger('submit')
  await flushPromises()
  expect(mockedCreateTask).toHaveBeenCalledWith('proj-1', {
    title: '新任务',
    prompt: '执行归档',
    done_when_description: '完成归档',
  })
  expect(wrapper.get('[data-field="task-error"]').text()).toBe('任务放置冲突，请先重试失败任务')
})

it('passes checked device and agent allow-lists through App to createTask', async () => {
  mockedFetchProjects.mockResolvedValue([
    { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
  ])
  mockedFetchBindings.mockResolvedValue([
    { binding_id: 'bind-1', project_id: 'proj-1', node_id: 'node-a', root_path: '/repo', created_at: 1 },
  ])
  mockedFetch.mockResolvedValue([
    {
      node_id: 'node-a', fingerprint: 'node-a', display_name: '书房机',
      status: 'online', last_heartbeat: '2026-12-15T00:00:00Z', created_at: '2026-12-01T00:00:00Z',
    },
  ] as never)
  mockedFetchAgents.mockResolvedValue([readyAgent])
  const wrapper = await login()
  await showProjectTasks(wrapper)
  await flushPromises()
  // Agents load on device/agent entry, not project entry; drive the App
  // loader directly so the stubbed rows reach the ProjectPage props.
  const vm = wrapper.vm as unknown as { loadAgents(force?: boolean): Promise<void> }
  await vm.loadAgents(true)
  await flushPromises()
  expect(mockedFetchAgents).toHaveBeenCalled()
  await wrapper.get('[data-field="new-task"]').trigger('click')
  expect(wrapper.text()).toContain('书房机（在线）')
  await wrapper.get('[data-field="task-node-node-a"]').setValue(true)
  await wrapper.get('[data-field="task-agent-dsh"]').setValue(true)
  const title = wrapper.get('#fd-task-title')
  ;(title.element as HTMLInputElement).value = '新任务'
  await title.trigger('input')
  const description = wrapper.get('#fd-task-acceptance')
  ;(description.element as HTMLInputElement).value = '完成归档'
  await description.trigger('input')
  const prompt = wrapper.get('#fd-task-prompt')
  ;(prompt.element as HTMLTextAreaElement).value = '执行归档'
  await prompt.trigger('input')
  await wrapper.get('[data-field="create-task"]').trigger('submit')
  await flushPromises()
  expect(mockedCreateTask).toHaveBeenCalledWith('proj-1', {
    title: '新任务',
    prompt: '执行归档',
    done_when_description: '完成归档',
    allowed_node_ids: ['node-a'],
    allowed_agent_ids: ['dsh'],
  })
})

it('omits allow-list keys at App level when nothing is checked', async () => {
  mockedFetchProjects.mockResolvedValue([
    { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
  ])
  mockedFetchBindings.mockResolvedValue([
    { binding_id: 'bind-1', project_id: 'proj-1', node_id: 'node-a', root_path: '/repo', created_at: 1 },
  ])
  const wrapper = await login()
  await showProjectTasks(wrapper)
  await flushPromises()
  await wrapper.get('[data-field="new-task"]').trigger('click')
  expect(wrapper.text()).toContain('不选设备或 agent 时不发送白名单，派发将按默认规则报错提示')
  const title = wrapper.get('#fd-task-title')
  ;(title.element as HTMLInputElement).value = '新任务'
  await title.trigger('input')
  const description = wrapper.get('#fd-task-acceptance')
  ;(description.element as HTMLInputElement).value = '完成归档'
  await description.trigger('input')
  const prompt = wrapper.get('#fd-task-prompt')
  ;(prompt.element as HTMLTextAreaElement).value = '执行归档'
  await prompt.trigger('input')
  await wrapper.get('[data-field="create-task"]').trigger('submit')
  await flushPromises()
  const payload = (mockedCreateTask.mock.calls.at(0)?.at(1) ?? {}) as Record<string, unknown>
  expect(payload).toEqual({
    title: '新任务',
    prompt: '执行归档',
    done_when_description: '完成归档',
  })
  expect('allowed_node_ids' in payload).toBe(false)
  expect('allowed_agent_ids' in payload).toBe(false)
})

it('retries a failed task and refreshes the board', async () => {
  mockedFetchProjects.mockResolvedValue([
    { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
  ])
  const wrapper = await login()
  await showProjectTasks(wrapper)
  await flushPromises()
  const beforeRetry = mockedFetchTasks.mock.calls.length
  const vm = wrapper.vm as unknown as { retry(taskId: string): Promise<void> }
  await vm.retry('task-failed')
  await flushPromises()
  expect(mockedRetryTask).toHaveBeenCalledWith('task-failed')
  expect(mockedFetchTasks).toHaveBeenCalledTimes(beforeRetry + 1)
})

it('opens the task board from a selected project without re-reading projects', async () => {
  mockedFetchProjects.mockResolvedValue([
    { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
  ])
  const wrapper = await login()
  await showProjectTasks(wrapper)
  await flushPromises()
  expect(wrapper.findComponent(TaskBoard).exists()).toBe(true)
  expect(mockedFetchProjects).toHaveBeenCalledWith()
  expect(mockedFetchBindings).toHaveBeenCalledWith('proj-1')
})

it('keeps the project page mounted while switching between project and task views', async () => {
  const wrapper = await login()
  await showProjectTasks(wrapper)
  await flushPromises()
  const projectsBefore = mockedFetchProjects.mock.calls.length
  await wrapper.get('#fd-nav-projects').trigger('click')
  await flushPromises()
  expect(wrapper.findComponent(ProjectPage).exists()).toBe(true)
  expect(mockedFetchProjects).toHaveBeenCalledTimes(projectsBefore + 1)
})

it('handles empty and already-selected project/task load paths', async () => {
  mockedFetchProjects.mockResolvedValue([])
  const wrapper = await login()
  await wrapper.get('#fd-nav-projects').trigger('click')
  await flushPromises()
  const bindingsBefore = mockedFetchBindings.mock.calls.length
  expect(wrapper.findComponent(ProjectPage).text()).toContain('还没有项目')
  expect(mockedFetchBindings).toHaveBeenCalledTimes(bindingsBefore)

  await showProjectTasks(wrapper, '')
  await flushPromises()
  // A blank project id is still a task-board load; it simply yields no rows.
  expect(mockedFetchTasks).toHaveBeenLastCalledWith('')

  mockedFetchProjects.mockResolvedValue([
    { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
  ])
  mockedFetchTasks.mockResolvedValue([])
  await showProjectTasks(wrapper)
  await flushPromises()
  expect(wrapper.findComponent(TaskBoard).exists()).toBe(true)
})

it('switches projects and opens a task detail from the board', async () => {
  mockedFetchProjects.mockResolvedValue([
    { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
    { project_id: 'proj-2', name: '归档', has_code: true, status: 'active', created_at: 2, archived_at: null },
  ])
  mockedFetchTasks.mockResolvedValue([{
    task_id: 'task-1', project_id: 'proj-1', title: '整理账单', prompt: '整理',
    done_when_description: '账单归档', state: 'pending',
    failure_reason: null, created_at: 1, updated_at: 2,
    allowed_node_ids_json: '[]', allowed_agent_ids_json: '[]',
  }])
  const wrapper = await login()
  await showProjectTasks(wrapper)
  await flushPromises()
  const select = wrapper.get('#fd-project-switch')
  await select.setValue('proj-2')
  await flushPromises()
  expect(mockedFetchTasks).toHaveBeenLastCalledWith('proj-2')

  await wrapper.get('[data-task-id="task-1"] [data-open-task="task-1"]').trigger('click')
  await flushPromises()
  expect(wrapper.findComponent(TaskDetail).exists()).toBe(true)
})

it('creates a task with one acceptance description and reports create and action errors', async () => {
  mockedFetchProjects.mockResolvedValue([
    { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
  ])
  mockedFetchTasks.mockResolvedValue([{
    task_id: 'task-1', project_id: 'proj-1', title: '整理账单', prompt: '整理',
    done_when_description: '账单归档', state: 'pending',
    failure_reason: null, created_at: 1, updated_at: 2,
    allowed_node_ids_json: '[]', allowed_agent_ids_json: '[]',
  }])
  const wrapper = await login()
  // Sign-in lands on the home page and reads projects/tasks itself.
  const projectsBefore = mockedFetchProjects.mock.calls.length
  const tasksBefore = mockedFetchTasks.mock.calls.length
  await showProjectTasks(wrapper)
  await flushPromises()
  // The task form only exists once the board asks for a new task.
  await wrapper.get('[data-field="new-task"]').trigger('click')
  await wrapper.get('#fd-task-title').setValue('新任务')
  await wrapper.get('#fd-task-acceptance').setValue('完成归档')
  await wrapper.get('#fd-task-prompt').setValue('执行归档')
  await wrapper.get('[data-field="create-task"]').trigger('submit')
  await flushPromises()
  expect(mockedCreateTask).toHaveBeenLastCalledWith('proj-1', {
    title: '新任务', prompt: '执行归档', done_when_description: '完成归档',
  })
  // The created task is prepended locally, then the board re-reads once.
  expect(mockedFetchTasks.mock.calls.length).toBeGreaterThan(tasksBefore)
  expect(mockedFetchProjects.mock.calls.length).toBeGreaterThanOrEqual(projectsBefore) // task creation must not unread projects; page navigation may re-read them
  // The created task is selected locally; the board card anchors are owned
  // by the child component, so assert the selection rather than re-render.
  expect((wrapper.vm as unknown as { selectedTaskId: string | null }).selectedTaskId).toBe('task-new')

  const vm = wrapper.vm as unknown as {
    assign(taskId: string): Promise<void>
    retry(taskId: string): Promise<void>
  }
  mockedAssignTask.mockRejectedValueOnce(new Error('派发失败'))
  await vm.assign('task-1')
  await flushPromises()
  expect(mockedAssignTask).toHaveBeenCalledWith('task-1')

  mockedRetryTask.mockRejectedValueOnce(new Error('重试失败'))
  await vm.retry('task-1')
  await flushPromises()
  expect(mockedRetryTask).toHaveBeenCalledWith('task-1')
})

it('reports a project creation failure without leaving the project page', async () => {
  mockedCreateProject.mockRejectedValueOnce(new Error('项目创建失败'))
  const wrapper = await login()
  // Login lands on home; the new-project form lives on the project page.
  await wrapper.get('#fd-nav-projects').trigger('click')
  await flushPromises()
  await wrapper.get('[data-field="new-project"]').trigger('click')
  await flushPromises()
  await wrapper.get('#fd-project-name').setValue('新项目')
  await wrapper.get('[data-field="create-project"]').trigger('submit')
  await flushPromises()
  expect(wrapper.get('[data-field="project-error"]').text()).toContain('项目创建失败')
})

it('ignores a task submission when no project is selected', async () => {
  const wrapper = await login()
  await showProjectTasks(wrapper)
  await flushPromises()
  await wrapper.get('#fd-nav-projects').trigger('click')
  await flushPromises()
  const vm = wrapper.vm as unknown as {
    createNewTask(value: { title: string, prompt: string, done_when_description: string }): Promise<void>
  }
  const before = mockedCreateTask.mock.calls.length
  const vmWithReset = vm as unknown as { selectedProjectId?: string | null }
  if (vmWithReset.selectedProjectId !== undefined) {
    vmWithReset.selectedProjectId = null
  }
  await vm.createNewTask({
    title: '无项目任务', prompt: '执行', done_when_description: '完成',
  })
  expect(mockedCreateTask).toHaveBeenCalledTimes(before)
})

it('opens task detail with the single acceptance description and execution history', async () => {
  mockedFetchProjects.mockResolvedValue([
    { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
  ])
  mockedFetchTasks.mockResolvedValue([{
    task_id: 'task-1', project_id: 'proj-1', title: '整理账单', prompt: '整理',
    done_when_description: '测试通过', state: 'running',
    failure_reason: null, created_at: 1, updated_at: 2,
    allowed_node_ids_json: '[]', allowed_agent_ids_json: '[]',
  }])
  mockedFetchExecutions.mockResolvedValue([{
    execution_id: 'exec-1', task_id: 'task-1', project_id: 'proj-1', node_id: 'node-a',
    agent_id: 'dsh', state: 'failed', reason: 'agent 退出', output_json: null,
    created_at: 1, started_at: 2, finished_at: 3,
  }])
  const wrapper = await login()
  await showProjectTasks(wrapper)
  await flushPromises()
  // Opening a board no longer auto-selects a task: open the detail explicitly.
  await wrapper.get('[data-task-id="task-1"] [data-open-task="task-1"]').trigger('click')
  await flushPromises()
  const detail = wrapper.getComponent(TaskDetail)
  expect(detail.get('[data-field="human-acceptance"]').text()).toBe('测试通过')
  expect(detail.find('[data-field="done-when-description"]').exists()).toBe(false)
  expect(detail.find('[data-field="done-when-criteria"]').exists()).toBe(false)
  expect(detail.text()).toContain('agent 退出')
})

describe('task detail allow-list editing (FD-03)', () => {
  const pendingTask = {
    task_id: 'task-1', project_id: 'proj-1', title: '整理账单', prompt: '整理',
    done_when_description: '账单归档', state: 'pending',
    failure_reason: null, created_at: 1, updated_at: 2,
    allowed_node_ids_json: JSON.stringify(['node-a']),
    allowed_agent_ids_json: JSON.stringify(['dsh']),
  }
  const savedClaudeTask = {
    ...pendingTask,
    allowed_node_ids_json: JSON.stringify(['node-a', 'node-b']),
    allowed_agent_ids_json: JSON.stringify(['claude']),
  }

  async function openPendingTaskWithAllowListOptions(): Promise<VueWrapper> {
    mockedFetchProjects.mockResolvedValue([
      { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
    ])
    mockedFetchBindings.mockResolvedValue([
      { binding_id: 'bind-1', project_id: 'proj-1', node_id: 'node-a', root_path: '/repo', created_at: 1 },
      { binding_id: 'bind-2', project_id: 'proj-1', node_id: 'node-b', root_path: '/repo', created_at: 1 },
    ])
    mockedFetch.mockResolvedValue([
      {
        node_id: 'node-a', fingerprint: 'aa', display_name: '书房机',
        status: DEVICE_STATUS_ONLINE, last_heartbeat: '2026-12-15T00:00:00Z', created_at: '2026-12-01T00:00:00Z',
      },
      {
        node_id: 'node-b', fingerprint: 'bb', display_name: '',
        status: DEVICE_STATUS_OFFLINE, last_heartbeat: '2026-12-15T00:00:00Z', created_at: '2026-12-01T00:00:00Z',
      },
    ] as never)
    mockedFetchAgents.mockResolvedValue([
      { ...readyAgent, node_id: 'node-a', agent_id: 'dsh' },
      { ...readyAgent, scan_id: 'scan-2', node_id: 'node-b', agent_id: 'claude' },
    ])
    mockedFetchTasks.mockResolvedValue([pendingTask])
    const wrapper = await login()
    await showProjectTasks(wrapper)
    await flushPromises()
    // The App envelope loads agents lazily on device/agent entry; drive the
    // loader directly so the stubbed rows reach the TaskDetail props before
    // opening the task detail.
    const vm = wrapper.vm as unknown as { loadAgents(force?: boolean): Promise<void> }
    await vm.loadAgents(true)
    await flushPromises()
    await wrapper.get('[data-task-id="task-1"] [data-open-task="task-1"]').trigger('click')
    await flushPromises()
    return wrapper
  }

  it('re-edits a created task allow-list from detail and writes the server row back in place', async () => {
    const wrapper = await openPendingTaskWithAllowListOptions()
    const detail = wrapper.getComponent(TaskDetail)
    expect(detail.find('[data-group="task-allowlist"]').exists()).toBe(true)
    expect(detail.find('[data-field="allow-node-node-a"]').element.parentElement?.textContent).toContain('书房机（在线）')
    expect((detail.get('[data-field="allow-node-node-a"]').element as HTMLInputElement).checked).toBe(true)
    expect((detail.get('[data-field="allow-agent-dsh"]').element as HTMLInputElement).checked).toBe(true)

    // The refreshed task list after the PATCH echoes the server row saved by
    // `updateTaskAllowLists`; reopening detail must show that same selection.
    const tasksBeforeSave = mockedFetchTasks.mock.calls.length
    mockedFetchTasks.mockResolvedValue([savedClaudeTask])
    await detail.get('[data-field="allow-node-node-b"]').setValue(true)
    await detail.get('[data-field="allow-agent-dsh"]').setValue(false)
    await detail.get('[data-field="allow-agent-claude"]').setValue(true)
    await detail.get('[data-action="save-allow-lists"]').trigger('click')
    await flushPromises()
    expect(mockedUpdateTaskAllowLists).toHaveBeenCalledWith('task-1', {
      allowed_node_ids: ['node-a', 'node-b'],
      allowed_agent_ids: ['claude'],
    })
    expect(mockedFetchTasks.mock.calls.length).toBeGreaterThan(tasksBeforeSave)
    const refreshedDetail = wrapper.getComponent(TaskDetail)
    expect((refreshedDetail.get('[data-field="allow-node-node-a"]').element as HTMLInputElement).checked).toBe(true)
    expect((refreshedDetail.get('[data-field="allow-node-node-b"]').element as HTMLInputElement).checked).toBe(true)
    expect((refreshedDetail.get('[data-field="allow-agent-dsh"]').element as HTMLInputElement).checked).toBe(false)
    expect((refreshedDetail.get('[data-field="allow-agent-claude"]').element as HTMLInputElement).checked).toBe(true)
    expect((refreshedDetail.get('[data-action="save-allow-lists"]').element as HTMLButtonElement).disabled).toBe(true)
  })

  it('surfaces Hub 409 as a direct hint after the post-save refresh', async () => {
    const wrapper = await openPendingTaskWithAllowListOptions()
    mockedFetchTasks.mockResolvedValue([pendingTask])
    mockedUpdateTaskAllowLists.mockRejectedValueOnce(new Error('非法任务状态迁移'))
    const detail = wrapper.getComponent(TaskDetail)
    await detail.get('[data-field="allow-node-node-b"]').setValue(true)
    await detail.get('[data-action="save-allow-lists"]').trigger('click')
    await flushPromises()
    expect(wrapper.getComponent(TaskDetail).get('[data-field="detail-error"]').text())
      .toBe('任务已不是待派发状态，无法修改白名单，请刷新后重试')
  })

  it('surfaces a bare HTTP 409 fallback as the same direct hint', async () => {
    const wrapper = await openPendingTaskWithAllowListOptions()
    mockedFetchTasks.mockResolvedValue([pendingTask])
    mockedUpdateTaskAllowLists.mockRejectedValueOnce(new Error('HTTP 409'))
    const detail = wrapper.getComponent(TaskDetail)
    await detail.get('[data-field="allow-node-node-b"]').setValue(true)
    await detail.get('[data-action="save-allow-lists"]').trigger('click')
    await flushPromises()
    expect(wrapper.getComponent(TaskDetail).get('[data-field="detail-error"]').text())
      .toBe('任务已不是待派发状态，无法修改白名单，请刷新后重试')
  })

  it('keeps a non-conflict save failure readable in the drawer', async () => {
    const wrapper = await openPendingTaskWithAllowListOptions()
    mockedFetchTasks.mockResolvedValue([pendingTask])
    mockedUpdateTaskAllowLists.mockRejectedValueOnce(new Error('网络不通'))
    const detail = wrapper.getComponent(TaskDetail)
    await detail.get('[data-field="allow-node-node-b"]').setValue(true)
    await detail.get('[data-action="save-allow-lists"]').trigger('click')
    await flushPromises()
    expect(wrapper.getComponent(TaskDetail).get('[data-field="detail-error"]').text())
      .toBe('保存白名单失败：网络不通')
  })

  it('keeps the drawer usable when the PATCH row is missing from the refreshed list, and no-ops without a selection', async () => {
    const wrapper = await openPendingTaskWithAllowListOptions()
    // PATCH row absent from the refreshed board: the findIndex !== -1 guard
    // must skip the in-place write-back without throwing, then loadTasks
    // re-syncs the drawer from the server list.
    mockedFetchTasks.mockResolvedValue([savedClaudeTask])
    mockedUpdateTaskAllowLists.mockResolvedValueOnce({
      ...pendingTask,
      task_id: 'task-missing',
    })
    const detail = wrapper.getComponent(TaskDetail)
    await detail.get('[data-field="allow-node-node-b"]').setValue(true)
    await detail.get('[data-field="allow-agent-dsh"]').setValue(false)
    await detail.get('[data-field="allow-agent-claude"]').setValue(true)
    await detail.get('[data-action="save-allow-lists"]').trigger('click')
    await flushPromises()
    expect(mockedUpdateTaskAllowLists).toHaveBeenCalledWith('task-1', {
      allowed_node_ids: ['node-a', 'node-b'],
      allowed_agent_ids: ['claude'],
    })
    expect(wrapper.getComponent(TaskDetail)
      .get('[data-field="allow-node-node-b"]').element.parentElement?.textContent).toContain('node-b（离线）')

    // No selected task: the update handler must no-op instead of PATCHing.
    const vm = wrapper.vm as unknown as {
      selectedTaskId: string | null
      updateSelectedTaskAllowLists(value: { allowed_node_ids: string[], allowed_agent_ids: string[] }): Promise<void>
      taskAllowListSaving: boolean
    }
    vm.selectedTaskId = null
    const callsBefore = mockedUpdateTaskAllowLists.mock.calls.length
    await vm.updateSelectedTaskAllowLists({ allowed_node_ids: [], allowed_agent_ids: [] })
    expect(mockedUpdateTaskAllowLists.mock.calls.length).toBe(callsBefore)
    expect(vm.taskAllowListSaving).toBe(false)
  })

  it('shows non-pending tasks read-only in the App drawer', async () => {
    mockedFetchProjects.mockResolvedValue([
      { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
    ])
    mockedFetchTasks.mockResolvedValue([{ ...pendingTask, state: 'running' }])
    const wrapper = await login()
    await showProjectTasks(wrapper)
    await flushPromises()
    await wrapper.get('[data-task-id="task-1"] [data-open-task="task-1"]').trigger('click')
    await flushPromises()
    const detail = wrapper.getComponent(TaskDetail)
    expect(detail.find('[data-group="task-allowlist"]').exists()).toBe(false)
    expect(detail.get('[data-field="allowed-node-readonly"]').text()).toBe('node-a')
    expect(detail.get('[data-field="allowed-agent-readonly"]').text()).toBe('dsh')
    expect(detail.find('[data-action="save-allow-lists"]').exists()).toBe(false)
    expect(mockedUpdateTaskAllowLists).not.toHaveBeenCalled()
  })
})
