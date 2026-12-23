import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import App from '../src/App.vue'

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } })
}

async function app(): Promise<VueWrapper> {
  const wrapper = mount(App)
  await flushPromises()
  return wrapper
}

function press(...keys: string[]): void {
  for (const key of keys) window.dispatchEvent(new KeyboardEvent('keydown', { key }))
}

const environments = [
  {
    name: '主环境',
    resources: [
      { id: 1, name: 'devbox shell', address: 'devbox', mcp: false, mode: '只读', fd_kind: 'SSH', fd_username: 'root', fd_credential_ref: 'ssh-main' },
      { id: 2, name: 'staging-mysql', address: 'mysql://db', mcp: true, mode: '只读', fd_kind: 'SQL', fd_sensitive: true, fd_task_grants: '#61' },
      { id: 3, name: 'nas-s3', address: 's3://nas', mcp: true, mode: '只读', fd_kind: 'S3' },
      { id: 4, name: 'shared-files', address: '/srv/files', mcp: false, mode: '可写', fd_kind: 'Files' },
      { id: 5, name: 'legacy-shell', address: 'legacy', mcp: false, mode: '只读' },
    ],
    config: { providers: [{ name: 'openai', value: 'gpt-5', secret: false }], skills: [{ name: 'deploy', value: 'token-ref', secret: true }], rules: [], context: [] },
    config_version: 12,
    sync_status: '3/6 待同步',
    synced_at: 0,
    next_resource_id: 6,
    nodes: ['devbox'],
    agents: ['opencode', 'goose'],
  },
  {
    name: '家庭实验室',
    resources: [],
    config: { providers: [], skills: [], rules: [], context: [] },
    config_version: 11,
    sync_status: '已同步',
    synced_at: 0,
    next_resource_id: 1,
    nodes: [],
    agents: [],
  },
  {
    name: '实验沙箱',
    resources: [],
    config: { providers: [], skills: [], rules: [], context: [] },
    config_version: 9,
    sync_status: '1/2 待同步',
    synced_at: 0,
    next_resource_id: 1,
    nodes: [],
    agents: [],
  },
]

const task = {
  id: '#42',
  title: '迁移脚本 schema 冲突',
  status: '失败',
  meta: '残留 worktree',
  why: '残留 worktree 导致旧 schema',
  fd_step: '步骤3 开发',
  fd_review: '第1轮',
  fd_bugs: '1（🔴 迁移幂等）',
  fd_report: '.mdflow/milestones/v0.1.7-reports/round1/step4b-code-review.md',
  fd_git_ref: '77b78ad',
  fd_events: '审批 · 等待决定',
}

function projectOverview(overrides: Record<string, unknown> = {}): unknown {
  return {
    projects: [{ name: 'Foundry Core', environment: '主环境', archived: false }],
    stats: { running: 0, pending_decision: 0, pending_acceptance: 0, recent_failed: 0 },
    tasks: [task],
    ...overrides,
  }
}

type Init = { method?: string; body?: string }

// eslint-disable-next-line no-unused-vars -- base rule misreads parameters of a TS function type
type Handler = (url: string, init?: Init) => Response | undefined

function stubFetch(handler?: Handler) {
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: Init) => {
    if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
    const handled = handler?.(url, init)
    if (handled) return handled
    if (url === '/api/nodes') return json([{ name: 'devbox', status: '在线', agents: [{ name: 'Amp', status: '能用' }] }])
    if (url === '/api/sessions') return json([{ id: 's1', title: 'API 会话', cwd: '/work', fd_node: 'devbox', fd_agent: 'amp', fd_status: '能用' }])
    if (url === '/api/nodes/tokens') return json([{ token: 'fdjoin_a', revoked: false, used: false }])
    if (url === '/api/projects') return json(projectOverview())
    if (url.startsWith('/api/projects/')) return json({ ok: true })
    if (url === '/api/environments') return json(environments)
    return json({ ok: true })
  }))
}

beforeEach(() => {
  vi.restoreAllMocks()
})

