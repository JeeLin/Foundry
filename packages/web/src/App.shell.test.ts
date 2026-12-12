import {
  registerAppTestReset,
  mockedCreateSession,
  mockedDemoteSession,
  mockedFetchAgents,
  mockedFetchExecutions,
  mockedFetchHome,
  mockedFetchProfiles,
  mockedFetchProjects,
  mockedFetchSessionEvents,
  mockedFetchSessions,
  mockedFetchTasks,
  mockedProbe,
  mockedPromoteSession,
  showSettings,
  appVm,
  login,
  showProjectTasks,
  showSessionList,
  probe,
} from './App.test-support'

import { flushPromises, mount } from '@vue/test-utils'
import { describe, expect, it, vi } from 'vitest'
import App from './App.vue'

import PageShell from './components/PageShell.vue'
import ProjectPage from './components/ProjectPage.vue'
import HomePage from './components/HomePage.vue'
import SettingsPage from './components/SettingsPage.vue'

import { PAGE_KEYS } from './page-key'
import { THEME_STORAGE_KEY } from './theme'
registerAppTestReset()

describe('App', () => {
  it('renders the page shell with three destinations and global actions in distinct regions', async () => {
    const wrapper = await login()
    const shell = wrapper.getComponent(PageShell)
    expect(PAGE_KEYS).toEqual(['home', 'project', 'settings'])
    expect(shell.findAll('.fd-siderail__nav-link').map((item) => item.attributes('id')))
      .toEqual(PAGE_KEYS.map((key) => `fd-nav-${key}`))
    expect(PAGE_KEYS.every((key) => shell.find(`#fd-nav-${key}`).exists())).toBe(true)
    expect(shell.get('#fd-nav-home').attributes('aria-current')).toBe('page')
    expect(shell.get('#fd-nav-conversation').text()).toContain('直接对话')
    expect(shell.find('#fd-refresh').exists()).toBe(true)
    expect(shell.find('#fd-change-password').exists()).toBe(true)
    expect(shell.find('#fd-logout').exists()).toBe(true)
    expect(wrapper.findComponent(HomePage).exists()).toBe(true)
    expect(wrapper.text()).not.toContain('阶段 0')
    expect(shell.text()).not.toContain('阶段')
    expect(wrapper.findComponent(SettingsPage).exists()).toBe(false)
    expect(shell.find('#fd-nav-task').exists()).toBe(false)
    expect(shell.find('.fd-sidebar').exists()).toBe(false)
    expect(shell.find('[data-session-id]').exists()).toBe(false)
  })

  it('starts on the page named by the initial URL hash', async () => {
    window.location.hash = '#/project'
    mockedProbe.mockResolvedValue(probe('authenticated'))
    const wrapper = mount(App)
    try {
      await flushPromises()
      expect(appVm(wrapper).activePage).toBe('project')
      expect(wrapper.findComponent(ProjectPage).exists()).toBe(true)
    } finally {
      wrapper.unmount()
      window.location.hash = ''
    }
  })

  it('updates the URL hash when navigate changes the page', async () => {
    mockedProbe.mockResolvedValue(probe('authenticated'))
    const wrapper = mount(App)
    try {
      await flushPromises()
      await appVm(wrapper).navigate('settings')
      expect(window.location.hash).toBe('#/settings')
      expect(appVm(wrapper).activePage).toBe('settings')
    } finally {
      wrapper.unmount()
      window.location.hash = ''
    }
  })

  it('syncs the active page on hashchange (browser back/forward)', async () => {
    mockedProbe.mockResolvedValue(probe('authenticated'))
    const wrapper = mount(App)
    try {
      await flushPromises()
      window.location.hash = '#/project'
      window.dispatchEvent(new Event('hashchange'))
      await flushPromises()
      expect(appVm(wrapper).activePage).toBe('project')
      expect(wrapper.findComponent(ProjectPage).exists()).toBe(true)
    } finally {
      wrapper.unmount()
      window.location.hash = ''
    }
  })

  it('falls back to the home page for an invalid hash', async () => {
    window.location.hash = '#/unknown'
    mockedProbe.mockResolvedValue(probe('authenticated'))
    const wrapper = mount(App)
    try {
      await flushPromises()
      expect(appVm(wrapper).activePage).toBe('home')
      expect(wrapper.findComponent(HomePage).exists()).toBe(true)
    } finally {
      wrapper.unmount()
      window.location.hash = ''
    }
  })

  it('does not bypass login with a hash and restores the hashed page after login', async () => {
    window.location.hash = '#/settings'
    const wrapper = mount(App)
    try {
      await vi.waitFor(() => expect(wrapper.find('#fd-login-form').exists()).toBe(true))
      expect(wrapper.findComponent(PageShell).exists()).toBe(false)
      await wrapper.get('#fd-password').setValue('secret')
      await wrapper.get('form').trigger('submit')
      await vi.waitFor(() => expect(wrapper.findComponent(SettingsPage).exists()).toBe(true))
      expect(appVm(wrapper).activePage).toBe('settings')
    } finally {
      wrapper.unmount()
      window.location.hash = ''
    }
  })

  it('renders settings sections with a real resource-library panel', async () => {
    const wrapper = await login()
    await wrapper.get('#fd-nav-settings').trigger('click')
    await flushPromises()

    const settings = wrapper.getComponent(SettingsPage)
    expect(settings.find('[data-state="settings-device"]').exists()).toBe(true)
    expect(settings.findAll('.fd-settings__tab').map((tab) => tab.attributes('id')))
      .toEqual(expect.arrayContaining(['fd-settings-device', 'fd-settings-agent', 'fd-settings-library']))
    expect(settings.get('#fd-settings-device').attributes('aria-current')).toBe('true')

    await settings.get('#fd-settings-agent').trigger('click')
    await flushPromises()
    expect(settings.find('[data-state="settings-agent"]').exists()).toBe(true)
    expect(settings.get('#fd-settings-agent').attributes('aria-current')).toBe('true')

    await settings.get('#fd-settings-library').trigger('click')
    await flushPromises()
    expect(settings.get('[data-state="settings-library"]').text()).not.toContain('下一阶段提供')
    expect(settings.get('#fd-settings-library').attributes('aria-current')).toBe('true')
    expect(wrapper.get('#fd-nav-settings').attributes('aria-current')).toBe('page')
  })

  it('applies a picked theme to the document and persists it', async () => {
    window.localStorage.clear()
    const wrapper = await login()
    document.documentElement.removeAttribute('data-theme')

    await wrapper.get('#fd-theme-toggle').trigger('click')

    expect(document.documentElement.dataset.theme).toBe('eye')
    expect(window.localStorage.getItem(THEME_STORAGE_KEY)).toBe('eye')
  })

  it('refreshes projects and home from the home page shell', async () => {
    const wrapper = await login()
    const beforeProjects = mockedFetchProjects.mock.calls.length
    const beforeHome = mockedFetchHome.mock.calls.length
    await wrapper.get('#fd-refresh').trigger('click')
    await flushPromises()
    expect(mockedFetchProjects.mock.calls.length).toBeGreaterThan(beforeProjects)
    expect(mockedFetchHome.mock.calls.length).toBeGreaterThan(beforeHome)
    expect(wrapper.findComponent(HomePage).exists()).toBe(true)
  })

  it('files a home draft and opens a fresh conversation seeded with the prompt', async () => {
    const wrapper = await login()
    mockedFetchSessions.mockClear()
    await wrapper.get('#fd-home-prompt').setValue('写周报')
    await wrapper.get('[data-testid="home-composer"]').trigger('submit')
    await flushPromises()
    const vm = appVm(wrapper) as unknown as {
      conversationOpen: boolean
      selectedSessionId: string | undefined
      newSessionCwd: string
      homeFeedback: string | undefined
    }
    expect(vm.conversationOpen).toBe(true)
    expect(vm.selectedSessionId).toBe('')
    expect(vm.newSessionCwd).toBe('写周报')
    expect(mockedFetchSessions).toHaveBeenCalled()
    wrapper.unmount()
  })

  it('loads environment profiles for a filed project into the new-session form', async () => {
    mockedFetchProjects.mockResolvedValue([
      { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
    ])
    // The new-session form only renders when an agent probe exists.
    mockedFetchAgents.mockResolvedValue([
      { scan_id: 'scan-1', node_id: 'mac-mini', agent_id: 'dsh', state: 'ready', capabilities: [], note: null, detected_bin: '/usr/bin/dsh', is_custom: false, scanned_at: '2026-11-28T01:02:03.000Z' },
    ])
    const wrapper = await login()
    // Arm the profile value after login (beforeEach resets it to []), so both
    // the HomePage watch and App's openHomeDraft observe the same profile.
    mockedFetchProfiles.mockResolvedValue([
      { profile_id: 'env-1', project_id: 'proj-1', name: '写作环境', agent_id: 'dsh', provider_id: null, config_id: null, pre_actions_json: null, mcp_ids: [], skill_ids: [], created_at: 1, updated_at: 1 },
    ])
    await (wrapper.vm as unknown as { navigate(p: string): Promise<void> }).navigate('home')
    await flushPromises()
    await wrapper.get('#fd-home-project').setValue('proj-1')
    await wrapper.get('#fd-home-prompt').setValue('整理资料')
    await wrapper.get('[data-testid="home-composer"]').trigger('submit')
    await flushPromises()
    expect(mockedFetchProfiles).toHaveBeenCalledWith('proj-1')
    const vm = wrapper.vm as unknown as { profileOptions: { name: string }[], conversationOpen: boolean }
    expect(vm.profileOptions.map((p) => p.name)).toEqual(['写作环境'])
    expect(vm.conversationOpen).toBe(true)
    expect(wrapper.find('[data-field="new-session-profile"]').exists()).toBe(true)
    expect(wrapper.get('[data-field="new-session-profile"]').text()).toContain('写作环境')
    await wrapper.get('[data-field="new-session-profile"]').setValue('env-1')
    expect((wrapper.vm as unknown as { newSessionProfileId: string }).newSessionProfileId).toBe('env-1')
    mockedFetchSessionEvents.mockResolvedValue([])
    await wrapper.get('#fd-new-session-agent').setValue(JSON.stringify({ node_id: 'mac-mini', agent_id: 'dsh' }))
    await wrapper.get('#fd-new-session-cwd').setValue('/work')
    await wrapper.get('[data-field="new-session"]').trigger('submit')
    await flushPromises()
    expect(mockedCreateSession).toHaveBeenCalledWith('dsh', 'mac-mini', '/work', 'env-1')
    wrapper.unmount()
  })

  it('opens the new-session form without profiles when profile loading fails', async () => {
    mockedFetchProjects.mockResolvedValue([
      { project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active', created_at: 1, archived_at: null },
    ])
    mockedFetchAgents.mockResolvedValue([
      { scan_id: 'scan-1', node_id: 'mac-mini', agent_id: 'dsh', state: 'ready', capabilities: [], note: null, detected_bin: '/usr/bin/dsh', is_custom: false, scanned_at: '2026-11-28T01:02:03.000Z' },
    ])
    const wrapper = await login()
    mockedFetchProfiles.mockRejectedValue(new Error('profiles unavailable'))
    await (wrapper.vm as unknown as { navigate(p: string): Promise<void> }).navigate('home')
    await flushPromises()
    await wrapper.get('#fd-home-project').setValue('proj-1')
    await wrapper.get('#fd-home-prompt').setValue('整理资料')
    await wrapper.get('[data-testid="home-composer"]').trigger('submit')
    await flushPromises()
    const vm = wrapper.vm as unknown as { profileOptions: unknown[], conversationOpen: boolean }
    expect(vm.conversationOpen).toBe(true)
    expect(vm.profileOptions).toEqual([])
    expect(wrapper.find('[data-field="new-session-profile"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('blocks promote without acceptance text and surfaces failures', async () => {
    mockedFetchSessions.mockResolvedValue([
      { session_id: 'sess-1', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 },
    ])
    mockedFetchSessionEvents.mockResolvedValue([
      { seq: 1, kind: 'agent_message', text: '你好', tool_call: null },
    ])
    const wrapper = await login()
    await showSessionList(wrapper)
    await wrapper.get('[data-session-id="sess-1"]').trigger('click')
    await flushPromises()

    await wrapper.get('[data-action="promote-session"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-field="promote-form"]').exists()).toBe(true)

    await wrapper.get('[data-action="submit-promote"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-field="promote-error"]').text()).toContain('请填写验收说明')
    expect(mockedPromoteSession).not.toHaveBeenCalled()

    await wrapper.get('[data-field="promote-needs-human"]').setValue(false)
    await wrapper.get('[data-field="promote-prompt"]').setValue('按标题执行')
    await wrapper.get('[data-field="promote-done-when"]').setValue('交付齐备且可验收')
    mockedPromoteSession.mockRejectedValueOnce(new Error('会话不存在'))
    await wrapper.get('[data-action="submit-promote"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-field="promote-error"]').text()).toContain('转为任务失败：会话不存在')
    expect(mockedPromoteSession).toHaveBeenCalledWith('sess-1', {
      prompt: '按标题执行',
      done_when_description: '交付齐备且可验收',
      needs_human_acceptance: false,
    })

    await wrapper.get('[data-field="promote-prompt"]').setValue('')
    await wrapper.get('[data-field="promote-done-when"]').setValue('交付齐备且可验收')
    await wrapper.get('[data-action="submit-promote"]').trigger('click')
    await flushPromises()
    expect(mockedPromoteSession).toHaveBeenLastCalledWith('sess-1', {
      done_when_description: '交付齐备且可验收',
      needs_human_acceptance: false,
    })
    expect(wrapper.find('[data-field="promote-form"]').exists()).toBe(false)
    expect(wrapper.get('[data-state="promote-feedback"]').text()).toBe('已转为任务')
    wrapper.unmount()
  })

  it('cancels promote and ignores submit without a selected session', async () => {
    mockedFetchSessions.mockResolvedValue([
      { session_id: 'sess-1', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 },
    ])
    mockedFetchSessionEvents.mockResolvedValue([
      { seq: 1, kind: 'agent_message', text: '你好', tool_call: null },
    ])
    const wrapper = await login()
    await showSessionList(wrapper)
    await wrapper.get('[data-session-id="sess-1"]').trigger('click')
    await flushPromises()
    await wrapper.get('[data-action="promote-session"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-field="promote-form"]').exists()).toBe(true)
    await wrapper.get('[data-action="cancel-promote"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-field="promote-form"]').exists()).toBe(false)

    // The guard runs before any request: clear the selection (empty string,
    // as openHomeDraft leaves it) and submit through the exposed handler.
    const vm = wrapper.vm as unknown as {
      selectedSessionId: string | undefined
      submitPromote(): Promise<void>
    }
    vm.selectedSessionId = ''
    await vm.submitPromote()
    expect(mockedPromoteSession).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('demotes a pending task from the board and surfaces failures in place', async () => {
    mockedFetchProjects.mockResolvedValue([
      {
        project_id: 'proj-1',
        name: 'Alpha',
        has_code: false,
        status: 'active',
        created_at: 1,
        archived_at: null,
      },
    ])
    mockedFetchTasks.mockResolvedValue([
      {
        task_id: 'task-1',
        project_id: 'proj-1',
        title: '整理发布说明',
        prompt: '写好发布说明',
        done_when_description: '交付齐备',
        state: 'pending',
        failure_reason: null,
        created_at: 1,
        updated_at: 1,
      },
    ])
    mockedFetchExecutions.mockResolvedValue([])
    const wrapper = await login()
    await showProjectTasks(wrapper, 'proj-1')
    await flushPromises()

    const beforeFetchHome = mockedFetchHome.mock.calls.length
    await wrapper.get('[data-demote="task-1"]').trigger('click')
    await flushPromises()
    expect(mockedDemoteSession).toHaveBeenCalledWith('task-1')
    expect(mockedFetchHome.mock.calls.length).toBeGreaterThan(beforeFetchHome)

    mockedDemoteSession.mockRejectedValueOnce(new Error('退回被拒'))
    await wrapper.get('[data-demote="task-1"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-field="task-error"]').text()).toContain('退回对话失败：退回被拒')

    // Without a selected project the success path reloads home only; the
    // board refresh is skipped instead of fetching tasks for a null id.
    mockedFetchTasks.mockClear()
    const vm = wrapper.vm as unknown as { selectedProjectId: string | null }
    vm.selectedProjectId = null
    await wrapper.get('[data-demote="task-1"]').trigger('click')
    await flushPromises()
    expect(mockedFetchTasks).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('opens a session from a home pending card', async () => {
    mockedFetchHome.mockResolvedValue({
      pending: [
        {
          session_id: 'sess-card',
          project_id: 'proj-1',
          title: '待处理卡片',
          prompt: '处理这张卡片',
          done_when_description: '',
          needs_human_acceptance: true,
          state: 'pending',
          updated_at: 1,
        },
      ],
      running: [],
      review: [],
      recent: [],
    })
    mockedFetchSessionEvents.mockResolvedValue([
      { seq: 1, kind: 'agent_message', text: '卡片打开', tool_call: null },
    ])
    const wrapper = await login()
    await flushPromises()
    const card = wrapper.get('[data-session-id="sess-card"]')
    await card.trigger('click')
    await flushPromises()
    expect(mockedFetchSessionEvents).toHaveBeenCalledWith('sess-card', 0)
    expect(wrapper.get('[data-page="conversation-workspace"]').text()).toContain('卡片打开')
    wrapper.unmount()
  })

  it('runs the page-level agent retry from the settings agent panel', async () => {
    const wrapper = await login()
    await showSettings(wrapper)
    // Sign-in already read agents successfully; arm the one-shot failure for
    // the tab switch read alone, mirroring the device-row retry test above.
    mockedFetchAgents.mockRejectedValueOnce(new Error('读取失败'))
    await wrapper.get('#fd-settings-agent').trigger('click')
    await vi.waitFor(() => expect(wrapper.find('[data-agent-retry-button]').exists()).toBe(true))
    const before = mockedFetchAgents.mock.calls.length
    await wrapper.get('[data-agent-retry-button]').trigger('click')
    await vi.waitFor(() => expect(mockedFetchAgents.mock.calls.length).toBeGreaterThan(before))
    wrapper.unmount()
  })
})
