import { flushPromises } from '@vue/test-utils'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { app, contextMenuAt, json, projectOverview, projectStats, registryFixture } from './helpers'



const fetchMock = vi.fn(async (url: string, init?: { method?: string }) => {
  if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
  if (url === '/api/nodes') return json([{ name: 'devbox', status: '在线', environment: '主环境', agents: [{ name: 'Amp', status: '能用' }] }])
  if (url === '/api/sessions') return json(sessionRows)
  if (url === '/api/nodes/tokens' && !init?.method) return json([{ id: 1, token: 'fdjoin_default', environment: '主环境', revoked: false, used: false }])
  if (url === '/api/projects' && init?.method === 'POST') return json({ name: '新项目', environment: '主环境', archived: false })
  if (url === '/api/projects') return json(projectOverview())
  if (url.startsWith('/api/projects/')) return json([])
  if (url === '/api/environments') return json(defaultEnvironments)
  if (url === '/api/registry') return json(registryFixture())
  if (url.endsWith('/resources') && init?.method === 'POST') return json({ id: 9, name: 'pane mysql', address: 'mysql://db', mcp: false, mode: '只读' })
  return json([])
})

const defaultSessions = [
  { id: 's1', title: 'API 会话', cwd: '/work', fd_node: 'devbox', fd_agent: 'amp', fd_updated_at: 1766500000 },
  { id: 's2', title: '迁移会话', cwd: '/repo', fd_node: 'devbox', fd_agent: 'goose', fd_updated_at: 1766500000 },
]
let sessionRows = defaultSessions

beforeEach(() => {
  vi.restoreAllMocks()
  sessionRows = defaultSessions
  fetchMock.mockClear()
  vi.stubGlobal('fetch', fetchMock)
})