describe('rail resource rendering and resource forms', () => {
  it('renders an icon per resource kind and edits a resource from the rail menu', async () => {
    stubFetch()
    const wrapper = await app()
    const icons = wrapper.findAll('[data-test="rail-resource"] .ic').map((node) => node.text())
    expect(icons).toEqual(['$', 'D', 'S', 'F', '$'])

    const sessionRow = wrapper.get('[data-test="rail-session"]')
    await sessionRow.trigger('touchmove')
    await sessionRow.trigger('touchend')
    const resource = wrapper.findAll('[data-test="rail-resource"]')[0]
    await resource.trigger('contextmenu', { clientX: 104, clientY: 214 })
    await wrapper.get('[data-test="rail-menu-edit-resource"]').trigger('click')
    expect(wrapper.get('[data-test="form-dialog"]').text()).toContain('编辑资源 · 主环境')
    const environmentSelect = wrapper.get('[data-test="resource-environment"]')
    expect(environmentSelect.attributes('disabled')).toBeDefined()
    expect((wrapper.get('[data-test="resource-name"]').element as HTMLInputElement).value).toBe('devbox shell')
    expect((wrapper.get('[data-test="resource-address"]').element as HTMLInputElement).value).toBe('devbox')
    await wrapper.get('[data-test="resource-username"]').setValue('admin')
    await wrapper.get('[data-test="resource-credential"]').setValue('ssh-alt')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('已更新：devbox shell')

    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    await wrapper.get('[data-test="new-resource"]').trigger('click')
    await wrapper.get('[data-test="resource-environment"]').setValue('家庭实验室')
    expect(wrapper.get('[data-test="form-dialog"]').text()).toContain('新建资源 · 家庭实验室')
  })
})

describe('keyboard chords', () => {
  it('opens forms and resources through chord sequences', async () => {
    stubFetch()
    const wrapper = await app()

    press('n', 'p')
    await flushPromises()
    expect(wrapper.get('[data-test="form-dialog"]').text()).toContain('新建项目')
    await wrapper.get('[data-test="form-cancel"]').trigger('click')
    press('n', 'e')
    await flushPromises()
    expect(wrapper.get('[data-test="form-dialog"]').text()).toContain('新建环境')
    await wrapper.get('[data-test="form-cancel"]').trigger('click')
    press('n', 'r')
    await flushPromises()
    expect(wrapper.get('[data-test="form-dialog"]').text()).toContain('新建资源')
    await wrapper.get('[data-test="form-cancel"]').trigger('click')

    press('g', 'w')
    await flushPromises()
    expect(wrapper.find('[data-test="view-workspace"]').exists()).toBe(true)
    press('g', 'x')
    await flushPromises()

    press('r', 's', 's', 'h')
    await flushPromises()
    expect(wrapper.find('[data-test="ssh-pane"]').exists()).toBe(true)

    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    await wrapper.findAll('[data-test="env-card"]')[2].trigger('click')
    press('r', 's', 'q', 'l')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('当前环境没有 SQL 资源')
  })

  it('ignores chords typed into inputs and modifier shortcuts', async () => {
    stubFetch()
    const wrapper = mount(App, { attachTo: document.body })
    await flushPromises()
    await wrapper.get('[data-test="open-command-rail"]').trigger('click')
    press('g')
    const input = wrapper.get('[data-test="command-input"]').element
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'p', bubbles: true }))
    await flushPromises()
    press('p')
    await flushPromises()
    expect(wrapper.find('[data-test="view-projects"]').exists()).toBe(false)
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'x', ctrlKey: true }))
    await flushPromises()
    wrapper.unmount()
  })
})

