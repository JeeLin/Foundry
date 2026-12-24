import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import App from '../src/App.vue'
import { TOAST_MS } from '../src/app'
import { TASK_ACTION_MERGE, TASK_DECISION_REJECT } from '../src/model'
import { app, contextMenuAt, json, openRenewDialog, projectOverview, sampleTask as task } from './helpers'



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

type Init = { method?: string; body?: string }

type Handler = (url: string, init?: Init) => Response | undefined

function stubFetch(handler?: Handler) {
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: Init) => {
    if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
    const handled = handler?.(url, init)
    if (handled) return handled
    if (url === '/api/nodes') return json([{ name: 'devbox', status: '在线', environment: '主环境', agents: [{ name: 'Amp', status: '能用' }] }])
    if (url === '/api/sessions') return json([{ id: 's1', title: 'API 会话', cwd: '/work', fd_node: 'devbox', fd_agent: 'amp', fd_updated_at: 1766500000 }])
    if (url === '/api/nodes/tokens') return json([{ id: 1, token: 'fdjoin_a', environment: '主环境', revoked: false, used: false }])
    if (url === '/api/projects') return json(projectOverview())
    if (url.startsWith('/api/projects/')) return json([])
    if (url === '/api/environments') return json(environments)
    return json([])
  }))
}

beforeEach(() => {
  vi.restoreAllMocks()
})

describe('rail resource rendering and resource forms', () => {
  it('renders an icon per resource kind and edits a resource from the rail menu', async () => {
    const posted: string[] = []
    stubFetch((url, init) => {
      if (init?.method === 'POST' && url.includes('/resources')) {
        posted.push(url)
        return json([])
      }
      return undefined
    })
    const wrapper = await app()
    const icons = wrapper.findAll('[data-test="rail-resource"] .ic').map((node) => node.text())
    expect(icons).toEqual(['$', 'D', 'S', 'F', '$'])

    const resource = wrapper.findAll('[data-test="rail-resource"]')[0]
    await resource.trigger('contextmenu', contextMenuAt)
    await wrapper.get('[data-test="rail-menu-edit-resource"]').trigger('click')
    expect(wrapper.get('[data-test="form-dialog"]').text()).toContain('编辑资源 · 主环境')
    expect(wrapper.find('[data-test="form-environment"]').exists()).toBe(false)
    expect((wrapper.get('[data-test="resource-name"]').element as HTMLInputElement).value).toBe('devbox shell')
    expect((wrapper.get('[data-test="resource-address"]').element as HTMLInputElement).value).toBe('devbox')
    await wrapper.get('[data-test="resource-username"]').setValue('admin')
    await wrapper.get('[data-test="resource-credential"]').setValue('ssh-alt')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('已更新：devbox shell')

    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    const labCard = wrapper.findAll('[data-test="env-card"]').find((card) => card.text().includes('家庭实验室'))
    if (!labCard) throw new Error('家庭实验室 card missing')
    await labCard.trigger('click')
    await wrapper.get('[data-test="new-resource"]').trigger('click')
    expect(wrapper.find('[data-test="form-environment"]').exists()).toBe(false)
    expect(wrapper.get('[data-test="form-dialog"]').text()).toContain('新建资源 · 家庭实验室')
    await wrapper.get('[data-test="resource-name"]').setValue('lab-db')
    await wrapper.get('[data-test="resource-kind"]').setValue('MySQL')
    expect(wrapper.get('[data-test="resource-kind-hint"]').text()).toContain('mysql://')
    await wrapper.get('[data-test="resource-kind"]').setValue('SQL')
    expect(wrapper.get('[data-test="resource-kind-hint"]').text()).toContain('postgres://')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expect(posted.map(decodeURIComponent)).toEqual(['/api/environments/家庭实验室/resources'])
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
    // A chord key with a modifier must not start a chord: if it did,
    // the following p would complete g p and navigate to projects.
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'g', ctrlKey: true }))
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'p' }))
    await flushPromises()
    expect(wrapper.find('[data-test="view-projects"]').exists()).toBe(false)
    // An armed prefix must be dropped by a modifier key: g, Ctrl+K, p must not
    // complete the g p chord, while Ctrl+K alone still opens the command bar.
    press('g')
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', ctrlKey: true }))
    press('p')
    await flushPromises()
    expect(wrapper.find('[data-test="view-projects"]').exists()).toBe(false)
    expect(wrapper.find('[data-test="command-dialog"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="action-dialog"]').exists()).toBe(false)
    expect(wrapper.find('[data-test="form-dialog"]').exists()).toBe(false)
    wrapper.unmount()
  })
})