const defaultEnvironments = [
  {
    name: '主环境',
    resources: [{ id: 1, name: 'devbox shell', address: 'devbox', mcp: false, mode: '只读', fd_kind: 'SSH' }, { id: 2, name: 'staging-mysql', address: 'mysql://db', mcp: true, mode: '只读', fd_kind: 'SQL', fd_sensitive: true, fd_task_grants: '#61' }],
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
    resources: [{ id: 1, name: 'nas-s3', address: 's3://nas', mcp: true, mode: '只读' }, { id: 2, name: 'build-runner', address: 'build-runner', mcp: false, mode: '只读' }],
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
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))
    await flushPromises()
    expect(wrapper.find('[data-test="command-dialog"]').exists()).toBe(false)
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
    // The selected environment decides the node: one without a node says so.
    await wrapper.get('[data-test="form-environment"]').setValue('家庭实验室')
    await wrapper.get('[data-test="form-agent"]').setValue('goose')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('环境 家庭实验室 还没有接入节点')
    await wrapper.get('[data-test="form-environment"]').setValue('主环境')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('已提交：新 Agent 会话 · 主环境')
    // The command goes to the selected environment's node, not the first one.
    const created = fetchMock.mock.calls.find(
      (call) => call[0] === '/api/sessions' && call[1]?.method === 'POST',
    )
    expect(created?.[1]?.body).toContain('"node_name":"devbox"')
    // The form starts nothing itself; the session appears once it is opened.
    await wrapper.get('[data-test="rail-sessions"]').trigger('click')
    await wrapper.get('[data-test="session-continue"]').trigger('click')
    await wrapper.get('[data-test="toggle-context"]').trigger('click')
    expect(wrapper.text()).toContain('会话 API 会话')
    await wrapper.get('[data-test="new-pane"]').trigger('click')
    expect(wrapper.findAll('[data-test="close-pane"]')).toHaveLength(2)
    // A new pane starts empty; it does not copy the tab that was active.
    expect(wrapper.findAll('.ws-panes .pane')[1].findAll('[data-test="pane-tab"]')).toHaveLength(0)
    await wrapper.findAll('[data-test="close-pane"]')[0].trigger('click')
    expect(wrapper.findAll('[data-test="close-pane"]')).toHaveLength(0)
    await wrapper.get('[data-test="rail-session"]').trigger('click')
    const paneTabs = wrapper.findAll('[data-test="pane-tab"]')
    await paneTabs[0].trigger('click')
    // Resources open their pane from the rail.
    await wrapper.findAll('[data-test="rail-resource"]')[0].trigger('click')
    expect(wrapper.text()).toContain('devbox shell')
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
    const splitTabs = wrapper.findAll('.ws-panes .pane')[1].findAll('[data-test="pane-tab"]')
    expect(splitTabs).toHaveLength(1)
    expect(splitTabs[0].text()).toContain('API 会话')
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
    const panesAfterMenu = wrapper.findAll('.ws-panes .pane')
    expect(panesAfterMenu.length).toBeGreaterThanOrEqual(2)
    const menuSplitTabs = panesAfterMenu[panesAfterMenu.length - 1].findAll('[data-test="pane-tab"]')
    expect(menuSplitTabs).toHaveLength(1)
    expect(menuSplitTabs[0].text()).toContain('API 会话')
  })

  it('positions the rail menu at the click and opens environment creation', async () => {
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
  })

  it('applies environment menu actions', async () => {
    const wrapper = await app()
    const env = wrapper.get('[data-test="rail-environment"]')
    await env.trigger('click')
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)
    await env.trigger('contextmenu', { clientX: 96, clientY: 186 })
    expect(wrapper.get('[data-test="rail-context-menu"]').text()).toContain('生成准入令牌')
    await wrapper.get('[data-test="rail-menu-sync-config"]').trigger('click')
    await flushPromises()
    await env.trigger('contextmenu', { clientX: 96, clientY: 186 })
    await wrapper.get('[data-test="rail-menu-init-token"]').trigger('click')
    await flushPromises()
  })

  it('applies resource menu actions', async () => {
    const wrapper = await app()
    const resource = wrapper.get('[data-test="rail-resource"]')
    await resource.trigger('click')
    expect(wrapper.find('[data-test="view-workspace"]').exists()).toBe(true)
    await resource.trigger('contextmenu', contextMenuAt)
    expect(wrapper.get('[data-test="rail-context-menu"]').text()).toContain('切换作为 MCP')
    await wrapper.get('[data-test="rail-menu-clone-resource"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('已克隆：devbox shell 副本')

    await resource.trigger('contextmenu', contextMenuAt)
    await wrapper.get('[data-test="rail-menu-toggle-mcp"]').trigger('click')
    await flushPromises()
    await resource.trigger('contextmenu', contextMenuAt)
    await wrapper.get('[data-test="rail-menu-toggle-mode"]').trigger('click')
    await flushPromises()
    await resource.trigger('contextmenu', contextMenuAt)
    await wrapper.get('[data-test="rail-menu-open-resource"]').trigger('click')
    expect(wrapper.find('[data-test="view-workspace"]').exists()).toBe(true)
    await resource.trigger('contextmenu', contextMenuAt)
    await wrapper.get('[data-test="rail-menu-view-grants"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="action-dialog"]').text()).toContain('授权任务')
    await wrapper.get('[data-test="action-cancel"]').trigger('click')
    await resource.trigger('contextmenu', contextMenuAt)
    await wrapper.get('[data-test="rail-menu-remove-resource"]').trigger('click')
    expect(wrapper.get('[data-test="action-dialog"]').text()).toContain('从')
    await wrapper.get('[data-test="action-cancel"]').trigger('click')
  })

  it('applies project menu actions', async () => {
    const wrapper = await app()
    await wrapper.get('[data-test="rail-project-root"]').trigger('contextmenu', { clientX: 72, clientY: 260 })
    expect(wrapper.get('[data-test="rail-context-menu"]').text()).toContain('打开项目看板')
    const project = wrapper.get('[data-test="rail-project"]')
    await wrapper.get('[data-test="rail-menu-open-projects"]').trigger('click')
    expect(wrapper.find('[data-test="view-projects"]').exists()).toBe(true)
    await project.trigger('contextmenu', { clientX: 80, clientY: 286 })
    await wrapper.get('[data-test="rail-menu-open-project"]').trigger('click')
    expect(wrapper.find('[data-test="view-projects"]').exists()).toBe(true)
    await wrapper.get('[data-test="rail-projects"]').trigger('click')
    await wrapper.get('[data-test="rail-project"]').trigger('click')
    expect(wrapper.find('[data-test="project-detail"]').exists()).toBe(true)
    await project.trigger('contextmenu', { clientX: 80, clientY: 286 })
    await wrapper.get('[data-test="rail-menu-rename-project"]').trigger('click')
    expect(wrapper.get('[data-test="action-dialog"]').text()).toContain('重命名项目')
    await wrapper.get('[data-test="action-cancel"]').trigger('click')
    await project.trigger('contextmenu', { clientX: 80, clientY: 286 })
    expect(wrapper.get('[data-test="rail-context-menu"]').text()).toContain('归档')
    await wrapper.get('[data-test="rail-menu-archive-project"]').trigger('click')
    expect(wrapper.find('[data-test="archive-confirm"]').exists()).toBe(true)
    await wrapper.findAll('[data-test="archive-confirm"] button')[0].trigger('click')
  })

  it('applies session menu actions and opens commands from the blank rail', async () => {
    const wrapper = await app()
    await wrapper.get('[data-test="rail-session-root"]').trigger('contextmenu', { clientX: 64, clientY: 330 })
    await wrapper.get('[data-test="rail-menu-open-workspace"]').trigger('click')
    expect(wrapper.find('[data-test="view-workspace"]').exists()).toBe(true)
    await wrapper.get('[data-test="rail-session-root"]').trigger('contextmenu', { clientX: 64, clientY: 330 })
    await wrapper.get('[data-test="rail-menu-new-session"]').trigger('click')
    expect(wrapper.find('[data-test="form-dialog"]').exists()).toBe(true)
    await wrapper.get('[data-test="form-cancel"]').trigger('click')

    await wrapper.get('[data-test="rail-project-root"]').trigger('contextmenu', { clientX: 72, clientY: 260 })
    expect(wrapper.get('[data-test="rail-context-menu"]').text()).toContain('打开项目看板')
    await wrapper.get('[data-test="rail-project"]').trigger('contextmenu', { clientX: 80, clientY: 286 })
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
    // "Open in new pane" splits the workspace and puts only the chosen session in the new pane.
    await wrapper.get('[data-test="rail-sessions"]').trigger('click')
    await wrapper.get('[data-test="session-new-pane"]').trigger('click')
    const paneTabs = wrapper.findAll('.ws-panes .pane')[1].findAll('[data-test="pane-tab"]')
    expect(paneTabs).toHaveLength(1)
    await paneTabs[0].trigger('contextmenu')
    expect(wrapper.find('[data-test="pane-tab-context-menu"]').exists()).toBe(true)
    await wrapper.get('[data-test="pane-menu-close-right"]').trigger('click')
    expect(wrapper.findAll('[data-test="pane-tab-context-menu"]')).toHaveLength(0)
    await wrapper.findAll('[data-test="rail-resource"]')[1].trigger('click')
    const activePane = wrapper.findAll('.ws-panes .pane')[1]
    await activePane.findAll('[data-test="pane-tab"]')[0].trigger('contextmenu')
    await wrapper.get('[data-test="pane-menu-close-others"]').trigger('click')
    expect(activePane.findAll('[data-test="pane-tab"]')).toHaveLength(1)
    const writeText = vi.fn(async () => {})
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true })
    const copiedTab = activePane.findAll('[data-test="pane-tab"]')[0]
    const copiedTitle = copiedTab.text()
    await copiedTab.trigger('contextmenu')
    await wrapper.get('[data-test="pane-menu-copy-title"]').trigger('click')
    await flushPromises()
    expect(writeText).toHaveBeenCalledWith(copiedTitle)
    expect(wrapper.text()).toContain('已复制标题')
    await activePane.findAll('[data-test="pane-tab"]')[0].trigger('contextmenu')
    // "New connection" opens the resource form in this pane's environment and
    // lands the created resource as that pane's next tab.
    await wrapper.get('[data-test="pane-menu-new-connection"]').trigger('click')
    expect(wrapper.get('[data-test="form-dialog"]').text()).toContain('新建资源')
    await wrapper.get('[data-test="resource-name"]').setValue('pane mysql')
    await wrapper.get('[data-test="resource-address"]').setValue('mysql://db')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    const created = fetchMock.mock.calls.find(([url, init]) => String(url).endsWith('/resources') && init?.method === 'POST')
    expect(created?.[0]).toBe(`/api/environments/${encodeURIComponent('主环境')}/resources`)
    const titles = activePane.findAll('[data-test="pane-tab"]').map((tab) => tab.text())
    expect(titles).toEqual([expect.any(String), 'pane mysql'])
  })

  it('states the read-only SQL guard without faking execution', async () => {
    const wrapper = await app()
    await wrapper.findAll('[data-test="rail-resource"]')[1].trigger('click')
    expect(wrapper.find('[data-test="sql-pane"]').exists()).toBe(true)
    expect(wrapper.findAll('[data-test="sql-saved-query"]')).toHaveLength(3)
    const editor = () => (wrapper.get('[data-test="sql-editor"]').element as HTMLTextAreaElement).value
    await wrapper.get('[data-test="sql-editor"]').setValue('select id from tasks;')
    // Picking a saved query loads it into the editor instead of only styling the row.
    await wrapper.findAll('[data-test="sql-saved-query"]')[1].trigger('click')
    // The template must match the Hub schema: project_tasks and its Chinese words.
    expect(editor()).toContain('from project_tasks')
    expect(editor()).toContain("where status = '失败'")
    expect(wrapper.get('[data-test="sql-saved-query"]').classes()).not.toContain('on')
    await wrapper.get('[data-test="sql-run"]').trigger('click')
    expect(wrapper.text()).toContain('只读查询：仅允许 SELECT / SHOW / EXPLAIN；DELETE / UPDATE / DROP 等多语句与写操作被拒绝')
    expect(wrapper.text()).not.toContain('只读查询已执行')
    expect(wrapper.get('[data-test="sql-pane"] table').text()).toContain('运行只读查询后在此显示结果')
    await wrapper.get('[data-test="sql-editor"]').setValue('   ')
    await wrapper.get('[data-test="sql-run"]').trigger('click')
    expect(wrapper.text()).toContain('没有可运行的查询')
    await wrapper.get('[data-test="sql-save"]').trigger('click')
    // No persistence API exists, so saving must not claim the query was stored.
    expect(wrapper.text()).toContain('保存接口尚未接入')
    expect(wrapper.text()).not.toContain('已保存到当前 SQL 资源')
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
      await session.trigger('touchmove')
      vi.advanceTimersByTime(500)
      expect(wrapper.find('[data-test="session-context-menu"]').exists()).toBe(false)
      await session.trigger('touchstart')
      vi.advanceTimersByTime(500)
      await flushPromises()
      expect(wrapper.find('[data-test="session-context-menu"]').exists()).toBe(true)
      const closeOverlays = async (): Promise<void> => {
        window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))
        await flushPromises()
      }
      await closeOverlays()
      expect(wrapper.find('[data-test="session-context-menu"]').exists()).toBe(false)
      await wrapper.get('[data-test="rail-session-menu"]').trigger('contextmenu')
      expect(wrapper.find('[data-test="session-context-menu"]').exists()).toBe(true)
      await closeOverlays()
      await session.trigger('contextmenu')
      expect(wrapper.find('[data-test="session-context-menu"]').exists()).toBe(true)
      await closeOverlays()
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
      await wrapper.findAll('[data-test="rail-resource"]')[1].trigger('click')
      await paneTab.trigger('touchstart')
      vi.advanceTimersByTime(500)
      await flushPromises()
      expect(wrapper.find('[data-test="pane-tab-context-menu"]').exists()).toBe(true)
      await wrapper.get('[data-test="pane-menu-close-current"]').trigger('click')
      expect(wrapper.find('[data-test="pane-tab-context-menu"]').exists()).toBe(false)
      await closeOverlays()
      expect(wrapper.find('[data-test="pane-tab-context-menu"]').exists()).toBe(false)
      await wrapper.get('[data-test="pane-tab-menu"]').trigger('contextmenu')
      expect(wrapper.find('[data-test="pane-tab-context-menu"]').exists()).toBe(true)
      await closeOverlays()
      await paneTab.trigger('contextmenu')
      expect(wrapper.find('[data-test="pane-tab-context-menu"]').exists()).toBe(true)
      await closeOverlays()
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
    expect(wrapper.text()).toContain('旧令牌已失效')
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
    // The table of contents only navigates: it must not create tokens or sync.
    const scrollIntoView = vi.spyOn(Element.prototype, 'scrollIntoView')
    await byText('去接入节点')!.trigger('click')
    await flushPromises()
    expect(scrollIntoView.mock.contexts.at(-1)).toBe(wrapper.get('[data-test="nodes-section"]').element)
    expect(wrapper.get('[data-test="toast"]').text()).not.toContain('已生成新令牌')
    await byText('去登记资源')!.trigger('click')
    expect(scrollIntoView.mock.contexts.at(-1)).toBe(wrapper.get('[data-test="resources-section"]').element)
    expect(wrapper.find('[data-test="form-dialog"]').exists()).toBe(false)
    await byText('去同步配置')!.trigger('click')
    await flushPromises()
    expect(scrollIntoView.mock.contexts.at(-1)).toBe(wrapper.get('[data-test="config-section"]').element)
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
    await wrapper.get('[data-test="settings-admission"]').trigger('click')
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)
    await wrapper.get('[data-test="rail-brand"]').trigger('click')
  })

  it('opens only the session whose title mentions the task id as a token', async () => {
    sessionRows = [
      { id: 's421', title: '讨论 #421', cwd: '/w', fd_node: 'devbox', fd_agent: 'amp', fd_updated_at: 1766500000 },
      { id: 's42', title: '处理 #42 的问题', cwd: '/w', fd_node: 'devbox', fd_agent: 'amp', fd_updated_at: 1766500000 },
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
      if (url === '/api/projects') return json({ projects: [{ name: 'Foundry Core', environment: '主环境', archived: false }], stats: projectStats(), tasks: [{ id: '#61', title: '使用 staging-mysql', status: '待办', meta: '敏感资源授权', why: '等待审批' }] })
      if (url === '/api/environments') return json(defaultEnvironments)
  if (url === '/api/registry') return json(registryFixture())
      return json([])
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
    // The notice outlived its task: say so instead of inventing a status.
    expect(wrapper.get('[data-test="toast"]').text()).toContain('任务 #99 不存在或已删除')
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
      if (url === '/api/projects') return json({ projects: [], stats: projectStats(), tasks: [] })
      if (url === '/api/environments') return json([])
      return json([])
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
        return json([])
      }
      if (url === '/api/notifications') return json([
        { id: 1, kind: '审批', title: '任务 #61 需要审批', meta: '主环境', read, taskId: '#61' },
        { id: 2, kind: '完成', title: '任务 #42 已完成', meta: '主环境', read: true, taskId: '#42' },
      ])
      if (url === '/api/projects') return json({ projects: [{ name: 'Foundry Core', environment: '主环境', archived: false }], stats: projectStats(), tasks: [] })
      if (url === '/api/environments') return json(defaultEnvironments)
  if (url === '/api/registry') return json(registryFixture())
      return json([])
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
    // The fixture has no tasks, so the notice's task is gone.
    expect(wrapper.find('[data-test="view-task"]').exists()).toBe(false)
    expect(wrapper.get('[data-test="toast"]').text()).toContain('不存在或已删除')
  })

  it('rejects a 200 response whose payload has the wrong shape', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      // A present but malformed field must error like a null payload instead
      // of silently becoming an empty list.
      if (url === '/api/sessions') return json({ sessions: 'oops' })
      if (url === '/api/projects') return json({ projects: [], stats: 'oops', tasks: [] })
      return json([])
    }))
    const wrapper = await app()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('格式不正确')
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

  function stubRuntimeApi(): void {
    const nodes = [{ name: 'devbox', status: '在线', environment: '运行环境', agents: [{ name: 'Amp', status: '能用' }] }]
    const sessions = [{ id: 's1', title: 'API 会话', cwd: '/work', fd_node: 'devbox', fd_agent: 'amp', fd_updated_at: 1766500000 }]
    const registry = [{ id: 'amp', name: 'API Amp', version: '1.0', description: 'd', repository: 'r', license: 'Apache-2.0', icon: 'A', distribution: 'binary', authMethods: ['none'] }]
    const notifications = [{ id: 1, kind: '系统', title: '节点 devbox 已接入', meta: 'fp', read: false }]
    const audit = [{ id: 1, object: 'devbox', action: '节点接入', source: 'node', result: '成功', at: 1 }]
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
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      if (url === '/api/nodes') return json(nodes)
      if (url === '/api/sessions') return json(sessions)
      if (url === '/api/registry') return json(registry)
      if (url === '/api/notifications') return json(notifications)
      if (url === '/api/notifications/read-all') return json([])
      if (url === '/api/nodes/tokens') return json([{ id: 1, token: 'fdjoin_api', environment: '运行环境', revoked: false, used: false }])
      if (url === '/api/audit') return json(audit)
      if (url === '/api/environments') return json(environments)
      return json([])
    }))
  }

  it('projects API environments and sessions into the shell', async () => {
    stubRuntimeApi()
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
  })

  it('shows notifications and audit records from the API', async () => {
    stubRuntimeApi()
    const wrapper = await app()
    await wrapper.get('[data-test="rail-notifications"]').trigger('click')
    expect(wrapper.text()).toContain('节点 devbox 已接入')
    // A system notice carries no task, so it offers no task button.
    expect(wrapper.find('[data-test="notice-open"]').exists()).toBe(false)
    await wrapper.get('[data-test="rail-notifications"]').trigger('click')
    await wrapper.get('[data-test="read-all"]').trigger('click')
    await flushPromises()
    await wrapper.get('[data-test="rail-more"]').trigger('click')
    await wrapper.get('[data-test="more-audit"]').trigger('click')
    expect(wrapper.text()).toContain('节点接入')
  })

  it('writes resources, tokens, config and registry entries through the API', async () => {
    stubRuntimeApi()
    const wrapper = await app()
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    expect(wrapper.text()).toContain('api-db')
    const copyConfigButton = wrapper.findAll('button').find((button) => button.text().includes('从其他环境复制配置'))
    if (!copyConfigButton) throw new Error('config copy button is missing')
    await copyConfigButton.trigger('click')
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
    if (!configCopyButton) throw new Error('config copy button is missing')
    await configCopyButton.trigger('click')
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
  })

  it('creates and resumes sessions and grants a resource task', async () => {
    stubRuntimeApi()
    const wrapper = await app()
    await wrapper.get('[data-test="add-session"]').trigger('click')
    await wrapper.get('[data-test="form-name"]').setValue('API 新会话')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('已提交：API 新会话')

    await wrapper.get('[data-test="rail-sessions"]').trigger('click')
    const apiSessionRow = wrapper.findAll('[data-test="view-sessions"] tbody tr').find((row) => row.text().includes('API 会话'))
    if (!apiSessionRow) throw new Error('API session row is missing')
    await apiSessionRow.get('[data-test="session-continue"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('已恢复会话：API 会话')

    const railResource = wrapper.findAll('[data-test="rail-resource"]').find((node) => node.text().includes('staging-mysql'))
    if (!railResource) throw new Error('staging-mysql rail resource is missing')
    await railResource.trigger('contextmenu', contextMenuAt)
    await wrapper.get('[data-test="rail-menu-grant-resource"]').trigger('click')
    expect(wrapper.get('[data-test="action-dialog"]').text()).toContain('登记任务授权')
    await wrapper.get('[data-test="action-grant-task"]').setValue('#61')
    await wrapper.get('[data-test="action-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('已登记任务授权：staging-mysql')
  })

  it('reports an error when a runtime response is not JSON', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      if (url === '/api/nodes') return new Response('bad', { status: 200, headers: { 'content-type': 'text/plain' } })
      return json([])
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
      return json([])
    }))
    const wrapper = await app()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('无法读取运行时数据')
    await wrapper.get('[data-test="rail-notifications"]').trigger('click')
    expect(wrapper.text()).not.toContain('任务 #61 需要审批')
  })
})

