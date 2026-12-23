import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import App from '../src/App.vue'

function json(body: unknown): Response {
  return new Response(JSON.stringify(body), { status: 200, headers: { 'content-type': 'application/json' } })
}

async function app(): Promise<VueWrapper> {
  const wrapper = mount(App)
  await flushPromises()
  return wrapper
}

const defaultSessions = [
  { id: 's1', title: 'API 会话', cwd: '/work', fd_node: 'devbox', fd_agent: 'amp', fd_status: '能用' },
  { id: 's2', title: '迁移会话', cwd: '/repo', fd_node: 'devbox', fd_agent: 'goose', fd_status: '能用' },
]
let sessionRows = defaultSessions

beforeEach(() => {
  vi.restoreAllMocks()
  sessionRows = defaultSessions
  vi.stubGlobal('fetch', vi.fn(async (url: string, init?: { method?: string }) => {
    if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
    if (url === '/api/nodes') return json([{ name: 'devbox', status: '在线', agents: [{ name: 'Amp', status: '能用' }] }])
    if (url === '/api/sessions') return json(sessionRows)
    if (url === '/api/nodes/tokens' && !init?.method) return json([{ id: 1, token: 'fdjoin_default', revoked: false, used: false }])
    if (url === '/api/projects' && init?.method === 'POST') return json({ name: '新项目', environment: '主环境', archived: false })
    if (url === '/api/projects') return json({ projects: [{ name: 'Foundry Core', environment: '主环境', archived: false }], stats: { running: 0, pending_decision: 0, pending_acceptance: 0, recent_failed: 0 }, tasks: [{ id: '#42', title: '迁移脚本 schema 冲突', status: '失败', meta: '残留 worktree', why: '残留 worktree 导致旧 schema', fd_step: '步骤3 开发', fd_review: '第1轮', fd_bugs: '1（🔴 迁移幂等）', fd_report: '.mdflow/milestones/v0.1.7-reports/round1/step4b-code-review.md', fd_git_ref: '77b78ad', fd_events: '审批 · 等待决定' }] })
    if (url.startsWith('/api/projects/')) return json({ ok: true })
    if (url === '/api/environments') return json(defaultEnvironments)
    return json({ ok: true })
  }))
})

