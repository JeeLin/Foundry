import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises } from '@vue/test-utils'
import { clickTest, installHub, json, makeStore, mountApp, resetDom, sessionFixture, type HubStore } from './helpers'

function storeWithProjects(overrides: Partial<HubStore> = {}): HubStore {
  return makeStore({
    projects: [
      { id: 'p1', name: 'Foundry', environments: ['work'], git_platform_id: 'g1', git_repo: 'acme/foundry', base_branch: 'main', defaults: { agent: 'opencode', provider: 'Anthropic', model: 'sonnet', skills: 'rust-review' }, merge_strategy: 'pr_manual', archived: false, running_count: 1, pending_count: 1 },
      { id: 'p2', name: 'GPU Lab', environments: ['work', 'lab'], git_platform_id: '', git_repo: '', base_branch: 'develop', defaults: { agent: '', provider: '', model: '', skills: '' }, merge_strategy: 'local_merge', archived: false, running_count: 0, pending_count: 2 },
      { id: 'p3', name: 'Old Demo', environments: ['lab'], git_platform_id: 'g2', git_repo: 'acme/old', base_branch: 'main', defaults: { agent: '', provider: '', model: '', skills: '' }, merge_strategy: 'pr_auto', archived: true, running_count: 0, pending_count: 0 },
    ],
    sessions: [
      sessionFixture({ id: 's1', title: '在跑项', status: '在跑', project_id: 'p1', node: 'devbox', fd_work_branch: 'fd/session-1', fd_step_done: 2, fd_step_total: 4, message: '修复 staging 慢查询并确认索引' }),
      sessionFixture({ id: 's2', title: '待决定项', status: '等你决定', project_id: 'p1', node: 'devbox', message: '整理仓库' }),
      sessionFixture({ id: 's3', title: '待验收项', status: '待验收', project_id: 'p2', node: 'devbox', message: '' }),
      sessionFixture({ id: 's4', title: '失败项', status: '失败', project_id: 'p2', node: 'devbox', message: 'devbox 缺少 go 工具链导致构建失败\n第二行', fd_pr_url: '' }),
      sessionFixture({ id: 's5', title: '已完成项', status: '已完成', project_id: 'p1', node: 'devbox', fd_pr_url: 'https://github.com/acme/foundry/pull/9' }),
      sessionFixture({ id: 's6', title: '无项目项', status: '待验收', project_id: '', message: 'hello' }),
    ],
    ...overrides,
  })
}