describe('environment action error paths', () => {
  it('reports each failed API write and keeps the current view', async () => {
    const failure = (error: string): Response => new Response(JSON.stringify({ error }), { status: 500, headers: { 'content-type': 'application/json' } })
    vi.stubGlobal('fetch', vi.fn(async (url: string, init?: { method?: string }) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      if (url === '/api/environments' && init?.method === 'POST') return failure('environment already exists')
      if (url === '/api/environments') return json(defaultEnvironments)
  if (url === '/api/registry') return json(registryFixture())
      if (url === '/api/nodes/tokens' && !init?.method) return json([])
      if (url.endsWith('/resources')) return failure('resource write failed')
      if (url.endsWith('/sync')) return failure('sync failed')
      if (url.endsWith('/copy-config')) return failure('copy-config failed')
      if (url.endsWith('/copy')) return failure('copy failed')
      if (url.endsWith('/agent-config')) return failure('config failed')
      if (url.includes('/tokens')) return failure('token failed')
      return json([])
    }))
    const wrapper = await app()
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    const expectToast = (text: string): void => {
      expect(wrapper.get('[data-test="toast"]').text()).toContain(text)
    }
    const expectStillOnEnvironments = (): void => {
      expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)
    }

    await wrapper.get('[data-test="new-environment"]').trigger('click')
    await wrapper.get('[data-test="form-name"]').setValue('bad-env')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expectToast('操作失败：environment already exists')
    await wrapper.get('[data-test="form-cancel"]').trigger('click')

    await wrapper.get('[data-test="new-resource"]').trigger('click')
    await wrapper.get('[data-test="resource-name"]').setValue('bad-resource')
    await wrapper.get('[data-test="resource-address"]').setValue('mysql://bad')
    await wrapper.get('[data-test="resource-mcp"]').setValue(true)
    await wrapper.get('[data-test="resource-mode"]').setValue('只读')
    await wrapper.get('[data-test="form-submit"]').trigger('click')
    await flushPromises()
    expectToast('操作失败：resource write failed')
    await wrapper.get('[data-test="form-cancel"]').trigger('click')

    await wrapper.get('[data-test="copy-environment"]').trigger('click')
    await wrapper.get('[data-test="copy-name"]').setValue('')
    await wrapper.get('[data-test="action-submit"]').trigger('click')
    expectToast('请输入新环境名称')
    await wrapper.get('[data-test="copy-name"]').setValue('copy-env')
    await wrapper.get('[data-test="action-submit"]').trigger('click')
    await flushPromises()
    expectToast('copy failed')
    expectStillOnEnvironments()
    await wrapper.get('[data-test="action-cancel"]').trigger('click')

    await wrapper.get('[data-test="sync-config"]').trigger('click')
    await flushPromises()
    expectToast('sync failed')
    expectStillOnEnvironments()

    const configCardButton = wrapper.findAll('[data-test="view-environments"] button').find((button) => button.text().includes('从其他环境复制配置'))
    if (!configCardButton) throw new Error('config copy button is missing')
    await configCardButton.trigger('click')
    await wrapper.get('[data-test="action-submit"]').trigger('click')
    await flushPromises()
    expectToast('copy-config failed')
    expectStillOnEnvironments()
    await wrapper.get('[data-test="action-cancel"]').trigger('click')

    await wrapper.get('[data-test="add-config"]').trigger('click')
    await flushPromises()
    expectToast('config failed')
    expectStillOnEnvironments()

    await wrapper.get('[data-test="init-token"]').trigger('click')
    await flushPromises()
    expectToast('token failed')
    expectStillOnEnvironments()
  })

})