const defaultEnvironments = [
  {
    name: '主环境',
    resources: [{ id: 1, name: 'devbox shell', address: 'devbox', mcp: false, mode: '只读', kind: 'SSH' }, { id: 2, name: 'staging-mysql', address: 'mysql://db', mcp: true, mode: '只读', fd_sensitive: true, fd_task_grants: '#61', kind: 'SQL' }],
    config: { providers: [], skills: [], rules: [], context: [] },
    config_version: 12,
    sync_status: '3/6 待同步',
    synced_at: 0,
    next_resource_id: 3,
    nodes: ['devbox'],
    agents: ['opencode', 'goose'],
  },
  {
    name: '家庭实验室',
    resources: [{ id: 1, name: 'nas-s3', address: 's3://nas', mcp: true, mode: '只读', kind: 'S3' }, { id: 2, name: 'build-runner', address: 'build-runner', mcp: false, mode: '只读', kind: 'SSH' }],
    config: { providers: [], skills: [], rules: [], context: [] },
    config_version: 11,
    sync_status: '已同步',
    synced_at: 0,
    next_resource_id: 3,
    nodes: ['build-runner'],
    agents: ['dsh'],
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

describe('prototype-aligned shell', () => {
  it('unmounts cleanly and ignores unsupported routes', async () => {
    const wrapper = await app()
    expect(wrapper.find('[data-test="mobile-topbar"]').exists()).toBe(true)
    expect(wrapper.findAll('[data-test="mobile-topbar"] button').map((button) => button.text())).toEqual(['☰', '搜索', '环境', '项目', '会话', '通知'])
    await wrapper.get('[data-test="mobile-quick-environments"]').trigger('click')
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)
    await wrapper.get('[data-test="mobile-quick-projects"]').trigger('click')
    expect(wrapper.find('[data-test="view-projects"]').exists()).toBe(true)
    await wrapper.get('[data-test="mobile-quick-sessions"]').trigger('click')
    expect(wrapper.find('[data-test="view-sessions"]').exists()).toBe(true)
    await wrapper.get('[data-test="mobile-quick-notifications"]').trigger('click')
    expect(wrapper.find('[data-test="view-notifications"]').exists()).toBe(true)
    await wrapper.get('[data-test="mobile-quick-search"]').trigger('click')
    expect(wrapper.find('[data-test="command-dialog"]').exists()).toBe(true)
    await wrapper.get('[data-test="command-input"]').setValue('')
    await wrapper.get('[data-test="open-drawer"]').trigger('click')
    expect(wrapper.get('[data-test="rail"]').classes()).toContain('open')
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'q' }))
    await flushPromises()
    expect(wrapper.find('[data-test="command-dialog"]').exists()).toBe(true)
    const command = new KeyboardEvent('keydown', { key: 'k', ctrlKey: true })
    window.dispatchEvent(command)
    await flushPromises()
    expect(wrapper.find('[data-test="command-dialog"]').exists()).toBe(true)
    expect(wrapper.find('[data-scene="app"]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('opens workspace forms, panes, context and session actions', async () => {
    const wrapper = await app()
    await wrapper.get('[data-test="new-session"]').trigger('click')
    expect(wrapper.find('[data-test="form-dialog"]').exists()).toBe(true)
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    expect(wrapper.text()).toContain('请先填写名称')
    await wrapper.get('[data-test="form-name"]').setValue('新 Agent 会话')
    await wrapper.get('[data-test="form-environment"]').setValue('家庭实验室')
    await wrapper.get('[data-test="form-agent"]').setValue('goose')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('已提交：新 Agent 会话 · 家庭实验室')
    await wrapper.get('[data-test="toggle-context"]').trigger('click')
    expect(wrapper.text()).toContain('会话 新 Agent 会话')
    await wrapper.get('[data-test="new-pane"]').trigger('click')
    expect(wrapper.findAll('[data-test="close-pane"]')).toHaveLength(2)
    await wrapper.findAll('[data-test="close-pane"]')[0].trigger('click')
    expect(wrapper.findAll('[data-test="close-pane"]')).toHaveLength(0)
    await wrapper.get('[data-test="new-pane"]').trigger('click')
    await wrapper.findAll('[data-test="close-pane"]')[0].trigger('click')
    const paneTabs = wrapper.findAll('[data-test="pane-tab"]')
    await paneTabs[0].trigger('click')
    await paneTabs[paneTabs.length - 1].trigger('click')
    await wrapper.get('[data-test="new-connection"]').trigger('click')
    await wrapper.get('[data-test="form-kind"]').setValue('SSH')
    await wrapper.get('[data-test="form-name"]').setValue('devbox')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    expect(wrapper.text()).toContain('devbox')
    expect(wrapper.find('[data-test="ssh-pane"]').exists()).toBe(true)
    await wrapper.get('[data-test="ssh-key"]').trigger('click')
    expect(wrapper.text()).toContain('已发送按键')
  })

  it('opens session list and reopens sessions in current or new pane', async () => {
    const wrapper = await app()
    await wrapper.get('[data-test="rail-sessions"]').trigger('click')
    expect(wrapper.find('[data-test="view-sessions"]').exists()).toBe(true)
    await wrapper.get('[data-test="session-continue"]').trigger('click')
    expect(wrapper.find('[data-test="view-workspace"]').exists()).toBe(true)
    await wrapper.get('[data-test="rail-sessions"]').trigger('click')
    await wrapper.findAll('[data-test="session-continue"]')[1].trigger('click')
    await wrapper.get('[data-test="view-workspace"] button').trigger('click')
    await wrapper.get('[data-test="rail-sessions"]').trigger('click')
    await wrapper.get('[data-test="session-new-pane"]').trigger('click')
    expect(wrapper.findAll('[data-test="close-pane"]')).toHaveLength(2)
    await wrapper.get('[data-test="rail-session"]').trigger('click')
    await wrapper.get('[data-test="rail-session"]').trigger('click')
    await wrapper.get('[data-test="rail-session"]').trigger('click')
    await wrapper.get('[data-test="rail-session"]').trigger('click')
    await wrapper.get('[data-test="rail-environment"]').trigger('click')
    await wrapper.get('[data-test="rail-project"]').trigger('click')
    await wrapper.get('[data-test="rail-project"]').trigger('click')
    await wrapper.get('[data-test="rail-project"]').trigger('click')
    await wrapper.get('[data-test="rail-sessions"]').trigger('click')
    await wrapper.get('[data-test="session-continue"]').trigger('click')
    await wrapper.get('[data-test="rail-sessions"]').trigger('click')
    await wrapper.get('[data-test="rail-brand"]').trigger('click')
    await wrapper.get('[data-test="rail-sessions"]').trigger('click')
    await wrapper.get('[data-test="session-row-menu"]').trigger('click')
    expect(wrapper.find('[data-test="session-context-menu"]').exists()).toBe(true)
    await wrapper.get('[data-test="session-menu-new-pane"]').trigger('click')
    expect(wrapper.findAll('[data-test="close-pane"]').length).toBeGreaterThanOrEqual(2)
  })

  it('opens rail context menus at the click position and applies actions', async () => {
    const wrapper = await app()
    await wrapper.get('[data-test="rail-environment-root"]').trigger('contextmenu', { clientX: 88, clientY: 142 })
    await wrapper.get('[data-test="rail-context-menu"]').trigger('contextmenu')
    expect(wrapper.find('[data-test="rail-context-menu"]').exists()).toBe(true)
    const menu = wrapper.get('[data-test="rail-context-menu"]')
    expect(menu.attributes('style')).toContain('left: 88px')
    expect(menu.attributes('style')).toContain('top: 142px')
    expect(menu.text()).toContain('新建环境')
    await wrapper.get('[data-test="rail-menu-open-environments"]').trigger('click')
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)
    await wrapper.get('[data-test="rail-environment-root"]').trigger('contextmenu', { clientX: 88, clientY: 142 })
    await wrapper.get('[data-test="rail-menu-new-environment"]').trigger('click')
    expect(wrapper.get('[data-test="form-dialog"]').text()).toContain('新建')

    const env = wrapper.get('[data-test="rail-environment"]')
    await env.trigger('contextmenu', { clientX: 96, clientY: 186 })
    expect(wrapper.get('[data-test="rail-context-menu"]').text()).toContain('生成准入令牌')

    const resource = wrapper.get('[data-test="rail-resource"]')
    await resource.trigger('click')
    expect(wrapper.find('[data-test="view-workspace"]').exists()).toBe(true)
    await resource.trigger('contextmenu', { clientX: 104, clientY: 214 })
    expect(wrapper.get('[data-test="rail-context-menu"]').text()).toContain('切换作为 MCP')
    await wrapper.get('[data-test="rail-menu-clone-resource"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('已克隆：devbox shell 副本')

    await resource.trigger('contextmenu', { clientX: 104, clientY: 214 })
    await wrapper.get('[data-test="rail-menu-toggle-mcp"]').trigger('click')
    await flushPromises()
    await resource.trigger('contextmenu', { clientX: 104, clientY: 214 })
    await wrapper.get('[data-test="rail-menu-toggle-mode"]').trigger('click')
    await flushPromises()
    await resource.trigger('contextmenu', { clientX: 104, clientY: 214 })
    await wrapper.get('[data-test="rail-menu-open-resource"]').trigger('click')
    expect(wrapper.find('[data-test="view-workspace"]').exists()).toBe(true)
    await resource.trigger('contextmenu', { clientX: 104, clientY: 214 })
    await wrapper.get('[data-test="rail-menu-view-grants"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="action-dialog"]').text()).toContain('授权任务')
    await wrapper.get('[data-test="action-cancel"]').trigger('click')
    await resource.trigger('contextmenu', { clientX: 104, clientY: 214 })
    await wrapper.get('[data-test="rail-menu-remove-resource"]').trigger('click')
    expect(wrapper.get('[data-test="action-dialog"]').text()).toContain('从')
    await wrapper.get('[data-test="action-cancel"]').trigger('click')

    await env.trigger('contextmenu', { clientX: 96, clientY: 186 })
    await wrapper.get('[data-test="rail-menu-sync-config"]').trigger('click')
    await flushPromises()
    await env.trigger('contextmenu', { clientX: 96, clientY: 186 })
    await wrapper.get('[data-test="rail-menu-init-token"]').trigger('click')
    await flushPromises()

    await wrapper.get('[data-test="rail-project-root"]').trigger('contextmenu', { clientX: 72, clientY: 260 })
    expect(wrapper.get('[data-test="rail-context-menu"]').text()).toContain('打开项目看板')
    const project = wrapper.get('[data-test="rail-project"]')
    await wrapper.get('[data-test="rail-menu-open-projects"]').trigger('click')
    expect(wrapper.find('[data-test="view-projects"]').exists()).toBe(true)
    await project.trigger('contextmenu', { clientX: 80, clientY: 286 })
    await wrapper.get('[data-test="rail-menu-open-project"]').trigger('click')
    expect(wrapper.find('[data-test="view-projects"]').exists()).toBe(true)
    await wrapper.get('[data-test="rail-projects"]').trigger('click')
    await project.trigger('contextmenu', { clientX: 80, clientY: 286 })
    await wrapper.get('[data-test="rail-menu-rename-project"]').trigger('click')
    expect(wrapper.get('[data-test="action-dialog"]').text()).toContain('重命名项目')
    await wrapper.get('[data-test="action-cancel"]').trigger('click')
    await project.trigger('contextmenu', { clientX: 80, clientY: 286 })
    await wrapper.get('[data-test="rail-menu-archive-project"]').trigger('click')
    expect(wrapper.get('[data-test="archive-confirm"]').exists()).toBe(true)
    await wrapper.findAll('[data-test="archive-confirm"] button')[0].trigger('click')

    await wrapper.get('[data-test="rail-session-root"]').trigger('contextmenu', { clientX: 64, clientY: 330 })
    await wrapper.get('[data-test="rail-menu-open-workspace"]').trigger('click')
    expect(wrapper.find('[data-test="view-workspace"]').exists()).toBe(true)
    await wrapper.get('[data-test="rail-session-root"]').trigger('contextmenu', { clientX: 64, clientY: 330 })
    await wrapper.get('[data-test="rail-menu-new-session"]').trigger('click')
    expect(wrapper.find('[data-test="form-dialog"]').exists()).toBe(true)
    await wrapper.get('[data-test="form-cancel"]').trigger('click')

    await wrapper.get('[data-test="rail-project-root"]').trigger('contextmenu', { clientX: 72, clientY: 260 })
    expect(wrapper.get('[data-test="rail-context-menu"]').text()).toContain('打开项目看板')

    await project.trigger('contextmenu', { clientX: 80, clientY: 286 })
    expect(wrapper.get('[data-test="rail-context-menu"]').text()).toContain('归档')

    await wrapper.get('[data-test="rail-session-root"]').trigger('contextmenu', { clientX: 64, clientY: 330 })
    expect(wrapper.get('[data-test="rail-context-menu"]').text()).toContain('新 Agent 会话')
    const blank = wrapper.get('[data-test="rail"]')
    await blank.trigger('contextmenu', { clientX: 20, clientY: 400 })
    expect(wrapper.get('[data-test="rail-context-menu"]').text()).toContain('打开命令面板')
    await wrapper.get('[data-test="rail-menu-open-command"]').trigger('click')
    expect(wrapper.find('[data-test="command-dialog"]').exists()).toBe(true)
  })

  it('opens project actions, task drawer and archive confirmation', async () => {
    const wrapper = await app()
    await wrapper.get('[data-test="rail-projects"]').trigger('click')
    await wrapper.get('[data-test="new-project"]').trigger('click')
    await wrapper.get('[data-test="manage-environments"]').trigger('click')
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)
    await wrapper.get('[data-test="rail-projects"]').trigger('click')
    await wrapper.get('[data-test="new-project"]').trigger('click')
    await wrapper.get('[data-test="form-name"]').setValue('新项目')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('已创建：新项目')
    await wrapper.get('[data-test="task-card"]').trigger('click')
    expect(wrapper.find('[data-test="view-task"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="task-context"]').text()).toContain('mdflow · 步骤3 开发 · 第1轮 · Bugs 1（🔴 迁移幂等） · git 77b78ad')
    expect(wrapper.find('[data-test="task-events"]').text()).toContain('审批 · 等待决定')
    await wrapper.get('[data-test="view-task"] button').trigger('click')
    await wrapper.get('[data-test="rail-projects"]').trigger('click')
    await wrapper.get('[data-test="archive-project"]').trigger('click')
    expect(wrapper.find('[data-test="archive-confirm"]').exists()).toBe(true)
    await wrapper.get('[data-test="archive-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('项目已归档')
    await wrapper.get('[data-test="archive-project"]').trigger('click')
    await wrapper.findAll('[data-test="archive-confirm"] button')[0].trigger('click')
  })

  it('opens pane tab context menu and applies tab actions', async () => {
    const wrapper = await app()
    await wrapper.get('[data-test="rail-session"]').trigger('click')
    await wrapper.get('[data-test="new-pane"]').trigger('click')
    await wrapper.get('[data-test="new-pane"]').trigger('click')
    const paneTabs = wrapper.findAll('.ws-panes .pane')[1].findAll('[data-test="pane-tab"]')
    expect(paneTabs).toHaveLength(1)
    await paneTabs[0].trigger('contextmenu')
    expect(wrapper.find('[data-test="pane-tab-context-menu"]').exists()).toBe(true)
    await wrapper.get('[data-test="pane-menu-close-right"]').trigger('click')
    expect(wrapper.findAll('[data-test="pane-tab-context-menu"]')).toHaveLength(0)
    await wrapper.get('[data-test="new-connection"]').trigger('click')
    await wrapper.get('[data-test="form-name"]').setValue('第二个连接')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    const activePane = wrapper.findAll('.ws-panes .pane')[1]
    await activePane.findAll('[data-test="pane-tab"]')[0].trigger('contextmenu')
    await wrapper.get('[data-test="pane-menu-close-others"]').trigger('click')
    expect(activePane.findAll('[data-test="pane-tab"]')).toHaveLength(1)
    await activePane.findAll('[data-test="pane-tab"]')[0].trigger('contextmenu')
    await wrapper.get('[data-test="pane-menu-copy-title"]').trigger('click')
    expect(wrapper.text()).toContain('已复制标题')
    await activePane.findAll('[data-test="pane-tab"]')[0].trigger('contextmenu')
    await wrapper.get('[data-test="pane-menu-new-connection"]').trigger('click')
    expect(wrapper.find('[data-test="form-dialog"]').exists()).toBe(true)
    await wrapper.get('[data-test="form-cancel"]').trigger('click')
  })

  it('states the read-only SQL guard without faking execution', async () => {
    const wrapper = await app()
    await wrapper.get('[data-test="new-connection"]').trigger('click')
    await wrapper.get('[data-test="form-kind"]').setValue('SQL')
    await wrapper.get('[data-test="form-name"]').setValue('staging-mysql')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    expect(wrapper.find('[data-test="sql-pane"]').exists()).toBe(true)
    expect(wrapper.findAll('[data-test="sql-saved-query"]')).toHaveLength(3)
    await wrapper.get('[data-test="sql-saved-query"]').trigger('click')
    await wrapper.get('[data-test="sql-editor"]').setValue('select id from tasks;')
    await wrapper.get('[data-test="sql-run"]').trigger('click')
    expect(wrapper.text()).toContain('只读查询：仅允许 SELECT / SHOW / EXPLAIN；DELETE / UPDATE / DROP 等多语句与写操作被拒绝')
    expect(wrapper.text()).not.toContain('只读查询已执行')
    expect(wrapper.get('[data-test="sql-pane"] table').text()).toContain('运行只读查询后在此显示结果')
    await wrapper.get('[data-test="sql-editor"]').setValue('   ')
    await wrapper.get('[data-test="sql-run"]').trigger('click')
    expect(wrapper.text()).toContain('没有可运行的查询')
    await wrapper.get('[data-test="sql-save"]').trigger('click')
    expect(wrapper.text()).toContain('已保存到当前 SQL 资源')
  })

  it('opens context menus with long press, cancels short touch and closes sessions', async () => {
    vi.useFakeTimers()
    try {
      const wrapper = await app()
      const session = wrapper.get('[data-test="rail-session"]')
      await session.trigger('touchstart')
      await session.trigger('touchend')
      vi.advanceTimersByTime(500)
      expect(wrapper.find('[data-test="session-context-menu"]').exists()).toBe(false)
      await session.trigger('touchstart')
      vi.advanceTimersByTime(500)
      await flushPromises()
      expect(wrapper.find('[data-test="session-context-menu"]').exists()).toBe(true)
      await wrapper.get('[data-test="rail-session-menu"]').trigger('contextmenu')
      expect(wrapper.find('[data-test="session-context-menu"]').exists()).toBe(true)
      await session.trigger('contextmenu')
      expect(wrapper.find('[data-test="session-context-menu"]').exists()).toBe(true)
      await wrapper.get('[data-test="rail-session-menu"]').trigger('click')
      expect(wrapper.find('[data-test="session-context-menu"]').exists()).toBe(true)
      await wrapper.get('[data-test="session-menu-continue"]').trigger('click')
      expect(wrapper.find('[data-test="session-context-menu"]').exists()).toBe(false)
      await wrapper.get('[data-test="rail-sessions"]').trigger('click')
      await wrapper.get('[data-test="session-row-menu"]').trigger('click')
      await wrapper.get('[data-test="session-menu-continue"]').trigger('click')
      expect(wrapper.find('[data-test="view-workspace"]').exists()).toBe(true)
      const paneTab = wrapper.get('[data-test="pane-tab"]')
      await paneTab.trigger('touchstart')
      await paneTab.trigger('touchmove')
      vi.advanceTimersByTime(500)
      expect(wrapper.find('[data-test="pane-tab-context-menu"]').exists()).toBe(false)
      await wrapper.get('[data-test="new-connection"]').trigger('click')
      await wrapper.get('[data-test="form-name"]').setValue('第二个连接')
      await wrapper.get('[data-test="form-submit"]').trigger('click')
      await paneTab.trigger('touchstart')
      vi.advanceTimersByTime(500)
      await flushPromises()
      expect(wrapper.find('[data-test="pane-tab-context-menu"]').exists()).toBe(true)
      await wrapper.get('[data-test="pane-menu-close-current"]').trigger('click')
      expect(wrapper.find('[data-test="pane-tab-context-menu"]').exists()).toBe(false)
      await wrapper.get('[data-test="pane-tab-menu"]').trigger('contextmenu')
      expect(wrapper.find('[data-test="pane-tab-context-menu"]').exists()).toBe(true)
      await paneTab.trigger('contextmenu')
      expect(wrapper.find('[data-test="pane-tab-context-menu"]').exists()).toBe(true)
      await wrapper.get('[data-test="pane-tab-menu"]').trigger('click')
      expect(wrapper.find('[data-test="pane-tab-context-menu"]').exists()).toBe(true)
    } finally {
      vi.useRealTimers()
    }
  })

  it('opens environment actions and registry flow', async () => {
    const wrapper = await app()
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    const stats = wrapper.get('[data-test="env-stats"]')
    expect(stats.findAll('.stat')).toHaveLength(4)
    expect(stats.text()).toContain('资源 / MCP 候选')
    expect(stats.text()).toContain('配置版本')
    expect(wrapper.get('[data-test="toc-agents"]').text()).toBe('查看 Agent')
    const scrollIntoView = vi.spyOn(Element.prototype, 'scrollIntoView')
    await wrapper.get('[data-test="toc-agents"]').trigger('click')
    expect(scrollIntoView).toHaveBeenCalledTimes(1)
    expect(scrollIntoView.mock.contexts[0]).toBe(wrapper.get('[data-test="agents-section"]').element)
    expect(wrapper.text()).not.toContain('已定位到 Agent 可用性')
    await wrapper.get('[data-test="open-registry"]').trigger('click')
    expect(wrapper.find('[data-test="view-registry"]').exists()).toBe(true)
    await wrapper.findAll('[data-test="view-registry"] button')[1].trigger('click')
    await wrapper.get('[data-test="view-registry"] button').trigger('click')
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)
    await wrapper.get('[data-test="copy-environment"]').trigger('click')
    expect(wrapper.find('[data-test="action-dialog"]').exists()).toBe(true)
    await wrapper.get('[data-test="action-submit"]').trigger('click')
    await flushPromises()
    await wrapper.get('[data-test="new-resource"]').trigger('click')
    await wrapper.get('[data-test="resource-name"]').setValue('redis-cache')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('已创建：redis-cache')
    await wrapper.get('[data-test="view-environments"] aside button').trigger('click')
    expect(wrapper.find('[data-test="action-dialog"]').exists()).toBe(false)
    await wrapper.get('[data-test="rescan-agents"]').trigger('click')
    await wrapper.get('[data-test="sync-config"]').trigger('click')
    await flushPromises()
    await wrapper.get('[data-test="init-token"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('旧令牌仍需手动撤销')
    await wrapper.get('[data-test="add-environment"]').trigger('click')
    await wrapper.get('[data-test="form-cancel"]').trigger('click')
    expect(wrapper.find('[data-test="form-dialog"]').exists()).toBe(false)
    await wrapper.get('[data-test="add-project"]').trigger('click')
    await wrapper.get('[data-test="form-cancel"]').trigger('click')
  })

  it('opens and cancels the session and environment forms', async () => {
    const wrapper = await app()
    await wrapper.get('[data-test="rail-sessions"]').trigger('click')
    expect(wrapper.find('[data-test="view-sessions"]').exists()).toBe(true)
    await wrapper.get('[data-test="rail-session"]').trigger('click')
    expect(wrapper.find('[data-test="view-workspace"]').exists()).toBe(true)
    for (const trigger of ['new-session', 'add-session']) {
      await wrapper.get(`[data-test="${trigger}"]`).trigger('click')
      expect(wrapper.find('[data-test="form-dialog"]').exists()).toBe(true)
      await wrapper.get('[data-test="form-cancel"]').trigger('click')
      expect(wrapper.find('[data-test="form-dialog"]').exists()).toBe(false)
    }
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)
    await wrapper.get('[data-test="new-environment"]').trigger('click')
    expect(wrapper.find('[data-test="form-dialog"]').exists()).toBe(true)
    await wrapper.get('[data-test="form-cancel"]').trigger('click')
    expect(wrapper.find('[data-test="form-dialog"]').exists()).toBe(false)
    const byText = (text: string) => wrapper.findAll('[data-test="view-environments"] button').filter((button) => button.text() === text).at(-1)
    await byText('去接入节点')!.trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('已生成新令牌')
    await byText('去登记资源')!.trigger('click')
    expect(wrapper.get('[data-test="form-dialog"]').text()).toContain('新建资源')
    await wrapper.get('[data-test="form-cancel"]').trigger('click')
    await byText('去同步配置')!.trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('配置已下发')
    await byText('查看 Agent 注册表')!.trigger('click')
    expect(wrapper.find('[data-test="view-registry"]').exists()).toBe(true)
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    await byText('Agent 注册表')!.trigger('click')
    expect(wrapper.find('[data-test="view-registry"]').exists()).toBe(true)
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    await byText('打开 Agent 注册表')!.trigger('click')
    expect(wrapper.find('[data-test="view-registry"]').exists()).toBe(true)
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    await wrapper.get('[data-test="rescan-agents"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('Registry 重新扫描已触发')
    await byText('从其他环境复制配置')!.trigger('click')
    expect(wrapper.find('[data-test="action-dialog"]').exists()).toBe(true)
    await wrapper.get('[data-test="action-cancel"]').trigger('click')
    expect(wrapper.find('[data-test="action-dialog"]').exists()).toBe(false)
  })

  it('opens command task search, notice actions and settings theme', async () => {
    const wrapper = await app()
    await wrapper.get('[data-test="open-command-rail"]').trigger('click')
    await wrapper.get('[data-test="command-input"]').setValue('schema')
    expect(wrapper.text()).toContain('任务 #42')
    await wrapper.get('[data-test="command-task-42"]').trigger('click')
    expect(wrapper.find('[data-test="view-task"]').text()).toContain('任务 #42 · 迁移脚本 schema 冲突')
    expect(wrapper.find('[data-test="command-dialog"]').exists()).toBe(false)
    await wrapper.get('[data-test="open-command-rail"]').trigger('click')
    await wrapper.get('[data-test="command-input"]').setValue('项目')
    await wrapper.get('[data-test="command-projects"]').trigger('click')
    expect(wrapper.find('[data-test="view-projects"]').exists()).toBe(true)
    await wrapper.get('[data-test="rail-notifications"]').trigger('click')
    await wrapper.findAll('[data-test="view-notifications"] button').at(-1)?.trigger('click')
    await wrapper.get('[data-test="rail-notifications"]').trigger('click')
    await wrapper.get('[data-test="open-command-rail"]').trigger('click')
    await wrapper.get('[data-test="command-input"]').setValue('')
    expect(wrapper.find('[data-test="view-notifications"]').exists()).toBe(true)
    await wrapper.get('[data-test="rail-notifications"]').trigger('click')
    await wrapper.get('[data-test="read-all"]').trigger('click')
    await wrapper.get('[data-test="rail-more"]').trigger('click')
    await wrapper.get('[data-test="more-settings"]').trigger('click')
    await wrapper.get('[data-test="theme-dark"]').trigger('click')
    expect(document.documentElement.dataset.theme).toBe('dark')
    expect(wrapper.get('[data-test="toast"]').text()).toContain('主题：dark')
    await wrapper.get('[data-test="theme-eye"]').trigger('click')
    expect(document.documentElement.dataset.theme).toBe('eye')
    await wrapper.get('[data-test="theme-light"]').trigger('click')
    expect(document.documentElement.dataset.theme).toBe('light')
    await wrapper.get('[data-test="simulate-expired"]').trigger('click')
    expect(wrapper.find('[data-test="renew-dialog"]').exists()).toBe(true)
    await wrapper.get('[data-test="renew-password"]').setValue('foundry2026')
    await wrapper.get('[data-test="renew-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-test="renew-dialog"]').exists()).toBe(false)
    await wrapper.get('[data-test="settings-admission"]').trigger('click')
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)
    await wrapper.get('[data-test="rail-brand"]').trigger('click')
  })

  it('opens only the session whose title mentions the task id as a token', async () => {
    sessionRows = [
      { id: 's421', title: '讨论 #421', cwd: '/w', fd_node: 'devbox', fd_agent: 'amp', fd_status: '能用' },
      { id: 's42', title: '处理 #42 的问题', cwd: '/w', fd_node: 'devbox', fd_agent: 'amp', fd_status: '能用' },
    ]
    const wrapper = await app()
    await wrapper.get('[data-test="open-command-rail"]').trigger('click')
    await wrapper.get('[data-test="command-input"]').setValue('schema')
    await wrapper.get('[data-test="command-task-42"]').trigger('click')
    await wrapper.get('[data-test="task-open-site"]').trigger('click')
    const tabs = wrapper.findAll('[data-test="pane-tab"]').map((tab) => tab.text())
    expect(tabs).toContain('处理 #42 的问题')
    expect(tabs).not.toContain('讨论 #421')
  })
})