describe('task decisions', () => {
  it('reports a missing project before deciding a task', async () => {
    stubFetch((url) => url === '/api/projects' ? json(projectOverview({ projects: [], tasks: [{ ...task, project: '' }] })) : undefined)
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

describe('task creation and drawer actions', () => {
  it('creates a task from the selected project', async () => {
    const posts: Array<{ url: string; body: Record<string, string> }> = []
    stubFetch((url, init) => {
      if (url === '/api/sessions') {
        return json([{ id: 's1', title: '执行 #42', cwd: '/work', fd_node: 'devbox', fd_agent: 'amp', fd_updated_at: 1766500000 }])
      }
      if (url.startsWith('/api/projects/') && init?.method === 'POST') {
        const body = JSON.parse(String(init.body)) as Record<string, string>
        posts.push({ url, body })
        return json({ ...task, id: '#43', title: body.title, meta: body.meta, fd_acceptance: body.acceptance })
      }
      return undefined
    })
    const wrapper = await app()
    press('g', 'p')
    await flushPromises()
    await wrapper.get('[data-test="new-task"]').trigger('click')
    await wrapper.get('[data-test="form-name"]').setValue('新任务')
    await wrapper.get('[data-test="form-task-project"]').setValue('Foundry Core')
    await wrapper.get('[data-test="form-task-meta"]').setValue('仅 mac-mini')
    await wrapper.get('[data-test="form-task-acceptance"]').setValue('测试全绿')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expect(posts[0]).toEqual({ url: '/api/projects/Foundry%20Core/tasks', body: { title: '新任务', meta: '仅 mac-mini', acceptance: '测试全绿' } })
    expect(wrapper.get('[data-test="view-task"]').text()).toContain('任务 #43')
    expect(wrapper.get('[data-test="task-context"]').text()).toContain('验收：测试全绿')
  })

  it('drives the task drawer actions', async () => {
    const posts: Array<{ url: string; body: Record<string, string> }> = []
    stubFetch((url, init) => {
      if (url === '/api/sessions') {
        return json([{ id: 's1', title: '执行 #42', cwd: '/work', fd_node: 'devbox', fd_agent: 'amp', fd_updated_at: 1766500000 }])
      }
      if (url.startsWith('/api/projects/') && init?.method === 'POST') {
        const body = JSON.parse(String(init.body)) as Record<string, string>
        posts.push({ url, body })
        return json({ ...task, status: body.action === '合入' ? '完成' : '在跑', meta: body.meta ?? task.meta, fd_acceptance: body.acceptance ?? '迁移幂等' })
      }
      return undefined
    })
    const wrapper = await app()
    press('g', 'p')
    await flushPromises()
    await wrapper.get('[data-test="task-card"]').trigger('click')
    await wrapper.get('[data-test="task-reassign"]').trigger('click')
    await wrapper.get('[data-test="task-action-cancel"]').trigger('click')
    expect(wrapper.find('[data-test="task-action-dialog"]').exists()).toBe(false)
    await wrapper.get('[data-test="task-reassign"]').trigger('click')
    await wrapper.get('[data-test="dialog-close"]').trigger('click')
    expect(wrapper.find('[data-test="task-action-dialog"]').exists()).toBe(false)
    await wrapper.get('[data-test="task-reassign"]').trigger('click')
    await wrapper.get('[data-test="task-action-node"]').setValue('devbox')
    await wrapper.get('[data-test="task-action-submit"]').trigger('click')
    await flushPromises()
    expect(posts[0].body).toEqual({ action: '换节点重派', node: 'devbox' })

    await wrapper.get('[data-test="task-edit"]').trigger('click')
    await wrapper.get('[data-test="task-action-meta"]').setValue('新约束')
    await wrapper.get('[data-test="task-action-acceptance"]').setValue('新验收')
    await wrapper.get('[data-test="task-action-submit"]').trigger('click')
    await flushPromises()
    expect(posts[1].body).toEqual({ action: '改任务再跑', meta: '新约束', acceptance: '新验收' })

    await wrapper.get('[data-test="task-merge"]').trigger('click')
    await flushPromises()
    expect(posts[2].body).toEqual({ action: '合入' })
    expect(wrapper.get('[data-test="view-task"]').text()).toContain('完成')

    await wrapper.get('[data-test="task-scrim"]').trigger('click')
    expect(wrapper.find('[data-test="view-task"]').exists()).toBe(false)
    await wrapper.get('[data-test="task-card"]').trigger('click')
    await wrapper.get('[data-test="task-open-site"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-test="view-workspace"]').exists()).toBe(true)
    expect(wrapper.text()).toContain('执行 #42')
  })

  it('requires a node, a project and a title for task writes', async () => {
    stubFetch((url) => url === '/api/projects' ? json(projectOverview({ projects: [], tasks: [{ ...task, project: '' }] })) : undefined)
    const wrapper = await app()
    press('g', 'p')
    await flushPromises()
    await wrapper.get('[data-test="new-task"]').trigger('click')
    await wrapper.get('[data-test="form-name"]').setValue('无项目任务')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('请先创建项目')
    await wrapper.get('[data-test="form-cancel"]').trigger('click')

    await wrapper.get('[data-test="open-command-rail"]').trigger('click')
    await wrapper.get('[data-test="command-input"]').setValue('schema')
    await wrapper.get('[data-test="command-task-42"]').trigger('click')
    await wrapper.get('[data-test="task-reassign"]').trigger('click')
    await wrapper.get('[data-test="task-action-submit"]').trigger('click')
    expect(wrapper.get('[data-test="toast"]').text()).toContain('请填写节点')
    await wrapper.get('[data-test="task-action-node"]').setValue('devbox')
    await wrapper.get('[data-test="task-action-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('请先创建项目')
    await wrapper.get('[data-test="task-open-site"]').trigger('click')
    expect(wrapper.find('[data-test="view-workspace"]').exists()).toBe(true)
    expect(wrapper.get('[data-test="toast"]').text()).toContain('暂无会话记录')
  })
})

describe('token renewal dialog', () => {
  it('defers renewal without leaving the current page', async () => {
    stubFetch()
    const wrapper = await app()
    await openRenewDialog(wrapper)
    expect(wrapper.get('[data-test="renew-dialog"]').text()).not.toContain('回到登录页')
    await wrapper.get('[data-test="renew-later"]').trigger('click')
    expect(wrapper.find('[data-test="renew-dialog"]').exists()).toBe(false)
    expect(wrapper.find('[data-scene="app"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="view-settings"]').exists()).toBe(true)
    expect(wrapper.get('[data-test="toast"]').text()).toContain('登录已过期')
  })

  it('forgets a typed renewal password when Escape closes the dialog', async () => {
    stubFetch()
    const wrapper = await app()
    await openRenewDialog(wrapper)
    await wrapper.get('[data-test="renew-password"]').setValue('secret-value')
    await wrapper.get('[data-test="renew-password-toggle"]').trigger('click')
    expect((wrapper.get('[data-test="renew-password"]').element as HTMLInputElement).type).toBe('text')
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))
    await flushPromises()
    expect(wrapper.find('[data-test="renew-dialog"]').exists()).toBe(false)
    await wrapper.get('[data-test="renew-open"]').trigger('click')
    const input = wrapper.get('[data-test="renew-password"]').element as HTMLInputElement
    expect(input.value).toBe('')
    expect(input.type).toBe('password')
  })

  it('closes the renewal dialog with its close button', async () => {
    stubFetch()
    const wrapper = await app()
    await openRenewDialog(wrapper)
    expect(wrapper.get('[data-test="renew-dialog"]').text()).toContain('单用户自托管模式')
    await wrapper.get('[data-test="renew-close"]').trigger('click')
    expect(wrapper.find('[data-test="renew-dialog"]').exists()).toBe(false)
  })
})

describe('failed writes keep the page usable', () => {
  // One case per failing write: the page must show the hub's message and stay usable.
  it.each([
    ['creating a project', '/api/projects', 'POST', 'project failed', async (wrapper: VueWrapper) => {
      await wrapper.get('[data-test="rail-projects"]').trigger('click')
      await wrapper.get('[data-test="new-project"]').trigger('click')
      await wrapper.get('[data-test="form-name"]').setValue('失败项目')
      await wrapper.get('[data-test="form-submit"]').trigger('click')
    }],
    ['registering a bin', '/api/registry/bin', undefined, 'bin failed', async (wrapper: VueWrapper) => {
      await wrapper.get('[data-test="rail-environments"]').trigger('click')
      await wrapper.get('[data-test="open-registry"]').trigger('click')
      await wrapper.get('[data-test="registry-bin-open"]').trigger('click')
      await wrapper.get('[data-test="form-name"]').setValue('/opt/bin/fail')
      await wrapper.get('[data-test="form-submit"]').trigger('click')
    }],
    ['scanning the registry', '/api/registry/scan', undefined, 'scan failed', async (wrapper: VueWrapper) => {
      await wrapper.get('[data-test="rail-environments"]').trigger('click')
      await wrapper.get('[data-test="open-registry"]').trigger('click')
      await wrapper.get('[data-test="registry-scan"]').trigger('click')
    }],
    ['creating a session', '/api/sessions', 'POST', 'session failed', async (wrapper: VueWrapper) => {
      await wrapper.get('[data-test="rail-sessions"]').trigger('click')
      await wrapper.get('[data-test="new-session"]').trigger('click')
      await wrapper.get('[data-test="form-name"]').setValue('失败会话')
      await wrapper.get('[data-test="form-submit"]').trigger('click')
    }],
    ['adding a config item', '/agent-config', undefined, 'config failed', async (wrapper: VueWrapper) => {
      await wrapper.get('[data-test="rail-environments"]').trigger('click')
      await wrapper.findAll('[data-test="add-config"]')[0].trigger('click')
    }],
    ['creating an admission token', '/api/nodes/tokens', 'POST', 'token failed', async (wrapper: VueWrapper) => {
      await wrapper.get('[data-test="rail-environments"]').trigger('click')
      await wrapper.get('[data-test="init-token"]').trigger('click')
    }],
    ['revoking an admission token', '/tokens/revoke', undefined, 'revoke failed', async (wrapper: VueWrapper) => {
      await wrapper.get('[data-test="rail-environments"]').trigger('click')
      await wrapper.get('[data-test="revoke-token"]').trigger('click')
    }],
    ['copying config from another environment', '/copy-config', undefined, 'copy failed', async (wrapper: VueWrapper) => {
      await wrapper.get('[data-test="rail-environments"]').trigger('click')
      await wrapper.get('[data-test="copy-config"]').trigger('click')
      await wrapper.get('[data-test="action-submit"]').trigger('click')
    }],
    ['archiving a project', '/archive', undefined, 'archive failed', async (wrapper: VueWrapper) => {
      await wrapper.get('[data-test="rail-projects"]').trigger('click')
      await wrapper.get('[data-test="archive-project"]').trigger('click')
      await wrapper.get('[data-test="archive-submit"]').trigger('click')
    }],
  ])('reports a failed %s and keeps the page usable', async (_name, path, method, message, act) => {
    stubFetch((url, init) => {
      const matches = method ? url === path && init?.method === method : url.endsWith(path)
      return matches ? json({ error: message }, 500) : undefined
    })
    const wrapper = await app()
    await act(wrapper)
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain(message)
    expect(wrapper.find('[data-scene="app"]').exists()).toBe(true)
  })

  it('offers renewal instead of a dead-end error when a write is unauthorized', async () => {
    stubFetch((url, init) => url === '/api/registry/scan' && init?.method === 'POST'
      ? json({ error: 'unauthorized' }, 401)
      : undefined)
    const wrapper = await app()
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    await wrapper.get('[data-test="open-registry"]').trigger('click')
    await wrapper.get('[data-test="registry-scan"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-test="renew-dialog"]').exists()).toBe(true)
    expect(wrapper.get('[data-test="toast"]').text()).toContain('登录已过期')
    expect(wrapper.get('[data-test="toast"]').classes()).not.toContain('err')
  })

  it('keeps the renewal dialog usable after a failed renewal', async () => {
    stubFetch((url) => url === '/api/auth/renew' ? json({ error: 'renew failed' }, 500) : undefined)
    const wrapper = await app()
    await openRenewDialog(wrapper)
    await wrapper.get('[data-test="renew-password"]').setValue('wrong-password')
    await wrapper.get('[data-test="renew-password-toggle"]').trigger('click')
    expect((wrapper.get('[data-test="renew-password"]').element as HTMLInputElement).type).toBe('text')
    await wrapper.get('[data-test="renew-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('renew failed')
    expect(wrapper.find('[data-test="renew-dialog"]').exists()).toBe(true)
  })




  it('re-shows a repeated error toast with alert styling', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    try {
      stubFetch((url, init) => url.endsWith('/archive') && init?.method === 'PUT'
        ? json({ error: 'archive failed' }, 500)
        : undefined)
      const wrapper = await app()
      await wrapper.get('[data-test="rail-projects"]').trigger('click')
      const archive = async () => {
        await wrapper.get('[data-test="archive-project"]').trigger('click')
        await wrapper.get('[data-test="archive-submit"]').trigger('click')
        await flushPromises()
      }
      await archive()
      const first = wrapper.get('[data-test="toast"]')
      expect(first.text()).toContain('archive failed')
      expect(first.attributes('role')).toBe('alert')
      expect(first.classes()).toContain('err')
      vi.advanceTimersByTime(TOAST_MS)
      await flushPromises()
      expect(wrapper.find('[data-test="toast"]').exists()).toBe(false)
      await archive()
      expect(wrapper.get('[data-test="toast"]').text()).toContain('archive failed')
      expect(wrapper.get('[data-test="toast"]').attributes('role')).toBe('alert')
    } finally {
      vi.useRealTimers()
    }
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

  it('archives the project the menu was opened on', async () => {
    const archived: Array<{ url: string; body: unknown }> = []
    stubFetch((url, init) => {
      if (url === '/api/projects') {
        return json(projectOverview({
          projects: [
            { name: 'Alpha', environment: '主环境', archived: false },
            { name: 'Beta', environment: '主环境', archived: false },
          ],
        }))
      }
      if (url.endsWith('/archive')) {
        archived.push({ url, body: init?.body ? JSON.parse(init.body) : null })
        return json([])
      }
      return undefined
    })
    const wrapper = await app()
    const rows = wrapper.findAll('[data-test="rail-project"]')
    expect(rows.map((row) => row.text())).toEqual(['Alpha主环境', 'Beta主环境'])
    await rows[1].trigger('contextmenu', { clientX: 40, clientY: 80 })
    await wrapper.get('[data-test="rail-menu-archive-project"]').trigger('click')
    await wrapper.get('[data-test="archive-submit"]').trigger('click')
    await flushPromises()
    expect(archived).toEqual([{ url: '/api/projects/Beta/archive', body: { archived: true } }])
    expect(wrapper.get('[data-test="toast"]').text()).toContain('项目已归档：Beta')
  })

  it('removes a resource from the environment after confirmation', async () => {
    const removals: string[] = []
    stubFetch((url, init) => {
      if (init?.method === 'DELETE') {
        removals.push(url)
        return json([])
      }
      return undefined
    })
    const wrapper = await app()
    const resource = wrapper.findAll('[data-test="rail-resource"]')[0]
    await resource.trigger('contextmenu', contextMenuAt)
    await wrapper.get('[data-test="rail-menu-remove-resource"]').trigger('click')
    expect(wrapper.get('[data-test="action-dialog"]').text()).toContain('devbox shell 将从资源列表移除')
    await wrapper.get('[data-test="action-submit"]').trigger('click')
    await flushPromises()
    expect(removals).toEqual(['/api/environments/%E4%B8%BB%E7%8E%AF%E5%A2%83/resources/1'])
    expect(wrapper.get('[data-test="toast"]').text()).toContain('已移除：devbox shell')
  })

  it('deletes a project only after confirmation', async () => {
    const deletes: string[] = []
    stubFetch((url, init) => {
      if (init?.method === 'DELETE') {
        deletes.push(url)
        return json([])
      }
      return undefined
    })
    const wrapper = await app()
    await wrapper.get('[data-test="rail-project"]').trigger('click')
    await wrapper.get('[data-test="delete-project"]').trigger('click')
    expect(wrapper.get('[data-test="delete-confirm"]').text()).toContain('删除项目 · Foundry Core')
    await wrapper.get('[data-test="delete-cancel"]').trigger('click')
    expect(deletes).toEqual([])
    await wrapper.get('[data-test="delete-project"]').trigger('click')
    await wrapper.get('[data-test="dialog-close"]').trigger('click')
    expect(deletes).toEqual([])
    await wrapper.get('[data-test="delete-project"]').trigger('click')
    await wrapper.get('[data-test="delete-submit"]').trigger('click')
    await flushPromises()
    expect(deletes).toEqual(['/api/projects/Foundry%20Core'])
    expect(wrapper.get('[data-test="toast"]').text()).toContain('已删除项目：Foundry Core')
    await wrapper.get('[data-test="rail-project"]').trigger('contextmenu', { clientX: 10, clientY: 10 })
    await wrapper.get('[data-test="rail-menu-delete-project"]').trigger('click')
    await wrapper.get('[data-test="delete-submit"]').trigger('click')
    await flushPromises()
    expect(deletes).toEqual(['/api/projects/Foundry%20Core', '/api/projects/Foundry%20Core'])
  })

  it('offers resource and copy entries on the environment rail menu', async () => {
    const posts: string[] = []
    stubFetch((url, init) => {
      if (init?.method === 'POST' && url.includes('/resources')) {
        posts.push(url)
        return json([])
      }
      return undefined
    })
    const wrapper = await app()
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    const openMenu = async () => {
      await wrapper.get('[data-test="rail-environment"]').trigger('contextmenu', { clientX: 10, clientY: 10 })
    }
    await openMenu()
    await wrapper.get('[data-test="rail-menu-new-resource"]').trigger('click')
    expect(wrapper.get('[data-test="form-dialog"]').text()).toContain('新建资源 · 主环境')
    await wrapper.get('[data-test="resource-name"]').setValue('rail 资源')
    await wrapper.get('[data-test="resource-address"]').setValue('nas')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expect(posts).toEqual([`/api/environments/${encodeURIComponent('主环境')}/resources`])
    expect(wrapper.get('[data-test="toast"]').text()).toContain('已创建：rail 资源')

    const writeText = vi.fn(async () => {})
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true })
    await openMenu()
    await wrapper.get('[data-test="rail-menu-copy-environment-name"]').trigger('click')
    await flushPromises()
    expect(writeText).toHaveBeenCalledWith('主环境')
    expect(wrapper.get('[data-test="toast"]').text()).toContain('已复制环境名')

    Object.defineProperty(navigator, 'clipboard', {
      value: { writeText: vi.fn(async () => { throw new Error('denied') }) },
      configurable: true
    })
    await openMenu()
    await wrapper.get('[data-test="rail-menu-copy-environment-name"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('复制失败')

    await openMenu()
    await wrapper.get('[data-test="rail-menu-copy-environment"]').trigger('click')
    expect(wrapper.get('[data-test="action-dialog"]').text()).toContain('复制当前环境')
  })

  it('deletes the current environment and reports hub refusals', async () => {
    let attempts = 0
    stubFetch((url, init) => {
      if (init?.method === 'DELETE' && url.startsWith('/api/environments/')) {
        attempts += 1
        if (attempts === 1) return json({ error: 'environment is used by a project' }, 400)
        return json([])
      }
      return undefined
    })
    const wrapper = await app()
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    await wrapper.get('[data-test="rail-environment"]').trigger('contextmenu', { clientX: 10, clientY: 10 })
    await wrapper.get('[data-test="rail-menu-delete-environment"]').trigger('click')
    expect(wrapper.get('[data-test="delete-confirm"]').text()).toContain('删除环境 · 主环境')
    await wrapper.get('[data-test="dialog-close"]').trigger('click')
    await wrapper.get('[data-test="delete-environment"]').trigger('click')
    await wrapper.get('[data-test="delete-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('environment is used by a project')
    await wrapper.get('[data-test="delete-submit"]').trigger('click')
    await flushPromises()
    expect(attempts).toBe(2)
    expect(wrapper.get('[data-test="toast"]').text()).toContain('已删除环境：主环境')
  })

  it('renames the project the menu was opened on', async () => {
    const renames: Array<{ url: string; body: unknown }> = []
    stubFetch((url, init) => {
      if (url.startsWith('/api/projects/') && init?.method === 'PUT' && !url.endsWith('/archive')) {
        renames.push({ url, body: init.body ? JSON.parse(init.body) : null })
        return json({ name: 'Beta 2', environment: '主环境', archived: false })
      }
      return undefined
    })
    const wrapper = await app()
    await wrapper.get('[data-test="rail-project"]').trigger('contextmenu', { clientX: 40, clientY: 80 })
    await wrapper.get('[data-test="rail-menu-rename-project"]').trigger('click')
    await wrapper.get('[data-test="action-name"]').setValue('  ')
    await wrapper.get('[data-test="action-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('请输入项目名称')
    expect(renames).toEqual([])
    await wrapper.get('[data-test="action-name"]').setValue('Beta 2')
    await wrapper.get('[data-test="action-submit"]').trigger('click')
    await flushPromises()
    expect(renames).toEqual([{ url: '/api/projects/Foundry%20Core', body: { name: 'Beta 2' } }])
    expect(wrapper.get('[data-test="toast"]').text()).toContain('项目已重命名：Beta 2')
  })
})

describe('form submission in flight', () => {
  it('posts one request when the submit button is clicked twice', async () => {
    const posts: string[] = []
    stubFetch((url, init) => {
      if (url === '/api/projects' && init?.method === 'POST') {
        posts.push(init.body ?? '')
        return json({ name: '并发项目', environment: '主环境', stats: {}, tasks: [] })
      }
      return undefined
    })
    const wrapper = await app()
    await wrapper.get('[data-test="rail-projects"]').trigger('click')
    await wrapper.get('[data-test="new-project"]').trigger('click')
    await wrapper.get('[data-test="form-name"]').setValue('并发项目')
    const submit = wrapper.get('[data-test="form-submit"]')
    void submit.trigger('click')
    void submit.trigger('click')
    await flushPromises()
    expect(posts).toHaveLength(1)
    expect(wrapper.find('[data-test="form-dialog"]').exists()).toBe(false)
  })
})

describe('environment synchronization edge cases', () => {
  it('reloads environments when creation reports an existing name', async () => {
    let created = false
    stubFetch((url, init) => {
      if (url === '/api/environments' && init?.method === 'POST') {
        created = true
        return json({ error: 'environment already exists' }, 400)
      }
      if (url === '/api/environments' && created) {
        return json([...environments, { ...environments[0], name: '重复环境' }])
      }
      return undefined
    })
    const wrapper = await app()
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    await wrapper.get('[data-test="new-environment"]').trigger('click')
    await wrapper.get('[data-test="form-name"]').setValue('重复环境')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('environment already exists')
    expect(wrapper.findAll('[data-test="rail-environment"]').some((node) => node.text().includes('重复环境'))).toBe(true)
  })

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
    const cards = wrapper.findAll('[data-test="env-card"]')
    expect(cards).toHaveLength(4)
    expect(cards.some((node) => node.text().includes('主环境') && node.text().includes('配置 v13'))).toBe(true)
    expect(cards.some((node) => node.text().includes('新增环境'))).toBe(true)
    expect(wrapper.findAll('[data-test="rail-environment"]').some((node) => node.text().includes('新增环境'))).toBe(true)
  })
})

describe('session resume', () => {
  it('resumes a session only once while it stays open', async () => {
    const resumes: string[] = []
    stubFetch((url) => {
      if (url === '/api/sessions/resume') {
        resumes.push(url)
        return json([])
      }
      return undefined
    })
    const wrapper = await app()
    await wrapper.get('[data-test="rail-sessions"]').trigger('click')
    await wrapper.get('[data-test="session-continue"]').trigger('click')
    await flushPromises()
    expect(resumes).toHaveLength(1)
    await wrapper.get('[data-test="rail-sessions"]').trigger('click')
    await wrapper.get('[data-test="session-continue"]').trigger('click')
    await flushPromises()
    expect(resumes).toHaveLength(1)
    expect(wrapper.find('[data-test="view-workspace"]').exists()).toBe(true)
  })

  it('keeps two sessions with the same title apart', async () => {
    stubFetch((url) => {
      if (url !== '/api/sessions') return undefined
      return json([
        { id: 's1', title: '同名会话', cwd: '/a', fd_node: 'devbox', fd_agent: 'amp', fd_updated_at: 1766500000 },
        { id: 's2', title: '同名会话', cwd: '/b', fd_node: 'laptop', fd_agent: 'amp', fd_updated_at: 1766500000 },
      ])
    })
    const wrapper = await app()
    const rail = wrapper.findAll('[data-test="rail-session"]')
    await rail[0].trigger('click')
    await rail[1].trigger('click')
    await flushPromises()
    const tabs = wrapper.findAll('.ws-panes .pane')[0].findAll('[data-test="pane-tab"]')
    expect(tabs).toHaveLength(2)
    await tabs[1].trigger('click')
    const pane = wrapper.findAll('.ws-panes .pane')[0]
    expect(pane.text()).toContain('node: laptop')
    expect(pane.text()).not.toContain('node: devbox')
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
    // Only the session form remains: the workspace has no connection entry.
    expect(wrapper.findAll('[data-test="pane-empty"] button')).toHaveLength(1)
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

  it('opens one project detail and returns to the all-projects view', async () => {
    stubFetch((url) => {
      if (url !== '/api/projects') return undefined
      return json(projectOverview({
        projects: [
          { name: 'Foundry Core', environment: '主环境', archived: false },
          { name: 'Beta', environment: '家庭实验室', archived: false },
        ],
        tasks: [
          { ...task, id: '#42', project: 'Foundry Core' },
          { ...task, id: '#43', title: 'Beta 任务', status: '在跑', project: 'Beta' },
        ],
      }))
    })
    const wrapper = await app()
    await wrapper.get('[data-test="rail-projects"]').trigger('click')
    expect(wrapper.find('[data-test="project-detail"]').exists()).toBe(false)
    expect(wrapper.find('[data-test="new-project"]').exists()).toBe(true)

    await wrapper.findAll('[data-test="rail-project"]')[0].trigger('click')
    expect(wrapper.get('[data-test="project-detail"]').text()).toContain('Foundry Core')
    expect(wrapper.find('[data-test="new-project"]').exists()).toBe(false)
    expect(wrapper.get('[data-test="project-stats"]').findAll('.stat b').map((node) => node.text())).toEqual(['0', '0', '0', '1'])
    const cards = wrapper.findAll('[data-test="task-card"]').map((card) => card.text()).join(' ')
    expect(cards).toContain('#42')
    expect(cards).not.toContain('#43')

    await wrapper.get('[data-test="archive-project"]').trigger('click')
    expect(wrapper.find('[data-test="archive-confirm"]').exists()).toBe(true)
    await wrapper.get('[data-test="archive-cancel"]').trigger('click')

    await wrapper.get('[data-test="new-task"]').trigger('click')
    expect(wrapper.find('[data-test="form-dialog"]').exists()).toBe(true)
    await wrapper.get('[data-test="form-cancel"]').trigger('click')

    await wrapper.get('[data-test="project-open-environment"]').trigger('click')
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)

    await wrapper.get('[data-test="rail-projects"]').trigger('click')
    await wrapper.findAll('[data-test="rail-project"]')[0].trigger('click')
    await wrapper.get('[data-test="project-back"]').trigger('click')
    expect(wrapper.find('[data-test="project-detail"]').exists()).toBe(false)
    expect(wrapper.find('[data-test="new-project"]').exists()).toBe(true)
  })



})

describe('dialog and menu dismissal', () => {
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

describe('unified dialog shell', () => {
  it('exposes dialog semantics per variant and closes from scrim, close button and cancel', async () => {
    stubFetch()
    const wrapper = await app()

    press('?')
    await flushPromises()
    const shortcuts = wrapper.get('[data-test="shortcuts-dialog"]')
    expect(shortcuts.attributes('role')).toBe('dialog')
    expect(shortcuts.attributes('aria-modal')).toBe('true')
    expect(shortcuts.classes()).toContain('dialog-info')
    await wrapper.get('[data-test="dialog-scrim"]').trigger('click')
    expect(wrapper.find('[data-test="shortcuts-dialog"]').exists()).toBe(false)

    await wrapper.get('[data-test="rail-projects"]').trigger('click')
    await wrapper.get('[data-test="archive-project"]').trigger('click')
    expect(wrapper.get('[data-test="archive-confirm"]').classes()).toContain('dialog-danger')
    await wrapper.get('[data-test="archive-cancel"]').trigger('click')
    expect(wrapper.find('[data-test="archive-confirm"]').exists()).toBe(false)

    await wrapper.findAll('[data-test="rail-resource"]')[0].trigger('contextmenu', contextMenuAt)
    await wrapper.get('[data-test="rail-menu-remove-resource"]').trigger('click')
    expect(wrapper.get('[data-test="action-dialog"]').classes()).toContain('dialog-confirm')
    await wrapper.get('[data-test="dialog-close"]').trigger('click')
    expect(wrapper.find('[data-test="action-dialog"]').exists()).toBe(false)

    await openRenewDialog(wrapper)
    expect(wrapper.get('[data-test="renew-dialog"]').classes()).toContain('dialog-warning')
    await wrapper.get('[data-test="renew-close"]').trigger('click')
    expect(wrapper.find('[data-test="renew-dialog"]').exists()).toBe(false)

    await wrapper.get('[data-test="rail-more"]').trigger('click')
    await wrapper.get('[data-test="more-logout"]').trigger('click')
    await wrapper.get('[data-test="dialog-close"]').trigger('click')
    expect(wrapper.find('[data-test="logout-confirm"]').exists()).toBe(false)
    await wrapper.get('[data-test="more-logout"]').trigger('click')
    await wrapper.get('[data-test="logout-cancel"]').trigger('click')
    expect(wrapper.find('[data-test="logout-confirm"]').exists()).toBe(false)
  })
})

describe('task project routing', () => {
  it('sends decisions and actions to the project that owns the task', async () => {
    const posts: Array<{ url: string; body: unknown }> = []
    stubFetch((url, init) => {
      if (url === '/api/projects') {
        return json(projectOverview({
          projects: [
            { name: 'Alpha', environment: '主环境', archived: false },
            { name: 'Beta', environment: '主环境', archived: false },
          ],
          tasks: [
            { ...task, id: '#41', title: 'Alpha 任务', project: 'Alpha' },
            { ...task, id: '#42', title: 'Beta 任务', project: 'Beta' },
          ],
        }))
      }
      if (url.startsWith('/api/projects/') && init?.method === 'POST') {
        posts.push({ url, body: JSON.parse(init.body ?? '{}') })
        return json({ ...task, id: '#42', project: 'Beta' })
      }
      return undefined
    })
    const wrapper = await app()
    await wrapper.get('[data-test="open-command-rail"]').trigger('click')
    await wrapper.get('[data-test="command-input"]').setValue('Beta')
    expect(wrapper.get('[data-test="command-task-42"]').text()).toContain('Beta · 失败')
    await wrapper.get('[data-test="command-task-42"]').trigger('click')
    await wrapper.get('[data-test="task-merge"]').trigger('click')
    await flushPromises()
    expect(posts).toEqual([
      { url: '/api/projects/Beta/tasks/%2342/action', body: expect.objectContaining({ action: TASK_ACTION_MERGE }) },
    ])
    await wrapper.get('[data-test="task-reject"]').trigger('click')
    await flushPromises()
    // The decision body carries both the verdict and the task title as the
    // reason, so a swapped or dropped field fails this test.
    expect(posts).toEqual([
      { url: '/api/projects/Beta/tasks/%2342/action', body: expect.objectContaining({ action: TASK_ACTION_MERGE }) },
      { url: '/api/projects/Beta/tasks/%2342/decision', body: { decision: TASK_DECISION_REJECT, reason: '迁移脚本 schema 冲突' } },
    ])
  })
})

describe('command palette states', () => {
  it('shows an empty state when nothing matches', async () => {
    stubFetch()
    const wrapper = await app()
    await wrapper.get('[data-test="open-command-rail"]').trigger('click')
    await wrapper.get('[data-test="command-input"]').setValue('zzz')
    expect(wrapper.find('[data-test="command-empty"]').exists()).toBe(true)
    expect(wrapper.findAll('[data-test="command-dialog"] .cmd-row')).toHaveLength(0)
    await wrapper.get('[data-test="command-input"]').setValue('')
    expect(wrapper.find('[data-test="command-empty"]').exists()).toBe(false)
  })
})

describe('workspace panes', () => {
  it('reports a failed clipboard write when copying a tab title', async () => {
    stubFetch()
    Object.defineProperty(navigator, 'clipboard', { value: { writeText: vi.fn(async () => { throw new Error('denied') }) }, configurable: true })
    const wrapper = await app()
    await wrapper.get('[data-test="rail-session"]').trigger('click')
    await wrapper.get('[data-test="pane-tab"]').trigger('contextmenu')
    await wrapper.get('[data-test="pane-menu-copy-title"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('复制失败')
  })
  it('reports when there is no tab title to copy', async () => {
    stubFetch()
    const wrapper = await app()
    await wrapper.get('[data-test="pane-tab-menu"]').trigger('click')
    await wrapper.get('[data-test="pane-menu-copy-title"]').trigger('click')
    expect(wrapper.get('[data-test="toast"]').text()).toContain('没有可复制的标题')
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
  it('renders each pane its own active tab', async () => {
    stubFetch()
    const wrapper = await app()
    await wrapper.get('[data-test="rail-session"]').trigger('click')
    expect(wrapper.findAll('.ws-panes .pane')[0].text()).toContain('agent: amp')
    await wrapper.get('[data-test="new-pane"]').trigger('click')
    expect(wrapper.findAll('.ws-panes .pane')).toHaveLength(2)
    await wrapper.get('[data-test="rail-resource"]').trigger('click')
    expect(wrapper.findAll('.ws-panes .pane')[1].find('[data-test="ssh-pane"]').exists()).toBe(true)
    // Focus the first pane's tab while the second pane is the active one.
    await wrapper.findAll('.ws-panes .pane')[0].findAll('[data-test="pane-tab"]')[0].trigger('click')
    const panes = wrapper.findAll('.ws-panes .pane')
    expect(panes[0].find('[data-test="ssh-pane"]').exists()).toBe(false)
    expect(panes[0].text()).toContain('agent: amp')
    expect(panes[1].find('[data-test="ssh-pane"]').exists()).toBe(true)
  })

  it('opens a MySQL resource as a SQL pane', async () => {
    stubFetch((url) => {
      if (url !== '/api/environments') return undefined
      return json([{
        ...environments[0],
        resources: [{ id: 9, name: 'mysql-prod', address: 'mysql://db:3306', mcp: true, mode: '只读', fd_kind: 'MySQL' }],
      }])
    })
    const wrapper = await app()
    await wrapper.get('[data-test="rail-resource"]').trigger('click')
    expect(wrapper.find('[data-test="sql-pane"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="pane-foot"]').text()).toContain('MySQL')
  })

  it('keeps same-named tabs distinct when opened from two environments', async () => {
    stubFetch((url) => {
      if (url !== '/api/environments') return undefined
      return json([
        { ...environments[0], name: 'A', resources: [{ id: 1, name: 'shared', address: 'addr-a', mcp: false, mode: '只读', fd_kind: 'SSH' }] },
        { ...environments[1], name: 'B', resources: [{ id: 2, name: 'shared', address: 'addr-b', mcp: false, mode: '只读', fd_kind: 'SSH' }] },
      ])
    })
    const wrapper = await app()
    const resources = wrapper.findAll('[data-test="rail-resource"]')
    await resources[0].trigger('click')
    await resources[1].trigger('click')
    expect(wrapper.findAll('[data-test="pane-tab"]').map((tab) => tab.text())).toEqual(['shared', 'shared'])
    await wrapper.findAll('[data-test="pane-tab"]')[0].trigger('click')
    expect(wrapper.findAll('[data-test="pane-tab"]').map((tab) => tab.classes().includes('active'))).toEqual([true, false])
    expect(wrapper.get('[data-test="ssh-pane"]').text()).toContain('addr-a')
  })
})

describe('honest projections', () => {
  it('surfaces the server error of a failed runtime endpoint', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      if (url === '/api/nodes') return json({ error: 'boom' }, 500)
      return json([])
    }))
    const wrapper = await app()
    const toast = wrapper.get('[data-test="toast"]').text()
    expect(toast).toContain('boom')
    expect(toast).toContain('500')
  })

  it('reports an error when a runtime endpoint returns an empty body', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      if (url === '/api/nodes') return json(null)
      return json([])
    }))
    const wrapper = await app()
    const toast = wrapper.get('[data-test="toast"]').text()
    expect(toast).toContain('无法读取运行时数据')
    // The toast names the endpoint that came back empty, not just that something failed.
    expect(toast).toContain('/api/nodes')
    expect(toast).toContain('响应为空')
  })

  it('shows the last-seen time of a session instead of a made-up status', async () => {
    stubFetch((url) => {
      if (url === '/api/sessions') return json([
        { id: 's1', title: '今天的会话', cwd: '/work', fd_node: 'devbox', fd_agent: 'amp', fd_updated_at: Math.floor(Date.now() / 1000) },
        { id: 's2', title: '没有时间的会话', cwd: '/work', fd_node: 'devbox', fd_agent: 'amp' },
      ])
    })
    const wrapper = await app()
    await wrapper.get('[data-test="rail-sessions"]').trigger('click')
    const table = wrapper.get('[data-test="view-sessions"]')
    expect(table.get('thead').text()).toContain('更新')
    expect(table.get('thead').text()).not.toContain('状态')
    const rows = table.findAll('tbody tr')
    const now = new Date()
    const clock = `${String(now.getHours()).padStart(2, '0')}:${String(now.getMinutes()).padStart(2, '0')}`
    expect(rows[0].text()).toContain(clock)
    expect(rows[1].text()).toContain('—')
    expect(table.text()).not.toContain('未知')
  })

  it('does not fabricate a token countdown in settings', async () => {
    stubFetch()
    const wrapper = await app()
    await wrapper.get('[data-test="rail-more"]').trigger('click')
    await wrapper.get('[data-test="more-settings"]').trigger('click')
    const settings = wrapper.get('[data-test="view-settings"]')
    expect(settings.text()).toContain('Web 会话有效')
    expect(settings.text()).not.toContain('token 剩余')
    expect(settings.text()).not.toContain('14:32')
  })

  it('shows a board column for every status the Hub uses', async () => {
    stubFetch((url) => {
      if (url !== '/api/projects') return undefined
      return json(projectOverview({
        tasks: [
          { ...task, id: '#1', title: '等待审批', status: '等你决定' },
          { ...task, id: '#2', title: '已经合入', status: '完成' },
        ],
      }))
    })
    const wrapper = await app()
    await wrapper.get('[data-test="rail-project"]').trigger('click')
    const heads = wrapper.findAll('.board-col h3').map((head) => head.text())
    expect(heads).toEqual(expect.arrayContaining(['等你决定 1', '完成 1']))
    const decision = wrapper.findAll('.board-col').find((col) => col.text().includes('等你决定'))
    expect(decision?.findAll('[data-test="task-card"]')).toHaveLength(1)
    expect(wrapper.get('[data-test="project-stats"]').findAll('.stat b').map((node) => node.text())[1]).toBe('1')
  })

  it('shows real registry license and distribution without inferring ACP status', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      if (url === '/api/registry') return json([{ id: 'amp', name: 'Amp', version: '1.0', license: 'MIT', distribution: 'npx', authMethods: ['none'] }])
      return json([])
    }))
    const wrapper = await app()
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    await wrapper.get('[data-test="open-registry"]').trigger('click')
    const registry = wrapper.get('[data-test="view-registry"]')
    expect(registry.get('[data-test="registry-license"]').text()).toBe('MIT')
    expect(registry.get('[data-test="registry-distribution"]').text()).toBe('npx')
    expect(registry.text()).toContain('由节点握手决定')
    expect(registry.text()).not.toContain('待握手')
  })

  it('closes an information dialog with OK and validates the grant task id', async () => {
    stubFetch()
    const wrapper = await app()
    const resource = wrapper.findAll('[data-test="rail-resource"]')[0]
    await resource.trigger('contextmenu', contextMenuAt)
    await wrapper.get('[data-test="rail-menu-view-grants"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-test="action-dialog"]').exists()).toBe(true)
    await wrapper.get('[data-test="action-submit"]').trigger('click')
    expect(wrapper.find('[data-test="action-dialog"]').exists()).toBe(false)

    await resource.trigger('contextmenu', contextMenuAt)
    await wrapper.get('[data-test="rail-menu-grant-resource"]').trigger('click')
    await wrapper.get('[data-test="action-grant-task"]').setValue('  ')
    await wrapper.get('[data-test="action-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('请输入任务 ID')
  })

  it('rescans agents through the real registry endpoint', async () => {
    const scans: string[] = []
    stubFetch((url) => {
      if (url !== '/api/registry/scan') return undefined
      scans.push(url)
      return json([])
    })
    const wrapper = await app()
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    await wrapper.get('[data-test="rescan-agents"]').trigger('click')
    await flushPromises()
    expect(scans).toEqual(['/api/registry/scan'])
    expect(wrapper.get('[data-test="toast"]').text()).toContain('Registry 重新扫描已触发')
  })
})