describe('environment action success paths', () => {
  it('exercises successful token and config write paths', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string, init?: { method?: string }) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      if (url === '/api/nodes/tokens' && !init?.method) return json([{ id: 1, token: 'fdjoin_write', environment: '主环境', revoked: false, used: false }])
      if (url === '/api/nodes/tokens' && init?.method === 'POST') return json({ id: 2, token: 'fdjoin_fresh', environment: '主环境', revoked: false, used: false })
      if (url.includes('/tokens/revoke')) return json([])
      if (url.includes('/copy-config')) return json([])
      if (url === '/api/environments') return json(defaultEnvironments)
  if (url === '/api/registry') return json(registryFixture())
      return json([])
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
    if (!configCopyButton) throw new Error('config copy button is missing')
    await configCopyButton.trigger('click')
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
      if (url === '/api/nodes/tokens' && init?.method === 'POST') return json({ id: 2, token: 'fdjoin_fresh', environment: '主环境', revoked: false, used: false })
      if (url === '/api/environments') return json(defaultEnvironments)
  if (url === '/api/registry') return json(registryFixture())
      return json([])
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
      if (url === '/api/nodes') return json([{ name: 'devbox', status: '离线', environment: '主环境', agents: [] }])
      if (url === '/api/environments') return json(defaultEnvironments)
  if (url === '/api/registry') return json(registryFixture())
      return json([])
    }))
    const wrapper = await app()
    expect(wrapper.findAll('[data-test="rail-environment"]')[0].find('.dot').classes()).toContain('off')
  })

  it('shows the reported reason why an agent is unavailable', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      if (url === '/api/nodes') return json([{ name: 'devbox', status: '在线', environment: '主环境', agents: [{ id: 'amp', name: 'Amp', status: '起不来', fd_reason: 'initialize 超时' }] }])
      if (url === '/api/environments') return json(defaultEnvironments)
  if (url === '/api/registry') return json(registryFixture())
      return json([])
    }))
    const wrapper = await app()
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    const page = wrapper.get('[data-test="view-environments"]')
    expect(page.text()).toContain('initialize 超时')
    expect(page.findAll('[data-test="agent-reason"]').map((cell) => cell.text())).toEqual(['initialize 超时'])
  })
})