describe('api projection fallbacks', () => {
  it('shows mdflow context and opens corresponding task from notices', async () => {
    const notices = [
      {
        id: 1,
        kind: '审批',
        title: '任务 #61 需要审批：使用 staging-mysql',
        meta: 'Foundry Core · 敏感资源授权 · 8 min ago',
        read: false,
        taskId: '#61',
        context: { step: '步骤4d 功能验收', review: '第1轮', bugs: '0', report: '.mdflow/milestones/v0.1.6-reports/round1/step4d-acceptance.md', gitRef: 'f479f0e' },
      },
      { id: 2, kind: '审批', title: '任务 #99 需要审批', meta: '家庭实验室 · 敏感资源授权', read: false, taskId: '#99' },
    ]
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      if (url === '/api/notifications') return json(notices)
      if (url === '/api/projects') return json({ projects: [{ name: 'Foundry Core', environment: '主环境', archived: false }], stats: { running: 0, pending_decision: 0, pending_acceptance: 0, recent_failed: 0 }, tasks: [{ id: '#61', title: '使用 staging-mysql', status: '待办', meta: '敏感资源授权', why: '等待审批' }] })
      if (url === '/api/environments') return json(defaultEnvironments)
      return json({ ok: true })
    }))
    const wrapper = await app()
    await wrapper.get('[data-test="rail-notifications"]').trigger('click')
    expect(wrapper.text()).toContain('mdflow · 步骤4d 功能验收 · 第1轮 · Bugs 0')
    expect(wrapper.text()).toContain('报告 .mdflow/milestones/v0.1.6-reports/round1/step4d-acceptance.md · git f479f0e')
    expect(wrapper.text()).toContain('mdflow · 未记录 · 未记录 · Bugs 未记录')
    await wrapper.findAll('[data-test="notice-open"]')[0].trigger('click')
    expect(wrapper.find('[data-test="view-task"]').text()).toContain('任务 #61')
    await wrapper.get('[data-test="rail-notifications"]').trigger('click')
    await wrapper.findAll('[data-test="notice-open"]')[1].trigger('click')
    expect(wrapper.find('[data-test="view-task"]').text()).toContain('任务 #99 · 任务 #99 需要审批')
    await wrapper.get('[data-test="rail-notifications"]').trigger('click')
    await wrapper.get('[data-test="notice-decide"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('任务 #61 审批已记录')
    await wrapper.get('[data-test="rail-notifications"]').trigger('click')
    await wrapper.get('[data-test="notice-reject"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('任务 #61 拒绝已记录')
  })

  it('sends environment purpose and admission when creating', async () => {
    const posts: string[] = []
    vi.stubGlobal('fetch', vi.fn(async (url: string, init?: { method?: string; body?: string }) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      if (url === '/api/environments' && init?.method === 'POST') {
        posts.push(init.body ?? '')
        return json({ name: '新环境', purpose: '团队日常开发', admission: '手动批准', resources: [], config: { providers: [], skills: [], rules: [], context: [] }, config_version: 1, sync_status: '待同步', synced_at: 0, next_resource_id: 1, nodes: [], agents: [] })
      }
      if (url === '/api/projects') return json({ projects: [], stats: { running: 0, pending_decision: 0, pending_acceptance: 0, recent_failed: 0 }, tasks: [] })
      if (url === '/api/environments') return json([])
      return json({ ok: true })
    }))
    const wrapper = await app()
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    await wrapper.get('[data-test="new-environment"]').trigger('click')
    await wrapper.get('[data-test="form-name"]').setValue('新环境')
    await wrapper.get('[data-test="form-admission"]').setValue('手动批准')
    await wrapper.get('[data-test="form-purpose"]').setValue('团队日常开发')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expect(posts).toHaveLength(1)
    expect(JSON.parse(posts[0])).toEqual({ name: '新环境', purpose: '团队日常开发', admission: '手动批准' })
  })

  it('moves read notices into the read section', async () => {
    let read = false
    vi.stubGlobal('fetch', vi.fn(async (url: string, init?: { method?: string }) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      if (url === '/api/notifications/read-all' && init?.method === 'POST') {
        read = true
        return json({ ok: true })
      }
      if (url === '/api/notifications') return json([
        { id: 1, kind: '审批', title: '任务 #61 需要审批', meta: '主环境', read, taskId: '#61' },
        { id: 2, kind: '完成', title: '任务 #42 已完成', meta: '主环境', read: true },
      ])
      if (url === '/api/projects') return json({ projects: [{ name: 'Foundry Core', environment: '主环境', archived: false }], stats: { running: 0, pending_decision: 0, pending_acceptance: 0, recent_failed: 0 }, tasks: [] })
      if (url === '/api/environments') return json(defaultEnvironments)
      return json({ ok: true })
    }))
    const wrapper = await app()
    await wrapper.get('[data-test="rail-notifications"]').trigger('click')
    expect(wrapper.findAll('[data-test="notice-pending"]')).toHaveLength(1)
    expect(wrapper.findAll('[data-test="notice-archived"]')).toHaveLength(1)
    expect(wrapper.get('[data-test="view-notifications"]').text()).toContain('最近 24 小时的完成、失败与准入通知会折叠在这里。')
    await wrapper.get('[data-test="read-all"]').trigger('click')
    await flushPromises()
    expect(wrapper.findAll('[data-test="notice-pending"]')).toHaveLength(0)
    expect(wrapper.findAll('[data-test="notice-archived"]')).toHaveLength(2)
    await wrapper.findAll('[data-test="notice-archived"] [data-test="notice-open"]')[0].trigger('click')
    expect(wrapper.find('[data-test="view-task"]').exists()).toBe(true)
  })

  it('shows an error and no fake data when runtime APIs are unavailable', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      return new Response('bad', { status: 500 })
    }))
    const wrapper = await app()
    expect(wrapper.find('[data-scene="app"]').exists()).toBe(true)
    expect(wrapper.get('[data-test="toast"]').text()).toContain('无法读取运行时数据')
    await wrapper.get('[data-test="rail-notifications"]').trigger('click')
    expect(wrapper.find('[data-test="view-notifications"]').exists()).toBe(true)
    await wrapper.get('[data-test="read-all"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).not.toContain('任务 #61 需要审批')
    await wrapper.get('[data-test="rail-more"]').trigger('click')
    await wrapper.get('[data-test="more-audit"]').trigger('click')
    expect(wrapper.text()).not.toContain('主环境配置 v12')
    expect(wrapper.text()).toContain('暂无审计记录')
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    await wrapper.get('[data-test="open-registry"]').trigger('click')
    expect(wrapper.text()).not.toContain('Amp')
    expect(wrapper.text()).toContain('暂无 Registry 元数据')
  })

  it('renders runtime data from API responses', async () => {
    const nodes = [{ name: 'devbox', status: '在线', agents: [{ name: 'Amp', status: '能用' }] }]
    const sessions = [{ id: 's1', title: 'API 会话', cwd: '/work', fd_node: 'devbox', fd_agent: 'amp', fd_status: '能用' }]
    const registry = [{ id: 'amp', name: 'API Amp', version: '1.0', description: 'd', repository: 'r', license: 'Apache-2.0', icon: 'A', distribution: 'binary', authMethods: ['none'] }]
    const notifications = [{ id: 1, kind: '系统', title: '节点 devbox 已接入', meta: 'fp', read: false }]
    const audit = [{ id: 1, object: 'devbox', action: '节点接入', source: 'node', result: '成功', at: 1 }]
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      if (url === '/api/nodes') return json(nodes)
      if (url === '/api/sessions') return json(sessions)
      if (url === '/api/registry') return json(registry)
      if (url === '/api/notifications') return json(notifications)
      if (url === '/api/notifications/read-all') return json({ ok: true })
      if (url === '/api/nodes/tokens') return json([{ id: 1, token: 'fdjoin_api', revoked: false, used: false }])
      if (url === '/api/audit') return json(audit)
      if (url === '/api/environments') return json(environments)
      return json({ ok: true })
    }))
    const environments = [{
      name: '运行环境',
      resources: [{ id: 1, name: 'staging-mysql', address: 'mysql://api', mcp: true, mode: '只读', fd_task_grants: '#61' }, { id: 2, name: 'api-db', address: 'mysql://api2', mcp: true, mode: '只读' }],
      config: { providers: [], skills: [], rules: [], context: [] },
      config_version: 1,
      sync_status: '待同步',
      synced_at: 0,
      next_resource_id: 2,
      nodes: [],
      agents: [],
    }]
    const wrapper = await app()
    expect(wrapper.text()).toContain('API 会话')
    expect(wrapper.text()).toContain('运行环境')
    expect(wrapper.text()).not.toContain('主环境')
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    expect(wrapper.text()).not.toContain('{ providers: []')
    expect(wrapper.text()).toContain('配置 v1 · 待同步')
    const envCard = wrapper.get('[data-test="view-environments"] .env-card')
    await envCard.trigger('contextmenu', { clientX: 120, clientY: 260 })
    expect(wrapper.get('[data-test="rail-context-menu"]').text()).toContain('生成准入令牌')
    await wrapper.get('[data-test="new-environment"]').trigger('click')
    await wrapper.get('[data-test="form-name"]').setValue('新建运行环境')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('已创建环境：新建运行环境')
    await wrapper.get('[data-test="rail-notifications"]').trigger('click')
    expect(wrapper.text()).toContain('节点 devbox 已接入')
    await wrapper.get('[data-test="notice-open"]').trigger('click')
    expect(wrapper.find('[data-test="view-task"]').exists()).toBe(true)
    await wrapper.get('[data-test="rail-notifications"]').trigger('click')
    await wrapper.get('[data-test="read-all"]').trigger('click')
    await flushPromises()
    await wrapper.get('[data-test="rail-more"]').trigger('click')
    await wrapper.get('[data-test="more-audit"]').trigger('click')
    expect(wrapper.text()).toContain('节点接入')
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    expect(wrapper.text()).toContain('api-db')
    await wrapper.findAll('button').find((button) => button.text().includes('从其他环境复制配置'))?.trigger('click')
    await wrapper.get('[data-test="copy-source"]').setValue('运行环境')
    await wrapper.get('[data-test="action-cancel"]').trigger('click')
    await wrapper.get('[data-test="new-resource"]').trigger('click')
    await wrapper.get('[data-test="resource-name"]').setValue('runtime-resource')
    await wrapper.get('[data-test="resource-address"]').setValue('mysql://runtime')
    await wrapper.get('[data-test="resource-mcp"]').setValue(false)
    await wrapper.get('[data-test="resource-mode"]').setValue('可写')
    await wrapper.get('[data-test="resource-kind"]').setValue('SSH')
    await wrapper.get('[data-test="resource-sensitive"]').setValue(true)
    await wrapper.get('[data-test="resource-grants"]').setValue('#42')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    await wrapper.get('[data-test="revoke-token"]').trigger('click')
    await flushPromises()
    await wrapper.findAll('[data-test="add-config"]')[0].trigger('click')
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    const configCopyButton = wrapper.findAll('button').find((button) => button.text().includes('从其他环境复制配置'))
    await configCopyButton?.trigger('click')
    await flushPromises()
    await wrapper.get('[data-test="open-registry"]').trigger('click')
    expect(wrapper.text()).toContain('API Amp')
    await wrapper.get('[data-test="registry-scan"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('Registry 重新扫描已触发')
    await wrapper.get('[data-test="registry-bin-open"]').trigger('click')
    await wrapper.get('[data-test="form-name"]').setValue('/usr/local/bin/amp')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('已登记 bin：/usr/local/bin/amp')

    await wrapper.get('[data-test="add-session"]').trigger('click')
    await wrapper.get('[data-test="form-name"]').setValue('API 新会话')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('已提交：API 新会话')

    await wrapper.get('[data-test="rail-sessions"]').trigger('click')
    const apiSessionRow = wrapper.findAll('[data-test="view-sessions"] tbody tr').find((row) => row.text().includes('API 会话'))
    expect(apiSessionRow).toBeDefined()
    await apiSessionRow?.get('[data-test="session-continue"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('已恢复会话：API 会话')

    const railResource = wrapper.findAll('[data-test="rail-resource"]').find((node) => node.text().includes('staging-mysql'))
    expect(railResource).toBeDefined()
    await railResource?.trigger('contextmenu', { clientX: 104, clientY: 214 })
    await wrapper.get('[data-test="rail-menu-grant-resource"]').trigger('click')
    expect(wrapper.get('[data-test="action-dialog"]').text()).toContain('登记任务授权')
    await wrapper.get('[data-test="action-grant-task"]').setValue('#61')
    await wrapper.get('[data-test="action-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('已登记任务授权：staging-mysql')
  })
})