describe('shell navigation, projects and git platforms', () => {
  beforeEach(() => vi.restoreAllMocks())
  afterEach(() => {
    resetDom()
    vi.unstubAllGlobals()
  })

  it('renders the topbar objects, rail groups, project filter and drawer behavior', async () => {
    const store = storeWithProjects()
    installHub({ store })
    const wrapper = await mountApp()

    const topbar = wrapper.get('[data-test="topbar"]')
    for (const scene of ['environments', 'nodes', 'resources', 'providers', 'skills', 'git-platforms']) {
      expect(topbar.find(`[data-test="rail-${scene}"]`).exists()).toBe(true)
    }
    expect(topbar.text()).not.toContain('标签')
    expect(topbar.find('[data-test="rail-projects"]').exists()).toBe(false)
    expect(wrapper.get('[data-test="open-command-rail"]').text()).toContain('项目')
    expect(wrapper.get('[data-test="open-command-rail"]').text()).not.toContain('标签')

    const rail = wrapper.get('aside.rail')
    expect(rail.find('[data-test="rail-new-chat"]').exists()).toBe(true)
    expect(rail.find('[data-test="rail-inbox"]').exists()).toBe(true)
    expect(rail.get('[data-test="inbox-count"]').text()).toBe('4')
    expect(rail.find('[data-test="rail-project-p1"]').exists()).toBe(true)
    expect(rail.find('[data-test="rail-project-p2"]').exists()).toBe(true)
    expect(rail.find('[data-test="rail-project-p3"]').exists()).toBe(false)

    await wrapper.get('[data-test="rail-session-project-filter"]').setValue('none')
    expect(wrapper.find('[data-test="rail-session-s6"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="rail-session-s1"]').exists()).toBe(false)
    await wrapper.get('[data-test="rail-session-project-filter"]').setValue('p1')
    expect(wrapper.find('[data-test="rail-session-s1"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="rail-session-s3"]').exists()).toBe(false)
    await wrapper.get('[data-test="rail-session-project-filter"]').setValue('all')

    const details = wrapper.get('[data-test="rail-resources-details"]')
    expect(details.element.hasAttribute('open')).toBe(false)
    await clickTest(wrapper, '[data-test="rail-projects-title"]')
    expect(wrapper.find('[data-test="view-projects"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="rail-project-new"]')
    expect(wrapper.find('[data-test="project-form"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="rail-settings"]')
    expect(wrapper.find('[data-test="view-settings"]').exists()).toBe(true)

    // mobile drawer toggle and closing on navigation
    await clickTest(wrapper, '[data-test="rail-toggle"]')
    expect(wrapper.get('.app-shell').classes()).toContain('rail-open')
    await clickTest(wrapper, '[data-test="rail-inbox"]')
    expect(wrapper.get('.app-shell').classes()).not.toContain('rail-open')
    expect(wrapper.find('[data-test="view-inbox"]').exists()).toBe(true)

    await clickTest(wrapper, '[data-test="rail-toggle"]')
    await clickTest(wrapper, '[data-test="rail-mask"]')
    expect(wrapper.get('.app-shell').classes()).not.toContain('rail-open')

    // topbar mobile inbox shortcut and command palette
    await clickTest(wrapper, '[data-test="topbar-inbox"]')
    expect(wrapper.find('[data-test="view-inbox"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="open-command-rail"]')
    await wrapper.get('[data-test="command-input"]').setValue('Git 平台')
    await flushPromises()
    await clickTest(wrapper, '[data-test="command-page-git-platforms"]')
    expect(wrapper.find('[data-test="view-git-platforms"]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('handles rail project menus, resource details, shortcuts and empty rail states', async () => {
    const store = storeWithProjects()
    installHub({ store })
    const wrapper = await mountApp()

    await clickTest(wrapper, '[data-test="rail-project-menu-p1"]')
    expect(wrapper.find('[data-test="rail-project-menu-panel-p1"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="rail-project-open-p1"]')
    expect(wrapper.find('[data-test="view-project"]').exists()).toBe(true)

    await clickTest(wrapper, '[data-test="rail-project-menu-p2"]')
    await clickTest(wrapper, '[data-test="rail-project-edit-p2"]')
    expect(wrapper.find('[data-test="view-projects"]').exists()).toBe(true)
    expect(wrapper.get('[data-test="project-name-input"]').element).toHaveProperty('value', 'GPU Lab')

    await clickTest(wrapper, '[data-test="rail-project-menu-p1"]')
    await clickTest(wrapper, '[data-test="rail-project-archive-p1"]')
    expect(wrapper.find('[data-test="project-archive-confirm"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="project-archive-cancel"]')
    expect(store.projects.find((project) => project.id === 'p1')?.archived).toBe(false)

    // project row click and pencil bubble menu in rail: clicking row opens board
    await clickTest(wrapper, '[data-test="rail-project-p1"]')
    expect(wrapper.find('[data-test="view-project"]').exists()).toBe(true)

    // resource group opens and resource opens workbench
    await wrapper.get('[data-test="rail-resources-details"]').element.setAttribute('open', '')
    await clickTest(wrapper, '[data-test="rail-resource-1"]')
    expect(wrapper.find('[data-test="view-conversation"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="dock"]').exists()).toBe(true)

    // chord shortcuts g p and g t
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'g', bubbles: true }))
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'p', bubbles: true }))
    await flushPromises()
    expect(wrapper.find('[data-test="view-projects"]').exists()).toBe(true)
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'g', bubbles: true }))
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 't', bubbles: true }))
    await flushPromises()
    expect(wrapper.find('[data-test="view-git-platforms"]').exists()).toBe(true)
    wrapper.unmount()

    installHub({ store: makeStore({ projects: [], sessions: [], environments: [] }) })
    const empty = await mountApp()
    const railText = empty.get('aside.rail').text()
    expect(railText).toContain('暂无项目')
    expect(railText).toContain('暂无会话')
    expect(railText).toContain('暂无资源')
    empty.unmount()
  })

  it('creates, edits, validates, archives and restores projects from the projects page', async () => {
    const { store, calls } = installHub({ store: storeWithProjects() })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-projects-title"]')
    expect(wrapper.find('[data-test="project-row-p1"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="project-row-p3"]').exists()).toBe(false)

    await wrapper.get('[data-test="project-show-archived"]').setValue(true)
    expect(wrapper.find('[data-test="project-row-p3"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="project-restore-p3"]')
    expect(store.projects.find((project) => project.id === 'p3')?.archived).toBe(false)

    // form validation: no name and no environment
    await clickTest(wrapper, '[data-test="project-new"]')
    expect(wrapper.find('[data-test="project-form"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="project-save"]')
    expect(wrapper.get('[data-test="project-form-error"]').text()).toContain('请填写项目名称')
    await wrapper.get('[data-test="project-name-input"]').setValue('Infra')
    await wrapper.get('[data-test="project-env-work"]').setValue(false)
    await clickTest(wrapper, '[data-test="project-save"]')
    expect(wrapper.get('[data-test="project-form-error"]').text()).toContain('至少选择 1 个环境')

    // fill valid form
    await wrapper.get('[data-test="project-env-lab"]').setValue(true)
    await wrapper.get('[data-test="project-git-platform-select"]').setValue('g1')
    await wrapper.get('[data-test="project-git-repo-input"]').setValue('acme/infra')
    await wrapper.get('[data-test="project-base-branch-input"]').setValue('main')
    await wrapper.get('[data-test="project-merge-strategy-select"]').setValue('pr_auto')
    await wrapper.get('[data-test="project-default-agent"]').setValue('opencode')
    await wrapper.get('[data-test="project-default-provider"]').setValue('Anthropic')
    await wrapper.get('[data-test="project-default-model"]').setValue('claude-sonnet-4.5')
    await wrapper.get('[data-test="project-default-skill-rust-review"]').setValue(true)
    await wrapper.get('[data-test="project-default-skill-rust-review"]').setValue(false)
    await wrapper.get('[data-test="project-default-skill-rust-review"]').setValue(true)
    await clickTest(wrapper, '[data-test="project-save"]')
    const created = store.projects.find((project) => project.name === 'Infra')
    expect(created?.environments).toEqual(['lab'])
    expect(created?.git_platform_id).toBe('g1')
    expect(created?.git_repo).toBe('acme/infra')
    expect(created?.merge_strategy).toBe('pr_auto')
    expect(created?.defaults).toEqual({ agent: 'opencode', provider: 'Anthropic', model: 'claude-sonnet-4.5', skills: 'rust-review' })
    expect(wrapper.find('[data-test="project-row-' + created?.id + '"]').exists()).toBe(true)

    // edit existing project
    await clickTest(wrapper, '[data-test="project-edit-p1"]')
    expect(wrapper.get('[data-test="project-name-input"]').element).toHaveProperty('value', 'Foundry')
    await wrapper.get('[data-test="project-name-input"]').setValue('Foundry Core')
    await clickTest(wrapper, '[data-test="project-save"]')
    expect(store.projects.find((project) => project.id === 'p1')?.name).toBe('Foundry Core')
    await clickTest(wrapper, '[data-test="project-edit-p2"]')
    await clickTest(wrapper, '[data-test="project-cancel"]')
    expect(wrapper.find('[data-test="project-form"]').exists()).toBe(false)

    // archive shows running warning and confirm removes project from rail
    await clickTest(wrapper, '[data-test="project-archive-p1"]')
    expect(wrapper.get('[data-test="project-archive-note"]').text()).toContain('1 个会话正在执行')
    await clickTest(wrapper, '[data-test="dialog-close"]')
    expect(wrapper.find('[data-test="project-archive-confirm"]').exists()).toBe(false)
    await clickTest(wrapper, '[data-test="project-archive-p1"]')
    await clickTest(wrapper, '[data-test="project-archive-submit"]')
    expect(store.projects.find((project) => project.id === 'p1')?.archived).toBe(true)
    expect(wrapper.find('[data-test="rail-project-p1"]').exists()).toBe(false)

    // unauthorized save opens renew dialog
    const unauthorized = installHub({
      store: storeWithProjects(),
      intercept: (url, method) => {
        if (url.pathname === '/api/projects' && method === 'POST') return new Response(JSON.stringify({ error: 'expired' }), { status: 401, headers: { 'content-type': 'application/json' } })
        return undefined
      },
    })
    const unauthWrapper = await mountApp()
    await clickTest(unauthWrapper, '[data-test="rail-projects-title"]')
    await clickTest(unauthWrapper, '[data-test="project-new"]')
    await unauthWrapper.get('[data-test="project-name-input"]').setValue('Unauth')
    await clickTest(unauthWrapper, '[data-test="project-save"]')
    expect(unauthWrapper.find('[data-test="renew-dialog"]').exists()).toBe(true)
    expect(unauthWrapper.get('[data-test="project-form-error"]').text()).toContain('登录已过期')
    expect(unauthorized.calls.some((call) => call.method === 'POST' && call.url === '/api/projects')).toBe(true)
    unauthWrapper.unmount()

    // backend error is shown inline
    const failing = installHub({
      store: storeWithProjects(),
      intercept: (url, method) => {
        if (url.pathname === '/api/projects' && method === 'POST') return new Response(JSON.stringify({ error: '项目名称已存在' }), { status: 400, headers: { 'content-type': 'application/json' } })
        return undefined
      },
    })
    const errWrapper = await mountApp()
    await clickTest(errWrapper, '[data-test="rail-projects-title"]')
    await clickTest(errWrapper, '[data-test="project-new"]')
    await errWrapper.get('[data-test="project-name-input"]').setValue('Foundry')
    await clickTest(errWrapper, '[data-test="project-save"]')
    expect(errWrapper.get('[data-test="project-form-error"]').text()).toContain('项目名称已存在')
    failing.store.projects[0].archived = true
    errWrapper.unmount()
    expect(calls.some((call) => call.method === 'POST' && call.url === '/api/projects')).toBe(true)
  })

  it('renders five-state project board, filters and opens sessions or new chat', async () => {
    const { store } = installHub({ store: storeWithProjects() })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-project-p1"]')
    expect(wrapper.find('[data-test="view-project"]').exists()).toBe(true)

    expect(wrapper.findAll('[data-test="proj-col-running"]').length).toBe(1)
    expect(wrapper.findAll('[data-test="proj-col-failed"]').length).toBe(1)
    expect(wrapper.get('[data-test="proj-stat-running"]').text()).toContain('1')
    expect(wrapper.get('[data-test="proj-stat-failed"]').text()).toContain('0')

    // card content: branch, step progress, pr url, empty message fallback
    expect(wrapper.get('[data-test="project-card-s1"]').text()).toContain('devbox')
    expect(wrapper.get('[data-test="project-card-s1"]').text()).toContain('fd/session-1')
    expect(wrapper.get('[data-test="project-card-s1"]').text()).toContain('2 / 4 步')
    expect(wrapper.get('[data-test="project-card-s5"]').text()).toContain('pull/9')

    await wrapper.get('[data-test="project-board-status-select"]').setValue('等你决定')
    expect(wrapper.find('[data-test="proj-col-pending"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="proj-col-running"]').exists()).toBe(false)
    await clickTest(wrapper, '[data-test="proj-stat-failed"]')
    expect(wrapper.find('[data-test="proj-col-failed"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="proj-stat-failed"]')
    expect(wrapper.find('[data-test="proj-col-running"]').exists()).toBe(true)

    await clickTest(wrapper, '[data-test="project-new-chat"]')
    expect(wrapper.find('[data-test="view-chat"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="rail-project-p1"]')
    await clickTest(wrapper, '[data-test="project-board-edit"]')
    expect(wrapper.find('[data-test="view-projects"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="project-form"]').exists()).toBe(true)

    await clickTest(wrapper, '[data-test="project-open-p1"]')
    await clickTest(wrapper, '[data-test="project-back"]')
    expect(wrapper.find('[data-test="view-projects"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="project-open-p1"]')
    await clickTest(wrapper, '[data-test="project-card-s1"]')
    expect(wrapper.find('[data-test="view-conversation"]').exists()).toBe(true)

    // archived project opens from the list and shows badge; archive while viewing empties board
    await clickTest(wrapper, '[data-test="rail-projects-title"]')
    await wrapper.get('[data-test="project-show-archived"]').setValue(true)
    await clickTest(wrapper, '[data-test="project-row-p3"]')
    expect(wrapper.find('[data-test="project-board-archived"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="project-board-archive"]')
    expect(wrapper.find('[data-test="project-archive-confirm"]').exists()).toBe(true)
    await wrapper.get('[data-test="project-archive-confirm"]').trigger('click') // click inside section does not close
    await clickTest(wrapper, '[data-test="project-archive-cancel"]')

    await clickTest(wrapper, '[data-test="rail-projects-title"]')
    await clickTest(wrapper, '[data-test="project-open-p1"]')
    await clickTest(wrapper, '[data-test="project-board-archive"]')
    await clickTest(wrapper, '[data-test="project-archive-submit"]')
    expect(wrapper.find('[data-test="project-empty"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="project-empty-back"]')
    expect(wrapper.find('[data-test="view-projects"]').exists()).toBe(true)
    expect(store.projects.find((project) => project.id === 'p1')?.archived).toBe(true)
    wrapper.unmount()
  })

  it('manages git platforms with masked credentials, inline delete confirmation and edit semantics', async () => {
    const { store, calls } = installHub({ store: storeWithProjects() })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-git-platforms"]')
    expect(wrapper.find('[data-test="view-git-platforms"]').exists()).toBe(true)
    expect(wrapper.get('[data-test="view-git-platforms"]').text()).toContain('ghp_…a91f')

    // create a gitlab platform; token is never echoed in plaintext
    await clickTest(wrapper, '[data-test="git-platform-new"]')
    await wrapper.get('[data-test="git-platform-name-input"]').setValue('公司 GitLab')
    await wrapper.get('[data-test="git-platform-kind-select"]').setValue('gitlab')
    await wrapper.get('[data-test="git-platform-base-url-input"]').setValue('https://gitlab.example.com')
    await wrapper.get('[data-test="git-platform-protocol-select"]').setValue('ssh')
    await wrapper.get('[data-test="git-platform-credential-input"]').setValue('glpat-super-secret')
    await clickTest(wrapper, '[data-test="git-platform-save"]')
    const created = store.gitPlatforms.find((platform) => platform.name === '公司 GitLab')
    expect(created?.kind).toBe('gitlab')
    expect(created?.clone_protocol).toBe('ssh')
    expect(wrapper.get('[data-test="view-git-platforms"]').text()).not.toContain('glpat-super-secret')
    expect(wrapper.get('[data-test="view-git-platforms"]').text()).toContain('tok-…masked')
    expect(wrapper.find('[data-test="git-platform-form"]').exists()).toBe(false)
    expect(calls.find((call) => call.method === 'POST' && call.url === '/api/git-platforms')?.body.kind).toBe('gitlab')

    // edit without token keeps previous hint
    await clickTest(wrapper, '[data-test="git-platform-edit-g1"]')
    await wrapper.get('[data-test="git-platform-name-input"]').setValue('GitHub Enterprise')
    await clickTest(wrapper, '[data-test="git-platform-save"]')
    expect(store.gitPlatforms.find((platform) => platform.id === 'g1')?.name).toBe('GitHub Enterprise')
    expect(store.gitPlatforms.find((platform) => platform.id === 'g1')?.credential_hint).toBe('ghp_…a91f')

    // edit with a new token updates hint and clears input
    await clickTest(wrapper, '[data-test="git-platform-edit-g2"]')
    await wrapper.get('[data-test="git-platform-credential-input"]').setValue('glpat-new-secret')
    await clickTest(wrapper, '[data-test="git-platform-save"]')
    expect(store.gitPlatforms.find((platform) => platform.id === 'g2')?.credential_hint).toBe('tok-…masked')
    expect(wrapper.find('[data-test="git-platform-form"]').exists()).toBe(false)

    // delete requires inline confirmation
    await clickTest(wrapper, '[data-test="git-platform-delete-g2"]')
    expect(wrapper.find('[data-test="git-platform-delete-confirm-g2"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="git-platform-delete-cancel-g2"]')
    expect(wrapper.find('[data-test="git-platform-row-g2"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="git-platform-delete-g2"]')
    await clickTest(wrapper, '[data-test="git-platform-delete-confirm-g2"]')
    expect(store.gitPlatforms.some((platform) => platform.id === 'g2')).toBe(false)
    expect(wrapper.find('[data-test="git-platform-row-g2"]').exists()).toBe(false)

    // empty state + api surface
    installHub({ store: makeStore({ gitPlatforms: [] }) })
    const empty = await mountApp()
    await clickTest(empty, '[data-test="rail-git-platforms"]')
    expect(empty.get('[data-test="view-git-platforms"]').text()).toContain('暂无 Git 平台')
    empty.unmount()
    wrapper.unmount()
  })

  it('keeps inbox groups and count unchanged when marking notifications read', async () => {
    const store = storeWithProjects()
    const { calls } = installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-inbox"]')
    const view = wrapper.get('[data-test="view-inbox"]').text()
    expect(view.indexOf('等你决定')).toBeLessThan(view.indexOf('待验收'))
    expect(view.indexOf('待验收')).toBeLessThan(view.indexOf('失败'))
    expect(wrapper.findAll('[data-test="inbox-pending"]').length).toBe(1)
    expect(wrapper.findAll('[data-test="inbox-review"]').length).toBe(2)
    expect(wrapper.findAll('[data-test="inbox-failed"]').length).toBe(1)
    expect(wrapper.get('[data-test="inbox-count"]').text()).toBe('4')
    await clickTest(wrapper, '[data-test="inbox-read-all"]')
    expect(calls.some((call) => call.method === 'POST' && call.url === '/api/notifications/read-all')).toBe(true)
    expect(wrapper.findAll('[data-test="inbox-pending"]').length).toBe(1)
    expect(wrapper.findAll('[data-test="inbox-review"]').length).toBe(2)
    expect(wrapper.findAll('[data-test="inbox-failed"]').length).toBe(1)
    expect(wrapper.get('[data-test="inbox-count"]').text()).toBe('4')
    expect(store.sessions.find((session) => session.id === 's1')?.status).toBe('在跑')
    wrapper.unmount()
  })

  it('exposes git platform api functions', async () => {
    const { calls, store } = installHub({ store: storeWithProjects() })
    const api = await import('../src/api')
    await api.listGitPlatforms()
    await api.createGitPlatform({ name: 'New', kind: 'gitlab', base_url: 'https://gitlab.example.com', clone_protocol: 'https', credential: 'tok' })
    await api.updateGitPlatform('g1', { name: 'Updated', kind: 'github', base_url: 'https://api.github.com', clone_protocol: 'https' })
    await api.deleteGitPlatform('g2')
    expect(calls.map((call) => `${call.method} ${call.url}`)).toEqual([
      'GET /api/git-platforms',
      'POST /api/git-platforms',
      'PUT /api/git-platforms/g1',
      'DELETE /api/git-platforms/g2',
    ])
    expect(store.gitPlatforms.some((platform) => platform.id === 'g2')).toBe(false)
  })

  it('starts the official GitHub or GitLab OAuth redirect and restores oauth results', async () => {
    const { calls } = installHub({ store: storeWithProjects() })
    const origin = window.location.origin
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-git-platforms"]')
    await clickTest(wrapper, '[data-test="git-platform-new"]')
    expect((wrapper.get('[data-test="git-platform-base-url-input"]').element as HTMLInputElement).value).toBe('https://github.com')
    await wrapper.get('[data-test="git-platform-kind-select"]').setValue('gitlab')
    expect((wrapper.get('[data-test="git-platform-base-url-input"]').element as HTMLInputElement).value).toBe('https://gitlab.com')
    await wrapper.get('[data-test="git-platform-base-url-input"]').setValue('https://gitlab.example.com')
    await wrapper.get('[data-test="git-platform-kind-select"]').setValue('github')
    expect((wrapper.get('[data-test="git-platform-base-url-input"]').element as HTMLInputElement).value).toBe('https://gitlab.example.com')

    await clickTest(wrapper, '[data-test="git-oauth-start"]')
    expect(wrapper.find('[data-test="git-platform-form-error"]').exists()).toBe(true)

    await wrapper.get('[data-test="git-platform-name-input"]').setValue('OAuth GitHub')
    await clickTest(wrapper, '[data-test="git-oauth-start"]')
    expect(calls.some((call) => call.method === 'POST' && call.url === '/api/git-platforms/oauth/start' && call.body.redirect_uri === `${origin}/api/git-platforms/oauth/callback`)).toBe(true)
    expect(window.location.href).toBe('https://github.example/oauth/authorize?state=test-state')
    window.location.href = origin

    const failed = installHub({
      store: storeWithProjects(),
      intercept: (url) => url.pathname === '/api/git-platforms/oauth/start' ? json({ error: '未配置 OAuth App' }, 400) : undefined,
    })
    const errorWrapper = await mountApp()
    await clickTest(errorWrapper, '[data-test="rail-git-platforms"]')
    await clickTest(errorWrapper, '[data-test="git-platform-new"]')
    await errorWrapper.get('[data-test="git-platform-name-input"]').setValue('OAuth GitHub')
    await clickTest(errorWrapper, '[data-test="git-oauth-start"]')
    expect(failed.store.gitPlatforms.length).toBe(2)
    errorWrapper.unmount()

    window.history.replaceState({}, '', '/?git_oauth=ok&git_platform=g1')
    installHub({ store: storeWithProjects() })
    const ok = await mountApp()
    expect(ok.find('[data-test="view-git-platforms"]').exists()).toBe(true)
    expect(ok.get('[data-test="toast"]').text()).toContain('Git 平台已接入')
    expect(window.location.search).toBe('')
    ok.unmount()

    window.history.replaceState({}, '', '/?git_oauth=error')
    installHub({ store: storeWithProjects() })
    const bad = await mountApp()
    expect(bad.get('[data-test="toast"]').text()).toContain('Git 平台接入失败')
    bad.unmount()

    await wrapper.get('[data-test="git-platform-name-input"]').setValue('')
    await clickTest(wrapper, '[data-test="git-platform-save"]')
    expect(wrapper.find('[data-test="git-platform-form-error"]').exists()).toBe(true)
    wrapper.unmount()
    window.history.replaceState({}, '', '/')
  })

  it('guides missing OAuth configuration inside the product', async () => {
    const setup = {
      label: 'GitHub',
      env_id: 'FDGITHUB_CLIENT_ID',
      env_secret: 'FDGITHUB_CLIENT_SECRET',
      callback_url: 'http://hub.local:8080/api/git-platforms/oauth/callback',
      create_url: 'https://github.com/settings/applications/new',
      message: '未配置 GitHub OAuth App',
    }
    const { calls } = installHub({
      store: storeWithProjects(),
      intercept: (url, method) => (url.pathname === '/api/git-platforms/oauth/start' && method === 'POST'
        ? json({ authorize_url: '', setup })
        : undefined),
    })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-git-platforms"]')
    await clickTest(wrapper, '[data-test="git-platform-new"]')
    await wrapper.get('[data-test="git-platform-name-input"]').setValue('OAuth GitHub')
    await clickTest(wrapper, '[data-test="git-oauth-start"]')
    expect(wrapper.get('[data-test="git-oauth-setup"]').text()).toContain('未配置 GitHub OAuth App')
    expect((wrapper.get('[data-test="git-oauth-callback"]').element as HTMLInputElement).value).toBe(setup.callback_url)
    expect(wrapper.get('[data-test="git-oauth-create-link"]').attributes('href')).toBe(setup.create_url)

    const writeText = vi.fn(async () => undefined)
    vi.stubGlobal('navigator', { clipboard: { writeText } })
    await clickTest(wrapper, '[data-test="git-oauth-copy-callback"]')
    expect(writeText).toHaveBeenCalledWith(setup.callback_url)
    await clickTest(wrapper, '[data-test="git-oauth-copy-env"]')
    expect(writeText).toHaveBeenCalledWith('FDGITHUB_CLIENT_ID=... FDGITHUB_CLIENT_SECRET=...')
    const before = calls.filter((call) => call.url === '/api/git-platforms/oauth/start').length
    await clickTest(wrapper, '[data-test="git-oauth-retry"]')
    expect(calls.filter((call) => call.url === '/api/git-platforms/oauth/start').length).toBe(before + 1)
    await clickTest(wrapper, '[data-test="git-oauth-close"]')
    expect(wrapper.find('[data-test="git-oauth-setup"]').exists()).toBe(false)
    wrapper.unmount()
  })
})
