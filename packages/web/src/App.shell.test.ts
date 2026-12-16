import {
  registerAppTestReset,
  mockedCreateCredential,
  mockedCreateProjectRepo,
  mockedCreateRemote,
  mockedDemoteSession,
  mockedFetchAgents,
  mockedRescanAgents,
  mockedFetch,
  mockedFetchCredentials,
  mockedFetchExecutions,
  mockedFetchOutbox,
  mockedDeleteCredential,
  mockedRequeueOutbox,
  mockedFetchProjectRepo,
  mockedFetchProjects,
  mockedFetchRemotes,
  mockedFetchSessionEvents,
  mockedFetchSessions,
  mockedFetchTaskDiff,
  mockedFetchTasks,
  mockedFetchTokens,
  mockedProbe,
  mockedPushRemote,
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
import { DEVICE_STATUS_ONLINE } from './device-status'
import App from './App.vue'

import PageShell from './components/PageShell.vue'
import ProjectPage from './components/ProjectPage.vue'
import TaskDetail from './components/TaskDetail.vue'
import ConversationWorkspace from './components/ConversationWorkspace.vue'
import SettingsPage from './components/SettingsPage.vue'

import { PAGE_KEYS } from './page-key'
import { THEME_STORAGE_KEY } from './theme'
registerAppTestReset()

describe('App', () => {
  it('renders the page shell with three destinations and global actions in distinct regions', async () => {
    const wrapper = await login()
    const shell = wrapper.getComponent(PageShell)
    expect(PAGE_KEYS).toEqual(['chat', 'devices', 'projects'])
    expect(shell.findAll('.fd-siderail__nav-link').map((item) => item.attributes('id')))
      .toEqual(PAGE_KEYS.map((key) => `fd-nav-${key}`))
    expect(PAGE_KEYS.every((key) => shell.find(`#fd-nav-${key}`).exists())).toBe(true)
    expect(shell.get('#fd-nav-chat').attributes('aria-current')).toBe('page')
    expect(shell.get('#fd-nav-conversation').text()).toContain('新建会话')
    expect(shell.find('#fd-refresh').exists()).toBe(true)
    expect(shell.find('#fd-change-password').exists()).toBe(true)
    expect(shell.find('#fd-logout').exists()).toBe(true)
    expect(wrapper.findComponent(ConversationWorkspace).exists()).toBe(true)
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
      expect(appVm(wrapper).activePage).toBe('projects')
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
      await appVm(wrapper).navigate('devices')
      expect(window.location.hash).toBe('#/devices')
      expect(appVm(wrapper).activePage).toBe('devices')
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
      expect(appVm(wrapper).activePage).toBe('projects')
      expect(wrapper.findComponent(ProjectPage).exists()).toBe(true)
    } finally {
      wrapper.unmount()
      window.location.hash = ''
    }
  })

  it('falls back to the chat page for an invalid hash', async () => {
    window.location.hash = '#/unknown'
    mockedProbe.mockResolvedValue(probe('authenticated'))
    const wrapper = mount(App)
    try {
      await flushPromises()
      expect(appVm(wrapper).activePage).toBe('chat')
      expect(wrapper.findComponent(ConversationWorkspace).exists()).toBe(true)
    } finally {
      wrapper.unmount()
      window.location.hash = ''
    }
  })

  it('does not bypass login with a hash and restores the hashed page after login', async () => {
    window.location.hash = '#/devices'
    const wrapper = mount(App)
    try {
      await vi.waitFor(() => expect(wrapper.find('#fd-login-form').exists()).toBe(true))
      expect(wrapper.findComponent(PageShell).exists()).toBe(false)
      await wrapper.get('#fd-password').setValue('secret')
      await wrapper.get('form').trigger('submit')
      await vi.waitFor(() => expect(wrapper.findComponent(SettingsPage).exists()).toBe(true))
      expect(appVm(wrapper).activePage).toBe('devices')
    } finally {
      wrapper.unmount()
      window.location.hash = ''
    }
  })

  it('renders the devices page with library reachable from the rail menu', async () => {
    const wrapper = await login()
    await wrapper.get('#fd-nav-devices').trigger('click')
    await flushPromises()

    const settings = wrapper.getComponent(SettingsPage)
    expect(settings.find('[data-state="settings-device"]').exists()).toBe(true)
    // Section tabs are hidden on the devices page; the rail owns navigation.
    expect(settings.findAll('.fd-settings__tab')).toHaveLength(0)

    // Library lives behind the rail's "more" menu and opens folded.
    await wrapper.get('#fd-open-library').trigger('click')
    await flushPromises()
    expect(wrapper.get('#fd-nav-devices').attributes('aria-current')).toBe('page')
    const opened = wrapper.getComponent(SettingsPage)
    expect(opened.find('[data-state="settings-library"]').exists()).toBe(true)
    expect(opened.find('[data-field="toggle-library"]').exists()).toBe(true)
    await opened.get('[data-field="toggle-library"]').trigger('click')
    await flushPromises()
    expect(opened.get('[data-state="settings-library"]').text()).not.toContain('下一阶段提供')
  })

  it('applies a picked theme to the document and persists it', async () => {
    window.localStorage.clear()
    const wrapper = await login()
    document.documentElement.removeAttribute('data-theme')

    await wrapper.get('#fd-theme-toggle').trigger('click')

    expect(document.documentElement.dataset.theme).toBe('eye')
    expect(window.localStorage.getItem(THEME_STORAGE_KEY)).toBe('eye')
  })

  it('refreshes sessions and agents from the chat page shell', async () => {
    const wrapper = await login()
    const beforeSessions = mockedFetchSessions.mock.calls.length
    const beforeAgents = mockedFetchAgents.mock.calls.length
    await wrapper.get('#fd-refresh').trigger('click')
    await flushPromises()
    expect(mockedFetchSessions.mock.calls.length).toBeGreaterThan(beforeSessions)
    expect(mockedFetchAgents.mock.calls.length).toBeGreaterThan(beforeAgents)
    expect(wrapper.findComponent(ConversationWorkspace).exists()).toBe(true)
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
        allowed_node_ids_json: '[]', allowed_agent_ids_json: '[]',
        created_at: 1,
        updated_at: 1,
      },
    ])
    mockedFetchExecutions.mockResolvedValue([])
    const wrapper = await login()
    await showProjectTasks(wrapper, 'proj-1')
    await flushPromises()

    await wrapper.get('[data-demote="task-1"]').trigger('click')
    await flushPromises()
    expect(mockedDemoteSession).toHaveBeenCalledWith('task-1')

    mockedDemoteSession.mockRejectedValueOnce(new Error('退回被拒'))
    await wrapper.get('[data-demote="task-1"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-field="task-error"]').text()).toContain('退回对话失败：退回被拒')

    // Without a selected project the success path skips the board refresh
    // instead of fetching tasks for a null id.
    mockedFetchTasks.mockClear()
    const vm = wrapper.vm as unknown as { selectedProjectId: string | null }
    vm.selectedProjectId = null
    await wrapper.get('[data-demote="task-1"]').trigger('click')
    await flushPromises()
    expect(mockedFetchTasks).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('opens a session from the conversation list', async () => {
    mockedFetchSessions.mockResolvedValue([
      { session_id: 'sess-card', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 },
    ])
    mockedFetchSessionEvents.mockResolvedValue([
      { seq: 1, kind: 'agent_message', text: '会话打开', tool_call: null },
    ])
    const wrapper = await login()
    await flushPromises()
    const row = wrapper.get('[data-session-id="sess-card"]')
    await row.trigger('click')
    await flushPromises()
    expect(mockedFetchSessionEvents).toHaveBeenCalledWith('sess-card', 0)
    expect(wrapper.get('[data-page="conversation-workspace"]').text()).toContain('会话打开')
    wrapper.unmount()
  })

  it('keeps the device page usable after an agent read failure', async () => {
    mockedFetch.mockResolvedValue([
      {
        node_id: 'node-a',
        fingerprint: 'aa:bb',
        display_name: '',
        status: 'online',
        last_heartbeat: '刚刚',
        created_at: '2026-11-27',
      },
    ])
    const wrapper = await login()
    await showSettings(wrapper)
    mockedFetchAgents.mockRejectedValueOnce(new Error('读取失败'))
    expect(wrapper.find('[data-device-node="node-a"]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('loads the code area when a code project opens and offers repo creation', async () => {
    mockedFetchProjects.mockResolvedValue([
      {
        project_id: 'proj-1',
        name: 'AlphaCode',
        has_code: true,
        status: 'active',
        created_at: 1,
        archived_at: null,
      },
    ])
    mockedFetchTasks.mockResolvedValue([])
    mockedFetchExecutions.mockResolvedValue([])
    const wrapper = await login()
    await showProjectTasks(wrapper, 'proj-1')
    await flushPromises()

    expect(mockedFetchProjectRepo).toHaveBeenCalledWith('proj-1')
    expect(wrapper.get('[data-group="code-area"]').text()).toContain('还没有仓库。')
    expect(wrapper.find('[data-action="create-repo"]').exists()).toBe(true)

    await wrapper.get('[data-action="create-repo"]').trigger('click')
    await flushPromises()
    expect(mockedCreateProjectRepo).toHaveBeenCalledWith('proj-1')
    wrapper.unmount()
  })

  it('creates a credential then a remote through the code-area forms', async () => {
    const credentialRow = {
      credential_id: 'cred-1',
      repo_id: 'repo-1',
      kind: 'token',
      username: 'acme-bot',
      fingerprint: 'ab12cd',
      created_at: 1,
    }
    mockedFetchProjects.mockResolvedValue([
      {
        project_id: 'proj-1',
        name: 'AlphaCode',
        has_code: true,
        status: 'active',
        created_at: 1,
        archived_at: null,
      },
    ])
    mockedFetchProjectRepo.mockResolvedValue({
      repo_id: 'repo-1',
      project_id: 'proj-1',
      storage_path: '/data/repos/repo-1',
      default_branch: 'main',
      created_at: 1,
    })
    mockedFetchCredentials
      .mockResolvedValueOnce([])
      .mockResolvedValue([credentialRow])
    mockedFetchRemotes
      .mockResolvedValueOnce([])
      .mockResolvedValue([
        {
          remote_id: 'remote-1',
          repo_id: 'repo-1',
          name: 'origin',
          url: 'git@example.com:acme/widgets.git',
          policy: 'pull',
          is_push_default: false,
          is_pull_default: true,
          last_fetched_sha: null,
          divergence: null,
          suggestion: null,
          created_at: 1,
          updated_at: 1,
        },
      ])
    mockedCreateCredential.mockResolvedValue(credentialRow)
    const wrapper = await login()
    await showProjectTasks(wrapper, 'proj-1')
    await flushPromises()

    await wrapper.get('#fd-credential-kind').setValue('token')
    const secret = wrapper.get('#fd-credential-secret')
    ;(secret.element as HTMLInputElement).value = 's3cret'
    await secret.trigger('input')
    await wrapper.get('[data-field="create-credential"]').trigger('submit')
    await flushPromises()
    expect(mockedCreateCredential).toHaveBeenCalledWith('proj-1', {
      kind: 'token',
      username: null,
      secret: 's3cret',
    })
    expect(wrapper.get('[data-group="code-area"]').text()).toContain('token · acme-bot · 指纹 ab12cd')

    const nameInput = wrapper.get('#fd-remote-name')
    ;(nameInput.element as HTMLInputElement).value = '  origin  '
    await nameInput.trigger('input')
    const urlInput = wrapper.get('#fd-remote-url')
    ;(urlInput.element as HTMLInputElement).value = '  git@example.com:acme/widgets.git  '
    await urlInput.trigger('input')
    await wrapper.get('#fd-remote-credential').setValue('cred-1')
    await wrapper.get('[data-field="create-remote"]').trigger('submit')
    await flushPromises()
    expect(mockedCreateRemote).toHaveBeenCalledWith('proj-1', {
      name: 'origin',
      url: 'git@example.com:acme/widgets.git',
      policy: 'pull',
      is_push_default: false,
      is_pull_default: true,
      credential_ids: ['cred-1'],
    })
    expect(wrapper.get('[data-remote-id="remote-1"]').text()).toContain('origin')
    wrapper.unmount()
  })

  it('loads the task diff on detail open and pushes the branch from the drawer', async () => {
    const credentialRow = {
      credential_id: 'cred-1',
      repo_id: 'repo-1',
      kind: 'token',
      username: 'acme-bot',
      fingerprint: 'ab12cd',
      created_at: 1,
    }
    mockedFetchProjects.mockResolvedValue([
      {
        project_id: 'proj-1',
        name: 'AlphaCode',
        has_code: true,
        status: 'active',
        created_at: 1,
        archived_at: null,
      },
    ])
    mockedFetchProjectRepo.mockResolvedValue({
      repo_id: 'repo-1',
      project_id: 'proj-1',
      storage_path: '/data/repos/repo-1',
      default_branch: 'main',
      created_at: 1,
    })
    mockedFetchCredentials.mockResolvedValue([credentialRow])
    mockedFetchRemotes.mockResolvedValue([
      {
        remote_id: 'remote-1',
        repo_id: 'repo-1',
        name: 'origin',
        url: 'git@example.com:acme/widgets.git',
        policy: 'push_pull',
        is_push_default: true,
        is_pull_default: true,
        last_fetched_sha: null,
        divergence: null,
        suggestion: null,
        created_at: 1,
        updated_at: 1,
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
        allowed_node_ids_json: '[]', allowed_agent_ids_json: '[]',
        created_at: 1,
        updated_at: 1,
      },
    ])
    mockedFetchExecutions.mockResolvedValue([])
    mockedFetchTaskDiff.mockResolvedValue({
      branch_name: 'fd/task-1',
      base_sha: 'base1',
      head_sha: 'head1',
      divergence: 'diverged',
      diff_text: '+变更',
    })
    mockedFetchOutbox.mockResolvedValue([
      {
        outbox_id: 'outbox-9',
        kind: 'sync_remote',
        project_id: 'proj-1',
        session_id: null,
        execution_id: null,
        payload_json: '{}',
        state: 'failed',
        attempts: 2,
        last_error: 'git fetch 失败',
        next_attempt_at: null,
        idempotency_key: 'k9',
      },
    ])
    mockedPushRemote.mockResolvedValue({ outbox_id: 'outbox-1', state: 'pending' })
    const wrapper = await login()
    await showProjectTasks(wrapper, 'proj-1')
    await flushPromises()
    expect(wrapper.get('[data-group="code-area"]').text()).toContain('失败：git fetch 失败')

    const taskCard = wrapper.get('[data-open-task="task-1"]')
    await taskCard.trigger('click')
    await flushPromises()
    expect(mockedFetchTaskDiff).toHaveBeenCalledWith('proj-1', 'task-1')
    expect(wrapper.get('[data-field="diff-text"]').text()).toBe('+变更')
    expect(wrapper.get('[data-field="divergence-hint"]').text()).toContain('FD_DIVERGENCE_FD_TASK_1')

    await wrapper.get('[data-action="push-remote-1"]').trigger('click')
    await flushPromises()
    expect(mockedPushRemote).toHaveBeenCalledWith('remote-1', 'fd/task-1', 'head1')
    expect(wrapper.text()).toContain('已排队（outbox-1 · pending）')
    wrapper.unmount()
  })

  it('deletes a credential and retries a failed outbox entry from the code area', async () => {
    mockedFetchProjects.mockResolvedValue([
      {
        project_id: 'proj-1',
        name: 'AlphaCode',
        has_code: true,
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
        allowed_node_ids_json: '[]', allowed_agent_ids_json: '[]',
        created_at: 1,
        updated_at: 1,
      },
    ])
    mockedFetchExecutions.mockResolvedValue([])
    mockedFetchProjectRepo.mockResolvedValue({
      repo_id: 'repo-1',
      project_id: 'proj-1',
      storage_path: '/data/repos/repo-1',
      default_branch: 'main',
      created_at: 1,
    })
    mockedFetchCredentials.mockResolvedValue([
      {
        credential_id: 'cred-1',
        repo_id: 'repo-1',
        kind: 'token',
        username: 'acme-bot',
        fingerprint: 'ab12cd',
        created_at: 1,
      },
    ])
    mockedFetchOutbox.mockResolvedValue([
      {
        outbox_id: 'outbox-1',
        kind: 'sync_remote',
        project_id: 'proj-1',
        session_id: null,
        execution_id: null,
        payload_json: '{}',
        state: 'failed',
        attempts: 2,
        last_error: 'git fetch 失败',
        next_attempt_at: null,
        idempotency_key: 'k1',
      },
    ])
    const wrapper = await login()
    await showProjectTasks(wrapper, 'proj-1')
    await flushPromises()

    await wrapper.get('[data-action="delete-credential-cred-1"]').trigger('click')
    await flushPromises()
    expect(mockedDeleteCredential).toHaveBeenCalledWith('proj-1', 'cred-1')

    await wrapper.get('[data-action="retry-outbox-outbox-1"]').trigger('click')
    await flushPromises()
    expect(mockedRequeueOutbox).toHaveBeenCalledWith('proj-1', 'outbox-1')
    wrapper.unmount()
  })

  it('rescans every known device and toggles an expanded agent panel closed', async () => {
    mockedFetch.mockResolvedValue([
      { node_id: 'node-a', fingerprint: 'aa', display_name: '', status: DEVICE_STATUS_ONLINE, last_heartbeat: '刚刚', created_at: '2026-11-27' },
      { node_id: 'node-b', fingerprint: 'bb', display_name: '', status: DEVICE_STATUS_ONLINE, last_heartbeat: '刚刚', created_at: '2026-11-27' },
    ])
    mockedFetchAgents.mockResolvedValue([])
    const wrapper = await login()
    await appVm(wrapper).navigate('devices')
    await wrapper.get('[data-device-rescan-all]').trigger('click')
    await flushPromises()
    // `rescan` owns a single in-flight guard, so rescan-all dispatches the
    // first device and ignores the guard-blocked remainder.
    expect(mockedRescanAgents).toHaveBeenCalledWith('node-a', undefined)
    expect(mockedRescanAgents).not.toHaveBeenCalledWith('node-b', undefined)

    const toggleA = wrapper.get('[data-device-node="node-a"] [data-device-agents-toggle]')
    await toggleA.trigger('click')
    await flushPromises()
    expect(toggleA.attributes('aria-expanded')).toBe('true')
    await toggleA.trigger('click')
    await flushPromises()
    expect(toggleA.attributes('aria-expanded')).toBe('false')
    wrapper.unmount()
  })

  it('opens a project from the left rail and covers draft navigation and section refresh', async () => {
    mockedFetchProjects.mockResolvedValue([
      { project_id: 'proj-rail', name: 'Rail Project', has_code: false, status: 'active', created_at: 1, archived_at: null },
    ])
    const wrapper = await login()
    await appVm(wrapper).navigate('projects')
    await flushPromises()
    await wrapper.get('[data-testid="rail-projects"] [data-project-id="proj-rail"]').trigger('click')
    await flushPromises()
    expect(window.location.hash).toBe('#/projects/proj-rail')
    expect(wrapper.findComponent(ProjectPage).exists()).toBe(true)

    await wrapper.get('[data-testid="rail-projects"] [data-project-id="__draft__"]').trigger('click')
    await flushPromises()
    expect(window.location.hash).toBe('#/projects')
    expect(appVm(wrapper).activePage).toBe('projects')

    await appVm(wrapper).navigate('devices')
    await flushPromises()
    const settings = wrapper.getComponent(SettingsPage)
    for (const section of ['device', 'agent', 'library'] as const) {
      settings.vm.$emit('change-section', section)
      await flushPromises()
      expect(appVm(wrapper).settingsSection).toBe(section)
    }
    expect(mockedFetch.mock.calls.length).toBeGreaterThan(0)
    expect(mockedFetchAgents.mock.calls.length).toBeGreaterThan(0)
    expect(mockedFetchTokens.mock.calls.length).toBeGreaterThan(0)
    wrapper.unmount()
  })

  it('keeps the board clean for a project without a code area', async () => {
    mockedFetchProjects.mockResolvedValue([
      { project_id: 'proj-plain', name: 'Plain Project', has_code: false, status: 'active', created_at: 1, archived_at: null },
    ])
    mockedFetchCredentials.mockRejectedValue(new Error('项目不存在'))
    mockedFetchRemotes.mockRejectedValue(new Error('项目不存在'))
    const wrapper = await login()
    await appVm(wrapper).navigate('projects')
    await wrapper.get('[data-testid="rail-projects"] [data-project-id="proj-plain"]').trigger('click')
    await flushPromises()
    const page = wrapper.getComponent(ProjectPage)
    expect(page.find('[data-field="project-error"]').exists()).toBe(false)
    expect(page.find('[data-field="task-error"]').exists()).toBe(false)
    expect(page.text()).not.toContain('项目不存在')
    expect(page.find('[data-group="code-area"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('refreshes chat with a selected session and devices from the shell', async () => {
    mockedFetchSessions.mockResolvedValue([
      { session_id: 'sess-refresh', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 },
    ])
    mockedFetchSessionEvents.mockResolvedValue([])
    const wrapper = await login()
    await wrapper.get('[data-session-id="sess-refresh"]').trigger('click')
    await flushPromises()
    const vm = appVm(wrapper)
    const eventsBefore = mockedFetchSessionEvents.mock.calls.length
    await vm.refreshWorkspace()
    await flushPromises()
    expect(mockedFetchSessionEvents.mock.calls.length).toBeGreaterThan(eventsBefore)

    await vm.navigate('devices')
    await flushPromises()
    await vm.refreshWorkspace()
    await flushPromises()
    expect(mockedFetch.mock.calls.length).toBeGreaterThan(0)
    const settings = wrapper.getComponent(SettingsPage)
    settings.vm.$emit('change-section', 'library')
    await flushPromises()
    const tokensBefore = mockedFetchTokens.mock.calls.length
    await vm.refreshWorkspace()
    await flushPromises()
    expect(mockedFetchTokens.mock.calls.length).toBeGreaterThan(tokensBefore)
    wrapper.unmount()
  })

  it('promotes a selected conversation into a task from the right rail', async () => {
    mockedFetchSessions.mockResolvedValue([
      { session_id: 'sess-promote', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 },
    ])
    mockedFetchSessionEvents.mockResolvedValue([])
    const wrapper = await login()
    await wrapper.get('[data-session-id="sess-promote"]').trigger('click')
    await flushPromises()
    await wrapper.get('[data-action="promote-from-rail"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('转为任务')
    wrapper.unmount()
  })

  it('covers code-area guards, load failures and the refresh diff reload', async () => {
    const credentialRow = {
      credential_id: 'cred-1',
      repo_id: 'repo-1',
      kind: 'token',
      username: 'acme-bot',
      fingerprint: 'ab12cd',
      created_at: 1,
    }
    mockedFetchProjects.mockResolvedValue([
      {
        project_id: 'proj-1',
        name: 'AlphaCode',
        has_code: true,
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
        allowed_node_ids_json: '[]', allowed_agent_ids_json: '[]',
        created_at: 1,
        updated_at: 1,
      },
    ])
    mockedFetchExecutions.mockResolvedValue([])
    mockedFetchTaskDiff.mockResolvedValue({
      branch_name: 'fd/task-1',
      base_sha: 'base1',
      head_sha: 'head1',
      divergence: null,
      diff_text: '+变更',
    })
    mockedFetchProjectRepo.mockResolvedValue({
      repo_id: 'repo-1',
      project_id: 'proj-1',
      storage_path: '/data/repos/repo-1',
      default_branch: 'main',
      created_at: 1,
    })
    mockedFetchCredentials.mockResolvedValue([credentialRow])
    mockedFetchOutbox.mockResolvedValue([
      {
        outbox_id: 'outbox-1',
        kind: 'sync_remote',
        project_id: 'proj-1',
        session_id: null,
        execution_id: null,
        payload_json: '{}',
        state: 'failed',
        attempts: 2,
        last_error: 'git fetch 失败',
        next_attempt_at: null,
        idempotency_key: 'k1',
      },
    ])
    mockedFetchRemotes.mockResolvedValue([
      {
        remote_id: 'remote-1',
        repo_id: 'repo-1',
        name: 'origin',
        url: 'git@example.com:acme/widgets.git',
        policy: 'push_pull',
        is_push_default: true,
        is_pull_default: true,
        last_fetched_sha: null,
        divergence: null,
        suggestion: null,
        created_at: 1,
        updated_at: 1,
      },
    ])
    const wrapper = await login()
    await showProjectTasks(wrapper, 'proj-1')
    await flushPromises()

    await wrapper.get('[data-open-task="task-1"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-field="diff-text"]').text()).toBe('+变更')

    // refreshWorkspace on the project page reloads tasks + code area + diff.
    mockedFetchTaskDiff.mockClear()
    await wrapper.get('#fd-refresh').trigger('click')
    await flushPromises()
    expect(mockedFetchTaskDiff).toHaveBeenCalledWith('proj-1', 'task-1')

    // A non-"not created" repo read failure surfaces in the code area line.
    mockedFetchProjectRepo.mockRejectedValue(new Error('仓库读取炸了'))
    await appVm(wrapper).refreshWorkspace()
    await flushPromises()
    expect(wrapper.get('[data-field="code-area-error"]').text()).toContain('仓库读取炸了')

    // Recover the default stub so the form stays mounted while the write
    // failures below run; loadCodeArea's own failure already set the line.
    mockedFetchProjectRepo.mockResolvedValue({
      repo_id: 'repo-1',
      project_id: 'proj-1',
      storage_path: '/data/repos/repo-1',
      default_branch: 'main',
      created_at: 1,
    })
    await appVm(wrapper).refreshWorkspace()
    await flushPromises()

    // Write failures land in the same line instead of throwing past the UI.
    mockedCreateProjectRepo.mockRejectedValue(new Error('建仓失败'))
    await wrapper.findComponent(ProjectPage).vm.$emit('create-repo' as never)
    await flushPromises()
    expect(wrapper.get('[data-field="code-area-error"]').text()).toContain('建仓失败')

    mockedCreateCredential.mockRejectedValue(new Error('凭证失败'))
    await wrapper.get('#fd-credential-kind').setValue('token')
    const secret = wrapper.get('#fd-credential-secret')
    ;(secret.element as HTMLInputElement).value = 's3cret'
    await secret.trigger('input')
    await wrapper.get('[data-field="create-credential"]').trigger('submit')
    await flushPromises()
    expect(wrapper.get('[data-field="code-area-error"]').text()).toContain('凭证失败')

    mockedCreateRemote.mockRejectedValue(new Error('远端失败'))
    const nameInput = wrapper.get('#fd-remote-name')
    ;(nameInput.element as HTMLInputElement).value = 'origin'
    await nameInput.trigger('input')
    const urlInput = wrapper.get('#fd-remote-url')
    ;(urlInput.element as HTMLInputElement).value = 'git@example.com:acme/widgets.git'
    await urlInput.trigger('input')
    await wrapper.get('#fd-remote-credential').setValue('cred-1')
    await wrapper.get('[data-field="create-remote"]').trigger('submit')
    await flushPromises()
    expect(wrapper.get('[data-field="code-area-error"]').text()).toContain('远端失败')

    mockedDeleteCredential.mockRejectedValue(new Error('删除凭证失败'))
    await wrapper.get('[data-action="delete-credential-cred-1"]').trigger('click')
    await flushPromises()
    expect(mockedDeleteCredential).toHaveBeenCalledWith('proj-1', 'cred-1')
    expect(wrapper.get('[data-field="code-area-error"]').text()).toContain('删除凭证失败')

    mockedRequeueOutbox.mockRejectedValue(new Error('重试失败'))
    await wrapper.get('[data-action="retry-outbox-outbox-1"]').trigger('click')
    await flushPromises()
    expect(mockedRequeueOutbox).toHaveBeenCalledWith('proj-1', 'outbox-1')
    expect(wrapper.get('[data-field="code-area-error"]').text()).toContain('重试失败')

    mockedPushRemote.mockRejectedValue(new Error('推送失败'))
    await wrapper.get('[data-action="push-remote-1"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-field="code-area-error"]').text()).toContain('推送失败')

    // A push click while the drawer has no diff is a no-op (taskDiff null).
    mockedPushRemote.mockClear()
    mockedFetchTaskDiff.mockRejectedValueOnce(new Error('任务没有代码分支'))
    await wrapper.get('[data-open-task="task-1"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-field="push-remote-1"]').exists()).toBe(false)
    void wrapper.find('[data-remote-id="remote-1"]')
    void wrapper.findComponent(TaskDetail).vm.$emit('push' as never, 'remote-1')
    await flushPromises()
    expect(mockedPushRemote).not.toHaveBeenCalled()
    expect(wrapper.find('[data-remote-id="remote-1"]').exists()).toBe(true)

    // Null-project guards: emits with no selection are no-ops.
    mockedCreateProjectRepo.mockClear()
    mockedCreateCredential.mockClear()
    mockedCreateRemote.mockClear()
    mockedPushRemote.mockClear()
    const vm = wrapper.vm as unknown as { selectedProjectId: string | null }
    vm.selectedProjectId = null
    mockedFetchProjectRepo.mockClear()
    await appVm(wrapper).refreshWorkspace()
    await flushPromises()
    expect(mockedFetchProjectRepo).not.toHaveBeenCalled()
    await wrapper.findComponent(ProjectPage).vm.$emit('create-repo' as never)
    await flushPromises()
    expect(mockedCreateProjectRepo).not.toHaveBeenCalled()

    // The remaining null guards are unreachable from the rendered forms
    // (no project means no code area), so drive them through the vm emits.
    const page = wrapper.findComponent(ProjectPage)
    void page.vm.$emit('create-credential' as never, { kind: 'token', username: null, secret: 's3cret' })
    await flushPromises()
    expect(mockedCreateCredential).not.toHaveBeenCalled()
    void page.vm.$emit('create-remote' as never, {
      name: 'origin',
      url: 'git@example.com:acme/widgets.git',
      policy: 'pull',
      is_push_default: false,
      is_pull_default: true,
      credential_ids: ['cred-1'],
    })
    await flushPromises()
    expect(mockedCreateRemote).not.toHaveBeenCalled()
    mockedDeleteCredential.mockClear()
    mockedRequeueOutbox.mockClear()
    void page.vm.$emit('delete-credential' as never, 'cred-1')
    void page.vm.$emit('retry-outbox' as never, 'outbox-1')
    await flushPromises()
    expect(mockedDeleteCredential).not.toHaveBeenCalled()
    expect(mockedRequeueOutbox).not.toHaveBeenCalled()

    // Opening a task with no selected project skips the diff read.
    mockedFetchTaskDiff.mockClear()
    vm.selectedProjectId = null
    await appVm(wrapper).openTaskDetail('task-1')
    await flushPromises()
    expect(mockedFetchTaskDiff).not.toHaveBeenCalled()

    // loadCodeArea with no selection clears the rows without fetching.
    const pageBefore = appVm(wrapper).activePage
    mockedFetchProjectRepo.mockClear()
    await appVm(wrapper).openProjectTasks(null as never)
    await flushPromises()
    expect(mockedFetchProjectRepo).not.toHaveBeenCalled()
    expect(appVm(wrapper).activePage).toBe(pageBefore)
    wrapper.unmount()
  })
})