describe('api projection resilience', () => {
  it('reports an error when a runtime response is not JSON', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      if (url === '/api/nodes') return new Response('bad', { status: 200, headers: { 'content-type': 'text/plain' } })
      return json({ ok: true })
    }))
    const wrapper = await app()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('无法读取运行时数据')
    await wrapper.get('[data-test="rail-notifications"]').trigger('click')
    expect(wrapper.text()).not.toContain('任务 #61 需要审批')
  })

  it('reports an error when a runtime request throws', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      if (url === '/api/nodes') throw new Error('offline')
      return json({ ok: true })
    }))
    const wrapper = await app()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('无法读取运行时数据')
    await wrapper.get('[data-test="rail-notifications"]').trigger('click')
    expect(wrapper.text()).not.toContain('任务 #61 需要审批')
  })
})

describe('environment action error paths', () => {
  it('reports failed API writes and keeps the current view', async () => {
    const duplicate = new Response(JSON.stringify({ error: 'environment already exists' }), { status: 400, headers: { 'content-type': 'application/json' } })
    vi.stubGlobal('fetch', vi.fn(async (url: string, init?: { method?: string }) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      if (url === '/api/environments' && init?.method === 'POST') return duplicate.clone()
      if (url === '/api/environments') return json(defaultEnvironments)
      if (url === '/api/nodes/tokens' && !init?.method) return json([])
      if (url.endsWith('/resources')) return new Response(JSON.stringify({ error: 'resource write failed' }), { status: 500, headers: { 'content-type': 'application/json' } })
      if (url.endsWith('/sync') || url.endsWith('/copy') || url.endsWith('/copy-config') || url.includes('/tokens')) {
        return new Response('bad', { status: 500 })
      }
      return json({ ok: true })
    }))
    const wrapper = await app()
    await wrapper.get('[data-test="rail-environments"]').trigger('click')

    await wrapper.get('[data-test="new-environment"]').trigger('click')
    await wrapper.get('[data-test="form-name"]').setValue('bad-env')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('操作失败：environment already exists')

    await wrapper.get('[data-test="new-resource"]').trigger('click')
    await wrapper.get('[data-test="resource-name"]').setValue('bad-resource')
    await wrapper.get('[data-test="resource-address"]').setValue('mysql://bad')
    await wrapper.get('[data-test="resource-mcp"]').setValue(true)
    await wrapper.get('[data-test="resource-mode"]').setValue('只读')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('操作失败：resource write failed')

    await wrapper.get('[data-test="copy-environment"]').trigger('click')
    await wrapper.get('[data-test="copy-name"]').setValue('')
    await wrapper.get('[data-test="action-submit"]').trigger('click')
    expect(wrapper.text()).toContain('请输入新环境名称')
    await wrapper.get('[data-test="copy-name"]').setValue('copy-env')
    await wrapper.get('[data-test="action-submit"]').trigger('click')
    await flushPromises()

    await wrapper.get('[data-test="sync-config"]').trigger('click')
    await flushPromises()
    // Successful token init/revoke and config copy paths are covered by the
    // runtime-data test, where the generic OK response is accepted.
    const configButtons = wrapper.findAll('.config-card button')
    for (const button of configButtons) await button.trigger('click')
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    const configCardButton = wrapper.findAll('[data-test="view-environments"] button').find((button) => button.text().includes('从其他环境复制配置'))
    await configCardButton?.trigger('click')
    await flushPromises()
    await wrapper.get('[data-test="add-config"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-scene="app"]').exists()).toBe(true)
  })

  it('exercises successful token and config write paths', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string, init?: { method?: string }) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      if (url === '/api/nodes/tokens' && !init?.method) return json([{ id: 1, token: 'fdjoin_write', revoked: false, used: false }])
      if (url === '/api/nodes/tokens' && init?.method === 'POST') return json({ id: 2, token: 'fdjoin_fresh', revoked: false, used: false })
      if (url.includes('/tokens/revoke')) return json({ ok: true })
      if (url.includes('/copy-config')) return json({ ok: true })
      if (url === '/api/environments') return json(defaultEnvironments)
      return json({ ok: true })
    }))
    const writeText = vi.fn(async () => {})
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true })
    const wrapper = await app()
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    await wrapper.get('[data-test="init-token"]').trigger('click')
    await flushPromises()
    const prompt = wrapper.get('[data-test="admission-prompt"]').text()
    expect(prompt).toContain('FDJOIN_TOKEN=fdjoin_fresh')
    expect(prompt).toContain('FDHUB_URL=')
    expect(prompt).toContain('FDNODE_DATA_DIR=data/node ./fdnode')
    expect(prompt).toContain('cargo build -p fdnode --release')
    await wrapper.get('[data-test="copy-admission-prompt"]').trigger('click')
    await flushPromises()
    expect(writeText).toHaveBeenCalledWith(prompt)
    expect(wrapper.text()).toContain('已复制接入提示词')
    await wrapper.get('[data-test="revoke-token"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('令牌已撤销')
    const configCopyButton = wrapper.findAll('button').find((button) => button.text().includes('从其他环境复制配置'))
    expect(configCopyButton).toBeDefined()
    await configCopyButton?.trigger('click')
    await wrapper.get('[data-test="action-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('已复制配置')

    const configButtons = wrapper.findAll('.config-card button')
    for (const button of configButtons) await button.trigger('click')
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    await wrapper.findAll('[data-test="view-environments"] .panel button')[1].trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-scene="app"]').exists()).toBe(true)
  })

  it('creates a session and jumps to the workspace', async () => {
    const wrapper = await app()
    await wrapper.get('[data-test="rail-sessions"]').trigger('click')
    await wrapper.get('[data-test="new-session"]').trigger('click')
    await wrapper.get('[data-test="form-name"]').setValue('并对话会话')
    await wrapper.get('[data-test="form-submit-open"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-test="view-workspace"]').exists()).toBe(true)
    expect(wrapper.text()).toContain('已提交：并对话会话')
  })

  it('reports a failed clipboard write for the admission prompt', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string, init?: { method?: string }) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      if (url === '/api/nodes/tokens' && !init?.method) return json([])
      if (url === '/api/nodes/tokens' && init?.method === 'POST') return json({ id: 2, token: 'fdjoin_fresh', revoked: false, used: false })
      if (url === '/api/environments') return json(defaultEnvironments)
      return json({ ok: true })
    }))
    Object.defineProperty(navigator, 'clipboard', { value: { writeText: vi.fn(async () => { throw new Error('denied') }) }, configurable: true })
    const wrapper = await app()
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    await wrapper.get('[data-test="init-token"]').trigger('click')
    await flushPromises()
    await wrapper.get('[data-test="copy-admission-prompt"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('复制失败')
  })
})