describe('task decisions', () => {
  it('reports a missing project before deciding a task', async () => {
    stubFetch((url) => url === '/api/projects' ? json(projectOverview({ projects: [] })) : undefined)
    const wrapper = await app()
    await wrapper.get('[data-test="open-command-rail"]').trigger('click')
    await wrapper.get('[data-test="command-input"]').setValue('schema')
    await wrapper.get('[data-test="command-task-42"]').trigger('click')
    await wrapper.get('[data-test="task-approve"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('请先创建项目')
  })

  it('reports a failed decision from the task view', async () => {
    stubFetch((url, init) => url.includes('/tasks/') && init?.method === 'POST' ? json({ error: 'decision failed' }, 500) : undefined)
    const wrapper = await app()
    await wrapper.get('[data-test="open-command-rail"]').trigger('click')
    await wrapper.get('[data-test="command-input"]').setValue('schema')
    await wrapper.get('[data-test="command-task-42"]').trigger('click')
    await wrapper.get('[data-test="task-reject"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('decision failed')
  })

  it('shows honest placeholders for a task without details', async () => {
    const bare = { id: '#7', title: '最小任务', status: '', meta: '', why: '' }
    stubFetch((url) => url === '/api/projects' ? json(projectOverview({ tasks: [bare] })) : undefined)
    const wrapper = await app()
    await wrapper.get('[data-test="open-command-rail"]').trigger('click')
    await wrapper.get('[data-test="command-input"]').setValue('最小')
    await wrapper.get('[data-test="command-task-7"]').trigger('click')
    const context = wrapper.get('[data-test="task-context"]').text()
    expect(context).toContain('状态：未知')
    expect(context).toContain('约束：未设置')
    expect(context).toContain('暂无执行事件')
    expect(context).not.toContain('为什么失败')
  })
})

describe('failed writes keep the page usable', () => {
  it('surfaces each write failure and still allows renewing', async () => {
    stubFetch((url, init) => {
      if (url === '/api/projects' && init?.method === 'POST') return json({ error: 'project failed' }, 500)
      if (url === '/api/registry/bin') return json({ error: 'bin failed' }, 500)
      if (url === '/api/sessions' && init?.method === 'POST') return json({ error: 'session failed' }, 500)
      if (url === '/api/registry/scan') return json({ error: 'scan failed' }, 500)
      if (url.endsWith('/agent-config')) return json({ error: 'config failed' }, 500)
      if (url === '/api/nodes/tokens' && init?.method === 'POST') return json({ error: 'token failed' }, 500)
      if (url.endsWith('/tokens/revoke')) return json({ error: 'revoke failed' }, 500)
      if (url.endsWith('/copy-config')) return json({ error: 'copy failed' }, 500)
      if (url.endsWith('/archive')) return json({ error: 'archive failed' }, 500)
      if (url === '/api/auth/renew') return json({ error: 'renew failed' }, 500)
      return undefined
    })
    const wrapper = await app()

    await wrapper.get('[data-test="rail-projects"]').trigger('click')
    await wrapper.get('[data-test="new-project"]').trigger('click')
    await wrapper.get('[data-test="form-name"]').setValue('失败项目')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('project failed')
    await wrapper.get('[data-test="form-cancel"]').trigger('click')

    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    await wrapper.get('[data-test="open-registry"]').trigger('click')
    await wrapper.get('[data-test="registry-bin-open"]').trigger('click')
    await wrapper.get('[data-test="form-name"]').setValue('/opt/bin/fail')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('bin failed')
    await wrapper.get('[data-test="form-cancel"]').trigger('click')
    await wrapper.get('[data-test="registry-scan"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('scan failed')

    await wrapper.get('[data-test="rail-sessions"]').trigger('click')
    await wrapper.get('[data-test="new-session"]').trigger('click')
    await wrapper.get('[data-test="form-name"]').setValue('失败会话')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('session failed')
    await wrapper.get('[data-test="form-cancel"]').trigger('click')

    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    await wrapper.findAll('[data-test="add-config"]')[0].trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('config failed')
    await wrapper.get('[data-test="init-token"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('token failed')
    await wrapper.get('[data-test="revoke-token"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('revoke failed')
    const configCopyButton = wrapper.findAll('button').find((button) => button.text().includes('从其他环境复制配置'))
    await configCopyButton?.trigger('click')
    await wrapper.get('[data-test="action-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('copy failed')

    await wrapper.get('[data-test="rail-projects"]').trigger('click')
    await wrapper.get('[data-test="archive-project"]').trigger('click')
    await wrapper.get('[data-test="archive-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('archive failed')

    await wrapper.get('[data-test="rail-more"]').trigger('click')
    await wrapper.get('[data-test="more-settings"]').trigger('click')
    await wrapper.get('[data-test="simulate-expired"]').trigger('click')
    await wrapper.get('[data-test="renew-password"]').setValue('wrong-password')
    await wrapper.get('[data-test="renew-password-toggle"]').trigger('click')
    expect((wrapper.get('[data-test="renew-password"]').element as HTMLInputElement).type).toBe('text')
    await wrapper.get('[data-test="renew-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('renew failed')
  })

  it('defers renewal back to the login page', async () => {
    stubFetch()
    const wrapper = await app()
    await wrapper.get('[data-test="rail-more"]').trigger('click')
    await wrapper.get('[data-test="more-settings"]').trigger('click')
    await wrapper.get('[data-test="simulate-expired"]').trigger('click')
    await wrapper.get('[data-test="renew-later"]').trigger('click')
    expect(wrapper.find('[data-scene="login"]').exists()).toBe(true)
  })

  it('reports nothing to archive when no project exists', async () => {
    stubFetch((url) => url === '/api/projects' ? json(projectOverview({ projects: [] })) : undefined)
    const wrapper = await app()
    await wrapper.get('[data-test="rail-projects"]').trigger('click')
    await wrapper.get('[data-test="archive-project"]').trigger('click')
    await wrapper.get('[data-test="archive-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('没有可归档的项目')
  })
})

describe('environment synchronization edge cases', () => {
  it('updates, appends and ignores malformed environment responses', async () => {
    stubFetch((url, init) => {
      if (url !== '/api/environments' || init?.method !== 'POST') return undefined
      const name = JSON.parse(init.body ?? '{}').name as string
      if (name === '更新环境') return json({ ...environments[0], config_version: 13 })
      if (name === '新增环境') return json({ ...environments[1], name: '新增环境' })
      return json({})
    })
    const wrapper = await app()
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    for (const name of ['更新环境', '新增环境', '坏环境']) {
      await wrapper.get('[data-test="new-environment"]').trigger('click')
      await wrapper.get('[data-test="form-name"]').setValue(name)
      await wrapper.get('[data-test="form-submit"]').trigger('click')
      await flushPromises()
    }
    expect(wrapper.text()).toContain('已创建环境：坏环境')
    expect(wrapper.findAll('[data-test="rail-environment"]').some((node) => node.text().includes('新增环境'))).toBe(true)
  })
})

describe('workspace and project details', () => {
  it('opens sessions and connections from the empty pane', async () => {
    stubFetch()
    const wrapper = await app()
    const emptyButtons = wrapper.findAll('[data-test="pane-empty"] button')
    await emptyButtons[0].trigger('click')
    expect(wrapper.get('[data-test="form-dialog"]').text()).toContain('新建 Agent 会话')
    await wrapper.get('[data-test="form-cancel"]').trigger('click')
    await wrapper.findAll('[data-test="pane-empty"] button')[1].trigger('click')
    expect(wrapper.get('[data-test="form-dialog"]').text()).toContain('新建连接')
    await wrapper.get('[data-test="form-cancel"]').trigger('click')
  })

  it('applies the project environment radio choice to the project form', async () => {
    stubFetch()
    const wrapper = await app()
    await wrapper.get('[data-test="rail-projects"]').trigger('click')
    const radios = wrapper.findAll('input[name="project-environment"]')
    await radios[1].trigger('change')
    await wrapper.get('[data-test="new-project"]').trigger('click')
    expect(wrapper.get('[data-test="form-environment"]').text()).toContain('默认：家庭实验室')
  })

  it('closes the shortcuts dialog from its button', async () => {
    stubFetch()
    const wrapper = await app()
    press('?')
    await flushPromises()
    expect(wrapper.find('[data-test="shortcuts-dialog"]').exists()).toBe(true)
    await wrapper.get('[data-test="shortcuts-close"]').trigger('click')
    expect(wrapper.find('[data-test="shortcuts-dialog"]').exists()).toBe(false)
  })

  it('closes the rail menu from its scrim by click or context menu', async () => {
    stubFetch()
    const wrapper = await app()
    const root = wrapper.get('[data-test="rail-environment-root"]')
    await root.trigger('contextmenu', { clientX: 40, clientY: 80 })
    await wrapper.get('[data-test="rail-menu-scrim"]').trigger('click')
    expect(wrapper.find('[data-test="rail-context-menu"]').exists()).toBe(false)
    await root.trigger('contextmenu', { clientX: 40, clientY: 80 })
    await wrapper.get('[data-test="rail-menu-scrim"]').trigger('contextmenu')
    expect(wrapper.find('[data-test="rail-context-menu"]').exists()).toBe(false)
  })

  it('keeps the last tab when closing the only tab from its menu', async () => {
    stubFetch()
    const wrapper = await app()
    await wrapper.get('[data-test="rail-session"]').trigger('click')
    const tab = wrapper.get('[data-test="pane-tab"]')
    await tab.trigger('touchend')
    await wrapper.get('[data-test="pane-tab-menu"]').trigger('click')
    await wrapper.get('[data-test="pane-menu-close-current"]').trigger('click')
    expect(wrapper.findAll('[data-test="pane-tab"]')).toHaveLength(1)
  })
})

describe('password visibility toggles', () => {
  it('toggles the login password field', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => json({ needs_setup: false, authenticated: false })))
    const wrapper = await app()
    const input = wrapper.get('[data-test="login-password"]')
    expect((input.element as HTMLInputElement).type).toBe('password')
    await wrapper.get('[data-test="login-password-toggle"]').trigger('click')
    expect((input.element as HTMLInputElement).type).toBe('text')
    await wrapper.get('[data-test="login-password-toggle"]').trigger('click')
    expect((input.element as HTMLInputElement).type).toBe('password')
  })

  it('toggles both setup password fields', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => json({ needs_setup: true, authenticated: false })))
    const wrapper = await app()
    await wrapper.get('[data-test="setup-password-toggle"]').trigger('click')
    await wrapper.get('[data-test="setup-confirm-toggle"]').trigger('click')
    expect((wrapper.get('[data-test="setup-password"]').element as HTMLInputElement).type).toBe('text')
    expect((wrapper.get('[data-test="setup-confirm"]').element as HTMLInputElement).type).toBe('text')
  })
})

describe('error shapes', () => {
  it('falls back to a readable message when the thrown error is not an object', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      throw 'offline'
    }))
    const wrapper = await app()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('无法读取运行时数据')
  })
})
