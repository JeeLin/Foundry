import {
  registerAppTestReset,
  mockedCancelSession,
  mockedCreateSession,
  mockedFetch,
  mockedFetchAgents,
  mockedFetchSessionEvents,
  mockedFetchSessions,
  mockedFetchTokens,
  mockedLogout,
  mockedSendPrompt,
  showSettings,
  submitAuthCredentials,
  login,
  showNewSession,
  showSessionList,
  readyAgent,
} from './App.test-support'

import { flushPromises, mount } from '@vue/test-utils'
import { describe, expect, it, vi } from 'vitest'
import App from './App.vue'

import LoginPanel from './components/LoginPanel.vue'

import type { AgentView } from './api'
import type { ConversationEvent } from './api'
import type { DeviceView as DeviceRecord } from './device-status'
import {
  SESSION_EXPIRED_MESSAGE,
} from './api'
registerAppTestReset()

describe('App', () => {
  it('lists sessions from the Hub and opens one on click', async () => {
    mockedFetchSessions.mockResolvedValue([
      { session_id: 'sess-1', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 },
    ])
    mockedFetchSessionEvents.mockResolvedValue([
      { seq: 1, kind: 'agent_message', text: '你好', tool_call: null },
    ])
    const wrapper = await login()
    await showSessionList(wrapper)

    // 会话列表已移入对话页：`agent @ device` 仍是唯一标签形状。
    const row = wrapper.get('[data-session-id="sess-1"]')
    expect(row.text()).toBe('dsh @ mac-mini')

    await row.trigger('click')
    await flushPromises()

    expect(mockedFetchSessionEvents).toHaveBeenCalledWith('sess-1', 0)
    const workspace = wrapper.get('[data-page="conversation-workspace"]')
    expect(workspace.text()).toContain('dsh @ mac-mini')
    expect(workspace.text()).toContain('你好')
    wrapper.unmount()
  })

  it('explains a session read failure and retries it', async () => {
    mockedFetchSessions.mockResolvedValue([
      { session_id: 'sess-1', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 },
    ])
    mockedFetchSessionEvents.mockRejectedValueOnce(new Error('连接中断'))
    const wrapper = await login()
    await showSessionList(wrapper)

    await wrapper.get('[data-session-id="sess-1"]').trigger('click')
    await flushPromises()

    const workspace = wrapper.get('[data-page="conversation-workspace"]')
    expect(workspace.text()).toContain('读取会话事件失败：连接中断')

    mockedFetchSessionEvents.mockResolvedValueOnce([])
    await workspace.get('.fd-error-block button').trigger('click')
    await flushPromises()
    expect(mockedFetchSessionEvents).toHaveBeenCalledTimes(2)
    expect(workspace.text()).toContain('还没有事件')
    wrapper.unmount()
  })

  it('polls events after the last seq and ignores regressions or stale sessions', async () => {
    mockedFetchSessions.mockResolvedValue([
      { session_id: 'sess-1', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 },
      { session_id: 'sess-2', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 },
    ])
    mockedFetchSessionEvents.mockImplementation(async (sessionId, after) => {
      if (after !== 0) {
        return sessionId === 'sess-1'
          ? [
              { seq: 2, kind: 'agent_message', text: '增量', tool_call: null },
              { seq: 1, kind: 'user_message', text: '旧事件', tool_call: null },
            ]
          : []
      }
      return [
        { seq: 1, kind: 'agent_message', text: `历史 ${sessionId}`, tool_call: null },
      ]
    })
    const wrapper = await login()
    await showSessionList(wrapper)
    vi.useFakeTimers()
    try {
      await wrapper.get('[data-session-id="sess-1"]').trigger('click')
      await flushPromises()
      expect(mockedFetchSessionEvents).toHaveBeenLastCalledWith('sess-1', 0)

      const vm = wrapper.vm as unknown as {
        sessionEventsLoading: boolean
        selectedSessionEvents: ConversationEvent[]
        openSession(id: string): Promise<void>
        startEventPolling(id: string): void
        stopEventPolling(): void
      }
      vm.sessionEventsLoading = true
      await vi.advanceTimersByTimeAsync(800)
      expect(mockedFetchSessionEvents).toHaveBeenLastCalledWith('sess-1', 0)
      vm.sessionEventsLoading = false
      vm.selectedSessionEvents = []
      await vi.advanceTimersByTimeAsync(800)
      expect(mockedFetchSessionEvents).toHaveBeenLastCalledWith('sess-1', 0)
      vm.selectedSessionEvents = [
        { seq: 1, kind: 'agent_message', text: '历史 sess-1', tool_call: null },
      ]
      const callsBeforeReopen = mockedFetchSessionEvents.mock.calls.length
      await vm.openSession('sess-1')
      expect(mockedFetchSessionEvents.mock.calls.length).toBe(callsBeforeReopen)

      await vi.advanceTimersByTimeAsync(800)
      const workspace = wrapper.get('[data-page="conversation-workspace"]')
      expect(mockedFetchSessionEvents).toHaveBeenLastCalledWith('sess-1', 1)
      expect(workspace.text()).toContain('增量')
      expect(workspace.text()).not.toContain('旧事件')
      expect(workspace.findAll('.fd-conversation__event')).toHaveLength(2)

      mockedFetchSessionEvents.mockImplementation(async () => [
        { seq: 0, kind: 'agent_message', text: '倒退事件', tool_call: null },
      ])
      await vi.advanceTimersByTimeAsync(800)
      expect(workspace.text()).not.toContain('倒退事件')
      expect(workspace.findAll('.fd-conversation__event')).toHaveLength(2)

      mockedFetchSessionEvents.mockRejectedValueOnce(new Error('轮询失败'))
      await vi.advanceTimersByTimeAsync(800)
      expect(workspace.text()).not.toContain('倒退事件')

      mockedFetchSessionEvents.mockImplementation(async (sessionId, after) =>
        after === 0
          ? [{ seq: 1, kind: 'agent_message', text: `历史 ${sessionId}`, tool_call: null }]
          : [],
      )
      const callsBeforeSwitch = mockedFetchSessionEvents.mock.calls.length
      await wrapper.get('[data-session-id="sess-2"]').trigger('click')
      await flushPromises()
      const callsAfterSwitch = mockedFetchSessionEvents.mock.calls.length
      await vi.advanceTimersByTimeAsync(800)
      // The old timer must not fire; the new session's timer is allowed to poll.
      expect(callsAfterSwitch).toBe(callsBeforeSwitch + 1)
      expect(mockedFetchSessionEvents.mock.calls.length).toBeGreaterThanOrEqual(callsAfterSwitch)

      vm.stopEventPolling()
      const callsBeforeStale = mockedFetchSessionEvents.mock.calls.length
      vm.startEventPolling('sess-stale')
      await vi.advanceTimersByTimeAsync(800)
      expect(mockedFetchSessionEvents.mock.calls.length).toBe(callsBeforeStale)
    } finally {
      wrapper.unmount()
      vi.useRealTimers()
    }
  })

  it('gates the session import entry on the selected agent capabilities', async () => {
    const capableAgent: AgentView = {
      ...readyAgent,
      scan_id: 'scan-capable',
      agent_id: 'agent-capable',
      capabilities: ['session/list', 'session/resume'],
    }
    const listOnlyAgent: AgentView = {
      ...readyAgent,
      scan_id: 'scan-listonly',
      agent_id: 'agent-listonly',
      capabilities: ['session/list'],
    }
    mockedFetchAgents.mockResolvedValue([readyAgent, capableAgent, listOnlyAgent])
    mockedFetchSessions.mockResolvedValue([])
    mockedFetchSessionEvents.mockResolvedValue([])
    const wrapper = await login()
    await (wrapper.vm as unknown as { loadAgents(): Promise<void> }).loadAgents()
    await showNewSession(wrapper)
    await flushPromises()

    const select = wrapper.get('#fd-new-session-agent')
    // 未选中 agent：无导入入口。
    expect(wrapper.find('[data-action="import-session"]').exists()).toBe(false)

    // 控制组：同时具备 list + resume → 导入入口出现。
    await select.setValue(JSON.stringify({ node_id: 'mac-mini', agent_id: 'agent-capable' }))
    await flushPromises()
    expect(wrapper.find('[data-action="import-session"]').exists()).toBe(true)

    // 实验组：只有 list 没有 resume → 入口消失（缺一能力即降级）。
    await select.setValue(JSON.stringify({ node_id: 'mac-mini', agent_id: 'agent-listonly' }))
    await flushPromises()
    expect(wrapper.find('[data-action="import-session"]').exists()).toBe(false)

    // 实验组：两种能力都没有 → 入口消失。
    await select.setValue(JSON.stringify({ node_id: 'mac-mini', agent_id: 'dsh' }))
    await flushPromises()
    expect(wrapper.find('[data-action="import-session"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('creates a session from the agent list and opens it', async () => {
    mockedFetchAgents.mockResolvedValue([readyAgent])
    mockedFetchSessions.mockResolvedValue([
      { session_id: 'sess-new', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 },
    ])
    mockedFetchSessionEvents.mockResolvedValue([])
    const wrapper = await login()
    await (wrapper.vm as unknown as { loadAgents(): Promise<void> }).loadAgents()
    await showNewSession(wrapper)
    await flushPromises()

    const form = wrapper.get('[data-field="new-session"]')
    expect((form.get('#fd-new-session-agent').element as HTMLSelectElement).value).toBe('')
    await form.get('#fd-new-session-agent').setValue(JSON.stringify({ node_id: 'mac-mini', agent_id: 'dsh' }))
    await form.get('#fd-new-session-cwd').setValue('/work')
    await form.trigger('submit')
    await flushPromises()

    expect(mockedCreateSession).toHaveBeenCalledWith('dsh', 'mac-mini', '/work')
    expect(mockedFetchSessions).toHaveBeenCalled()
    expect(wrapper.get('[data-page="conversation-workspace"]').text()).toContain('dsh @ mac-mini')
    wrapper.unmount()
  })

  it('routes the selected node when two nodes expose the same agent id', async () => {
    const otherAgent: AgentView = { ...readyAgent, node_id: 'mac-studio', scan_id: 'scan-2' }
    mockedFetchAgents.mockResolvedValue([readyAgent, otherAgent])
    const wrapper = await login()
    await (wrapper.vm as unknown as { loadAgents(): Promise<void> }).loadAgents()
    await showNewSession(wrapper)
    await flushPromises()

    const form = wrapper.get('[data-field="new-session"]')
    const select = form.get('#fd-new-session-agent')
    expect(select.findAll('option').map((option) => option.attributes('value'))).toEqual([
      '',
      JSON.stringify({ node_id: 'mac-mini', agent_id: 'dsh' }),
      JSON.stringify({ node_id: 'mac-studio', agent_id: 'dsh' }),
    ])
    expect(select.text()).toContain('dsh @ mac-mini')
    expect(select.text()).toContain('dsh @ mac-studio')

    await select.setValue(JSON.stringify({ node_id: 'mac-studio', agent_id: 'dsh' }))
    await form.get('#fd-new-session-cwd').setValue('/project')
    expect((form.get('button[type="submit"]').element as HTMLButtonElement).disabled).toBe(false)
    await form.trigger('submit')
    await flushPromises()
    expect(mockedCreateSession).toHaveBeenCalledWith('dsh', 'mac-studio', '/project')

    // Restoring the placeholder must not leave a stale node id behind.
    await select.setValue('')
    expect((form.get('button[type="submit"]').element as HTMLButtonElement).disabled).toBe(true)
    wrapper.unmount()
  })

  it('hides the new-session form when there is no agent', async () => {
    const wrapper = await login()
    await showNewSession(wrapper)
    await flushPromises()

    expect(wrapper.find('[data-field="new-session"]').exists()).toBe(false)
    // The former duplicate top-level no-agent banner is gone; that guidance
    // now lives only in ConversationWorkspace's empty state.
    expect(wrapper.find('[data-field="new-session-empty"]').exists()).toBe(false)
    expect(wrapper.find('[data-action="browse-devices"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('reports new-session failures without clearing the form', async () => {
    mockedFetchAgents.mockResolvedValue([readyAgent])
    mockedCreateSession.mockRejectedValueOnce(new Error('node 离线'))
    const wrapper = await login()
    await (wrapper.vm as unknown as { loadAgents(): Promise<void> }).loadAgents()
    await showNewSession(wrapper)
    await flushPromises()

    const form = wrapper.get('[data-field="new-session"]')
    await form.get('#fd-new-session-agent').setValue(JSON.stringify({ node_id: 'mac-mini', agent_id: 'dsh' }))
    await form.get('#fd-new-session-cwd').setValue('/work')
    await form.trigger('submit')
    await flushPromises()

    expect(wrapper.get('[data-field="new-session-error"]').text()).toBe('新建会话失败：node 离线')
    expect((form.get('#fd-new-session-cwd').element as HTMLInputElement).value).toBe('/work')
    wrapper.unmount()
  })

  it('sends prompts, clears the draft on success and preserves it on failure', async () => {
    mockedFetchSessions.mockResolvedValue([
      { session_id: 'sess-1', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 },
    ])
    mockedFetchSessionEvents.mockResolvedValue([])
    const wrapper = await login()
    await showSessionList(wrapper)
    await wrapper.get('[data-session-id="sess-1"]').trigger('click')
    await flushPromises()

    const workspace = wrapper.get('[data-page="conversation-workspace"]')
    const draft = workspace.get('[data-field="draft"]')
    await draft.setValue('继续')
    await workspace.get('[data-field="composer"]').trigger('submit')
    await flushPromises()
    expect(mockedSendPrompt).toHaveBeenCalledWith('sess-1', '继续')
    expect((workspace.get('[data-field="draft"]').element as HTMLTextAreaElement).value).toBe('')

    mockedSendPrompt.mockRejectedValueOnce(new Error('连接中断'))
    await workspace.get('[data-field="draft"]').setValue('再试一次')
    await workspace.get('[data-field="draft"]').trigger('keydown', { key: 'Enter' })
    await flushPromises()
    expect(workspace.get('[data-field="send-error"]').text()).toBe('发送失败：连接中断')
    expect((workspace.get('[data-field="draft"]').element as HTMLTextAreaElement).value).toBe('再试一次')
    wrapper.unmount()
  })

  it('cancels the current turn and reports cancel failures', async () => {
    mockedFetchSessions.mockResolvedValue([
      { session_id: 'sess-1', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 },
    ])
    mockedFetchSessionEvents.mockResolvedValue([])
    const wrapper = await login()
    await showSessionList(wrapper)
    await wrapper.get('[data-session-id="sess-1"]').trigger('click')
    await flushPromises()

    const workspace = wrapper.get('[data-page="conversation-workspace"]')
    await workspace.get('[data-action="cancel"]').trigger('click')
    await flushPromises()
    expect(mockedCancelSession).toHaveBeenCalledWith('sess-1')

    mockedCancelSession.mockRejectedValueOnce(new Error('确认超时'))
    await workspace.get('[data-action="cancel"]').trigger('click')
    await flushPromises()
    expect(workspace.get('[data-field="send-error"]').text()).toBe('停止失败：确认超时')
    wrapper.unmount()
  })

  it('ignores prompt and cancel actions without a selected session', async () => {
    const wrapper = await login()
    const sender = wrapper.vm as unknown as {
      sendSessionPrompt(text: string): Promise<void>
      cancelSessionPrompt(): Promise<void>
    }
    await sender.sendSessionPrompt('无人接收')
    await sender.cancelSessionPrompt()
    expect(mockedSendPrompt).not.toHaveBeenCalled()
    expect(mockedCancelSession).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('ignores a retry for a different session and a stale event load', async () => {
    const wrapper = await login()
    const vm = wrapper.vm as unknown as {
      retrySelectedSession(id: string): Promise<void>
      loadSessionEvents(id: string): Promise<void>
      selectedSessionId: string | undefined
      selectedSessionEvents: unknown[]
    }
    await vm.retrySelectedSession('sess-gone')
    expect(mockedFetchSessionEvents).not.toHaveBeenCalled()

    vm.selectedSessionId = 'sess-current'
    mockedFetchSessionEvents.mockResolvedValueOnce([
      { seq: 9, kind: 'agent_message', text: '不应出现', tool_call: null },
    ])
    await vm.loadSessionEvents('sess-old')
    expect(vm.selectedSessionEvents).toEqual([])
    wrapper.unmount()
  })

  it('clears session data on logout and does not show it after the next login', async () => {
    const session = { session_id: 'sess-leak', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 }
    mockedFetchSessions.mockResolvedValue([session])
    mockedFetchSessionEvents.mockResolvedValue([
      { seq: 1, kind: 'agent_message', text: '不该出现的旧消息', tool_call: null },
    ])
    const wrapper = await login()
    await showSessionList(wrapper)

    await wrapper.get('[data-session-id="sess-leak"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-page="conversation-workspace"]').text()).toContain('不该出现的旧消息')

    await wrapper.get('#fd-logout').trigger('click')
    await vi.waitFor(() => expect(mockedLogout).toHaveBeenCalledTimes(1))
    const vm = wrapper.vm as unknown as {
      sessions: unknown[]
      sessionError: string | undefined
      selectedSessionId: string | undefined
      selectedSessionEvents: unknown[]
      sessionEventsLoading: boolean
      sessionEventsError: string | undefined
      deviceLoad: { current: Promise<void> | undefined }
      agentLoad: { current: Promise<void> | undefined }
    }
    expect(vm.sessions).toEqual([])
    expect(vm.sessionError).toBeUndefined()
    expect(vm.selectedSessionId).toBeUndefined()
    expect(vm.selectedSessionEvents).toEqual([])
    expect(vm.sessionEventsLoading).toBe(false)
    expect(vm.sessionEventsError).toBeUndefined()
    expect(vm.deviceLoad.current).toBeUndefined()
    expect(vm.agentLoad.current).toBeUndefined()

    mockedFetchSessions.mockResolvedValue([])
    mockedFetchSessionEvents.mockResolvedValue([])
    const next = await submitAuthCredentials({
      fields: [{ selector: '#fd-password', value: 'secret' }],
    })
    await showSessionList(next)
    expect(next.find('[data-session-id="sess-leak"]').exists()).toBe(false)
    await showNewSession(next)
    await flushPromises()
    const workspace = next.get('[data-page="conversation-workspace"]')
    expect(workspace.find('[data-state="no-session"]').exists()).toBe(true)
    expect(workspace.text()).toContain('还没有会话')
    expect(workspace.text()).not.toContain('不该出现的旧消息')
    next.unmount()
  })

  it('does not rehydrate devices when a read resolves after logout', async () => {
    let resolveDevices: ((value: DeviceRecord[]) => void) | undefined
    mockedFetch.mockImplementationOnce(() => new Promise<DeviceRecord[]>((resolve) => {
      resolveDevices = resolve
    }))
    const wrapper = mount(App)
    await vi.waitFor(() => expect(wrapper.find('#fd-password').exists()).toBe(true))
    await wrapper.get('#fd-password').setValue('secret')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(1))
    expect(resolveDevices).toBeDefined()

    await wrapper.get('#fd-logout').trigger('click')
    await vi.waitFor(() => expect(mockedLogout).toHaveBeenCalledTimes(1))
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)
    // A fresh loader must start immediately; the old in-flight slot is gone.
    const loader = (wrapper.vm as unknown as { loadDevices(): Promise<void> }).loadDevices
    void loader.call(wrapper.vm)
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(2))

    resolveDevices?.([])
    await flushPromises()
    const vm = wrapper.vm as unknown as {
      devices: unknown[]
      deviceLoad: { current: Promise<void> | undefined }
    }
    expect(vm.devices).toEqual([])
    expect(vm.deviceLoad.current).toBeUndefined()
  })

  it('does not write a stale error into the next session after logout', async () => {
    let rejectDevices: ((reason?: unknown) => void) | undefined
    mockedFetch.mockImplementationOnce(() => new Promise<DeviceRecord[]>((_resolve, reject) => {
      rejectDevices = reject
    }))
    const wrapper = mount(App)
    await vi.waitFor(() => expect(wrapper.find('#fd-password').exists()).toBe(true))
    await wrapper.get('#fd-password').setValue('secret')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(1))
    expect(rejectDevices).toBeDefined()

    await wrapper.get('#fd-logout').trigger('click')
    await vi.waitFor(() => expect(mockedLogout).toHaveBeenCalledTimes(1))
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)

    // A fresh loader starts immediately; the old in-flight slot is gone. The
    // old request still rejects with a plain (non-expiry) error afterwards.
    const loader = (wrapper.vm as unknown as { loadDevices(): Promise<void> }).loadDevices
    void loader.call(wrapper.vm)
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(2))
    rejectDevices?.(new Error('old session failure'))
    await flushPromises()

    const vm = wrapper.vm as unknown as { deviceError: string | undefined }
    expect(vm.deviceError).toBeUndefined()
    wrapper.unmount()
  })

  it('returns to login when a session read reports an expired session', async () => {
    const wrapper = await login()
    mockedFetchSessions.mockRejectedValueOnce(new Error(SESSION_EXPIRED_MESSAGE))

    await showNewSession(wrapper)
    await flushPromises()

    expect(wrapper.find('#fd-login-form').exists()).toBe(true)
  })

  it('returns to login when session events report an expired session', async () => {
    mockedFetchSessions.mockResolvedValue([
      { session_id: 'sess-1', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 },
    ])
    mockedFetchSessionEvents.mockRejectedValueOnce(new Error(SESSION_EXPIRED_MESSAGE))
    const wrapper = await login()
    await showSessionList(wrapper)

    await wrapper.get('[data-session-id="sess-1"]').trigger('click')
    await flushPromises()

    expect(wrapper.find('#fd-login-form').exists()).toBe(true)
  })

  it('leads from the empty device list to the join page', async () => {
    const wrapper = await login()
    await showSettings(wrapper)
    await vi.waitFor(() => expect(wrapper.find('[data-empty-join]').exists()).toBe(true))

    await wrapper.get('[data-empty-join]').trigger('click')
    await flushPromises()

    expect(mockedFetchTokens).toHaveBeenCalled()
    expect(wrapper.find('[data-page="join-device"]').exists()).toBe(true)
  })

  it('reports a session list failure without losing the page', async () => {
    const wrapper = await login()
    mockedFetchSessions.mockRejectedValueOnce(new Error('网络不可达'))
    await showNewSession(wrapper)
    await flushPromises()

    // A session-list failure only affects the list panel, not the open workspace.
    expect(mockedFetchSessions).toHaveBeenCalledTimes(2)
    expect(wrapper.find('[data-page="conversation-workspace"]').exists()).toBe(true)
  })

  it('shares one loader lifecycle across sessions, events and tokens', async () => {
    const wrapper = await login()
    await flushPromises()
    const vm = wrapper.vm as unknown as {
      sessionError: string | undefined
      sessionEventsError: string | undefined
      tokenError: string | undefined
      sessionsLoading: boolean
      sessionEventsLoading: boolean
      tokensLoading: boolean
      tokenErrorRetryable: boolean
      loadSessions(): Promise<void>
      loadSessionEvents(id: string): Promise<void>
      loadTokens(): Promise<void>
    }

    // Each loader's failure goes through the same error-clear/loading/error/prefix path.
    mockedFetchSessions.mockRejectedValueOnce(new Error('sessions down'))
    mockedFetchSessionEvents.mockRejectedValueOnce(new Error('events down'))
    mockedFetchTokens.mockRejectedValueOnce(new Error('tokens down'))
    await vm.loadSessions()
    await vm.loadSessionEvents('sess-1')
    await vm.loadTokens()
    expect(vm.sessionError).toBe('读取会话失败：sessions down')
    expect(vm.sessionEventsError).toBe('读取会话事件失败：events down')
    expect(vm.tokenError).toBe('读取令牌失败：tokens down')
    expect(vm.tokenErrorRetryable).toBe(true)
    expect(vm.sessionsLoading).toBe(false)
    expect(vm.sessionEventsLoading).toBe(false)
    expect(vm.tokensLoading).toBe(false)

    // A successful re-entry clears every previous error before reading again,
    // and the token-only retryability flag is reset by the same helper.
    mockedFetchSessions.mockResolvedValueOnce([])
    mockedFetchSessionEvents.mockResolvedValueOnce([])
    mockedFetchTokens.mockResolvedValueOnce([])
    await vm.loadSessions()
    expect(vm.sessionError).toBeUndefined()
    await vm.loadSessionEvents('sess-1')
    expect(vm.sessionEventsError).toBeUndefined()
    await vm.loadTokens()
    expect(vm.tokenError).toBeUndefined()
    expect(vm.tokenErrorRetryable).toBe(false)
    wrapper.unmount()
  })
})