describe('environment online state', () => {
  it('derives environment dots and offline labels from node state', async () => {
    const wrapper = await app()
    const rail = wrapper.findAll('[data-test="rail-environment"]')
    expect(rail.map((node) => node.find('.dot').classes())).toEqual([['dot', 'on'], ['dot', 'off'], ['dot', 'off']])
    expect(rail[1].text()).toContain('离线')
    expect(rail[0].text()).toContain('2 资源')
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    const cards = wrapper.findAll('[data-test="env-card"]')
    expect(cards.map((card) => card.find('.dot').classes())).toEqual([['dot', 'on'], ['dot', 'off'], ['dot', 'off']])
  })

  it('marks an environment offline when its node is offline', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      if (url === '/api/nodes') return json([{ name: 'devbox', status: '离线', agents: [] }])
      if (url === '/api/environments') return json(defaultEnvironments)
      return json({ ok: true })
    }))
    const wrapper = await app()
    expect(wrapper.findAll('[data-test="rail-environment"]')[0].find('.dot').classes()).toContain('off')
  })

  it('shows the reported reason why an agent is unavailable', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      if (url === '/api/nodes') return json([{ name: 'devbox', status: '在线', agents: [{ id: 'amp', name: 'Amp', status: '起不来', fd_reason: 'initialize 超时' }] }])
      if (url === '/api/environments') return json(defaultEnvironments)
      return json({ ok: true })
    }))
    const wrapper = await app()
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    const page = wrapper.get('[data-test="view-environments"]')
    expect(page.text()).toContain('initialize 超时')
    expect(page.findAll('[data-test="agent-reason"]').map((cell) => cell.text())).toEqual(['initialize 超时'])
  })
})
