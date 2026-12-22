<script setup lang="ts">
import { computed, onMounted, onUnmounted, reactive, ref, watch } from 'vue'
import {
  isSupportedView,
  pageRoutes,
  routeForCommand,
  shortcutKeys,
  validatePassword,
  type ViewName,
} from './model'

type AuthState = { needs_setup: boolean; authenticated: boolean }
type RequestOptions = { method?: string; headers?: Record<string, string>; body?: string }
type Resource = { id: number; name: string; address: string; mcp: boolean; mode: string; fd_sensitive?: boolean; fd_task_grants?: string; kind?: string }
type ConfigItem = { name: string; value: string; secret: boolean }
type AgentConfig = { providers: ConfigItem[]; skills: ConfigItem[]; rules: ConfigItem[]; context: ConfigItem[] }
type Environment = {
  name: string
  resources: Resource[]
  config: AgentConfig
  config_version: number
  sync_status: string
  synced_at: number
  next_resource_id: number
  nodes: string[]
  agents: string[]
  status?: string
  resourcesCount?: number
}
type Scene = 'auth' | 'setup-password' | 'guide' | 'app'
type AdmissionToken = { token: string; revoked: boolean; used: boolean }
type Project = { name: string; environment: string; archived: boolean }
type ProjectTask = { id: string; title: string; status: string; meta: string; why: string; fd_step?: string; fd_review?: string; fd_bugs?: string; fd_report?: string; fd_git_ref?: string; fd_events?: string }
type NoticeContext = { step: string; review: string; bugs: string; report: string; gitRef: string }
type Notice = { kind: string; title: string; meta: string; context: NoticeContext; taskId: string }
type ProjectOverview = {
  projects: Project[]
  stats: { running: number; pending_decision: number; pending_acceptance: number; recent_failed: number }
  tasks: ProjectTask[]
}
type AgentSession = { title: string; context: string; agent: string; updated: string; node: string; kind?: string }
type Pane = { id: number; tabs: AgentSession[]; active: number }

const scene = ref<Scene>('auth')
const authState = reactive<AuthState>({ needs_setup: false, authenticated: false })
const view = ref<ViewName>('workspace')
const password = ref('')
const confirm = ref('')
const setupStep = ref(0)
const message = ref('')
const sqlEditor = ref("select id, title, status\nfrom tasks\nwhere status in ('running', 'failed')\norder by updated_at desc limit 20;")
const activeSavedQuery = ref('在线任务状态')
const drawerOpen = ref(false)
const moreOpen = ref(false)
const shortcutsOpen = ref(false)
const renewOpen = ref(false)
const logoutConfirmOpen = ref(false)
const commandOpen = ref(false)
const commandText = ref('')
const renewPassword = ref('')
const contextExpanded = ref(false)
const runtimeLoaded = ref(false)
const runtimeNodes = ref<Array<{ name: string; status: string; agents: Array<{ name: string; status: string }> }>>([])
const runtimeSessions = ref<Array<{ id: string; title: string; cwd: string }>>([])
const runtimeRegistry = ref<Array<{ id: string; name: string; version: string; authMethods: string[] }>>([])
const runtimeNotifications = ref<Array<{ kind: string; title: string; meta: string; read: boolean; context?: Partial<NoticeContext>; taskId?: string }>>([])
const runtimeAudit = ref<Array<{ object: string; action: string; source: string; result: string }>>([])
const runtimeEnvironments = ref<Environment[]>([])
const runtimeProjects = ref<Project[]>([])
const runtimeProjectStats = ref<ProjectOverview['stats']>({ running: 0, pending_decision: 0, pending_acceptance: 0, recent_failed: 0 })
const runtimeTasks = ref<ProjectTask[]>([])
const activeTask = ref<ProjectTask | null>(null)
const paneMenu = ref<{ paneId: number; tabIndex: number } | null>(null)
const paneMenuAnchor = ref({ left: '0px', right: 'auto', top: '0px', bottom: 'auto' })
const sessionMenu = ref<{ session: AgentSession; index: number } | null>(null)
let longPressTimer: ReturnType<typeof setTimeout> | null = null
const runtimeTokens = ref<AdmissionToken[]>([])
const formData = reactive({ name: '', kind: 'Agent', agent: '自动选择', environment: '' })
const resourceForm = reactive({ name: '', address: '', kind: 'SSH', mcp: true, mode: '只读', fd_sensitive: false, fd_task_grants: '' })
const railMenu = ref<{ type: string; label: string; x: number; y: number; environment?: string; resource?: Resource; project?: Project } | null>(null)
const copySource = ref('')
const copyTarget = ref('')
const activeForm = ref('')
const actionTitle = ref('')
const actionNote = ref('')
const actionOpen = ref(false)
const archiveConfirmOpen = ref(false)
const fallbackNotices = ref<Notice[]>([
  { kind: '审批', title: '任务 #61 需要审批：使用 staging-mysql', meta: 'Foundry Core · 敏感资源授权 · 8 min ago', context: { step: '步骤4d 功能验收', review: '第1轮', bugs: '0', report: '.mdflow/milestones/v0.1.6-reports/round1/step4d-acceptance.md', gitRef: 'f479f0e' }, taskId: '#61' },
  { kind: '完成', title: '任务 #42 已完成等待验收', meta: 'Foundry Core · mac-mini · 12 min ago', context: { step: '步骤8 提交', review: '第1轮', bugs: '0', report: '.mdflow/milestones/v0.1.5-reports/round1/step4d-acceptance.md', gitRef: 'f479f0e' }, taskId: '#42' },
  { kind: '失败', title: '节点 build-runner 更新失败', meta: '家庭实验室 · 系统 · 31 min ago', context: { step: '步骤3 开发', review: '第1轮', bugs: '1（🔴 节点更新回退）', report: '.mdflow/milestones/v0.1.6-reports/round1/step4c-tests.md', gitRef: 'f479f0e' }, taskId: '' },
])
const configGroups = [
  { key: 'providers' as const, mark: 'M', title: '模型提供商' },
  { key: 'skills' as const, mark: 'S', title: 'Skills 技能' },
  { key: 'rules' as const, mark: 'R', title: 'Rules / Instructions' },
  { key: 'context' as const, mark: 'C', title: 'Context 上下文' },
]
const environments: Environment[] = [
  { name: '主环境', resources: [{ id: 1, name: 'devbox shell', address: 'devbox', mcp: false, mode: '只读', kind: 'SSH' }, { id: 2, name: 'staging-mysql', address: 'mysql://db', mcp: true, mode: '只读', fd_sensitive: true, fd_task_grants: '#61', kind: 'SQL' }], config: { providers: [], skills: [], rules: [], context: [] }, config_version: 12, sync_status: '3/6 待同步', synced_at: 0, next_resource_id: 3, nodes: ['devbox'], agents: ['opencode', 'goose'], status: '在线', resourcesCount: 10 },
  { name: '家庭实验室', resources: [{ id: 1, name: 'nas-s3', address: 's3://nas', mcp: true, mode: '只读', kind: 'S3' }, { id: 2, name: 'build-runner', address: 'build-runner', mcp: false, mode: '只读', kind: 'SSH' }], config: { providers: [], skills: [], rules: [], context: [] }, config_version: 11, sync_status: '已同步', synced_at: 0, next_resource_id: 3, nodes: ['build-runner'], agents: ['dsh'], status: '在线', resourcesCount: 6 },
  { name: '实验沙箱', resources: [], config: { providers: [], skills: [], rules: [], context: [] }, config_version: 9, sync_status: '1/2 待同步', synced_at: 0, next_resource_id: 1, nodes: [], agents: [], status: '离线', resourcesCount: 3 },
]
const projects = computed(() => runtimeProjects.value)
const tasks = computed(() => runtimeTasks.value)
const fallbackSessions: AgentSession[] = [
  { title: '修 session 导入的 cwd 回退', context: 'Personal · 主环境', agent: 'opencode（自动选择）', updated: '12:04', node: 'devbox' },
  { title: 'Foundry Core · 任务 #42', context: 'Foundry Core · 主环境', agent: 'opencode（自动选择）', updated: '昨天', node: 'devbox' },
  { title: 'Foundry Core · 任务 #61 使用 staging-mysql', context: 'Foundry Core · 家庭实验室', agent: 'goose · build-runner', updated: '10:52', node: 'build-runner' },
  { title: 'v0.12 时间线接入', context: 'Foundry Core · 实验沙箱', agent: 'dsh · mac-mini', updated: '昨天', node: 'mac-mini' },
]
const sessions = ref<AgentSession[]>([...fallbackSessions])
let paneSeq = 1
const panes = ref<Pane[]>([{
  id: paneSeq,
  tabs: [{ title: '修 session 导入的 cwd 回退', context: 'Personal · 主环境', agent: 'opencode（自动选择）', updated: '12:04', node: 'devbox' }],
  active: 0,
}])
const activePaneId = ref(paneSeq)

const noticeList = computed<Notice[]>(() => {
  const source = runtimeLoaded.value && runtimeNotifications.value.length > 0
    ? runtimeNotifications.value.map((item) => ({
        kind: item.kind,
        title: item.title,
        meta: item.meta,
        context: item.context ?? {},
        taskId: item.taskId ?? '',
      }))
    : fallbackNotices.value
  return source.map((item) => ({
    ...item,
    context: {
      step: item.context.step || '未记录',
      review: item.context.review || '未记录',
      bugs: item.context.bugs || '未记录',
      report: item.context.report || '未记录',
      gitRef: item.context.gitRef || '未记录',
    },
  }))
})

function noticeContextText(context: NoticeContext): string {
  return `mdflow · ${context.step} · ${context.review} · Bugs ${context.bugs} · 报告 ${context.report} · git ${context.gitRef}`
}

function openNoticeTask(notice: Notice): void {
  const task = tasks.value.find((item) => item.id === notice.taskId)
    ?? { id: notice.taskId, title: notice.title, status: '待办', meta: notice.meta, why: notice.context.step }
  openTask(task)
}

async function submitTaskDecision(notice: Notice, decision: string): Promise<void> {
  const result = await requestJson(`/api/tasks/${encodeURIComponent(notice.taskId)}/decision`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ decision, reason: notice.title }),
  })
  if (!result) return
  message.value = `任务 ${notice.taskId} ${decision}已记录`
  await loadRuntime()
}

const activePane = computed(() => panes.value.find((pane) => pane.id === activePaneId.value) ?? panes.value[0])
const activeTab = computed(() => activePane.value.tabs[activePane.value.active])
const commandMatches = computed(() => {
  const query = commandText.value.trim().toLowerCase()
  const views = Object.entries(pageRoutes)
    .filter(([, label]) => label.includes(query))
    .map(([name, label]) => ({ key: name, main: `跳到 ${label}`, sub: '', keyHint: '' }))
  const taskRows = tasks.value
    .filter((task) => `${task.id} ${task.title} ${task.status}`.toLowerCase().includes(query))
    .map((task) => ({ key: `task-${task.id.replace('#', '')}`, main: `任务 ${task.id} · ${task.title}`, sub: `Foundry Core · ${task.status}`, keyHint: '打开' }))
  return views.concat(query ? taskRows : [])
})

function commandItems(): Array<{ key: string; main: string; sub: string; keyHint: string }> {
  return commandMatches.value
}

function runCommand(item: { key: string; main: string }): void {
  if (!item.key.startsWith('task-')) {
    show(item.key)
    closeCommand()
    return
  }
  const task = tasks.value.find((row) => `task-${row.id.replace('#', '')}` === item.key)
    ?? { id: '', title: item.main, status: '', meta: '', why: '' }
  openTask(task)
  closeCommand()
}

function closeCommand(): void {
  commandOpen.value = false
  commandText.value = ''
}

async function loadAuth(): Promise<void> {
  const response = await fetch('/api/auth/state')
  if (!response.ok) {
    scene.value = 'auth'
    return
  }
  const state = (await response.json()) as AuthState
  authState.needs_setup = state.needs_setup
  authState.authenticated = state.authenticated
  if (state.needs_setup) scene.value = 'setup-password'
  else if (!state.authenticated) scene.value = 'auth'
  else scene.value = 'app'
}

async function loadRuntime(): Promise<void> {
  const paths = [
    '/api/nodes',
    '/api/sessions',
    '/api/registry',
    '/api/nodes/tokens',
    '/api/notifications',
    '/api/audit',
    '/api/environments',
    '/api/projects',
  ]
  const results = await Promise.all(paths.map(async (url) => {
    try {
      const response = await fetch(url)
      if (!response.ok) return null
      return await response.json()
    } catch {
      return null
    }
  }))
  const [nodes, apiSessions, registry, apiTokens, notifications, audit, apiEnvironments, apiProjects] = results
  if (!nodes || !apiSessions || !registry || !apiTokens || !notifications || !audit || !apiEnvironments || !apiProjects) return
  if (Array.isArray(nodes)) runtimeNodes.value = nodes as typeof runtimeNodes.value
  if (Array.isArray(apiTokens)) runtimeTokens.value = apiTokens as AdmissionToken[]
  if (Array.isArray(registry)) runtimeRegistry.value = registry as typeof runtimeRegistry.value
  if (Array.isArray(notifications)) runtimeNotifications.value = notifications as typeof runtimeNotifications.value
  if (Array.isArray(audit)) runtimeAudit.value = audit as typeof runtimeAudit.value
  if (Array.isArray(apiEnvironments) && apiEnvironments.length > 0) runtimeEnvironments.value = apiEnvironments as Environment[]
  if (apiProjects && typeof apiProjects === 'object') {
    const overview = apiProjects as ProjectOverview
    if (Array.isArray(overview.projects)) runtimeProjects.value = overview.projects
    if (overview.stats) runtimeProjectStats.value = overview.stats
    if (Array.isArray(overview.tasks)) runtimeTasks.value = overview.tasks
  }
  if (Array.isArray(apiSessions)) runtimeSessions.value = apiSessions as typeof runtimeSessions.value
  if (apiSessions.length > 0) {
    sessions.value = (apiSessions as Array<{ title: string; cwd: string; fd_agent?: string; fd_node?: string }>).map((item) => ({
      title: item.title,
      context: item.cwd || 'ACP 会话',
      agent: item.fd_agent || '自动选择',
      updated: '刚刚',
      node: item.fd_node || '未知节点',
    }))
  }
  runtimeLoaded.value = true
}

async function postAuth(path: string, value: string, confirmValue = ''): Promise<boolean> {
  const response = await fetch(path, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ password: value, confirm: confirmValue }),
  })
  if (!response.ok) {
    message.value = '操作失败，请检查密码'
    return false
  }
  return true
}

async function submitLogin(): Promise<void> {
  message.value = ''
  if (!await postAuth('/api/auth/login', password.value)) return
  authState.authenticated = true
  scene.value = 'app'
}

async function submitSetup(): Promise<void> {
  const error = validatePassword(password.value, confirm.value)
  if (error) {
    message.value = error
    return
  }
  message.value = ''
  if (!await postAuth('/api/auth/setup', password.value, confirm.value)) return
  scene.value = 'guide'
  setupStep.value = 0
}

function openGuideStep(index: number): void {
  setupStep.value = index
  scene.value = 'app'
  const targets: ViewName[] = ['environments', 'projects', 'environments']
  const target = targets[index] ?? 'workspace'
  show(target)
  if (index === 0) openForm('environment')
  else if (index === 1) openForm('project')
}

function completeGuideStep(): void {
  scene.value = 'app'
  show('workspace')
}

function show(value: string): void {
  closeSessionMenu()
  closePaneMenu()
  closeRailMenu()
  if (!isSupportedView(value)) return
  view.value = value
  drawerOpen.value = false
  moreOpen.value = false
  commandOpen.value = false
  activeForm.value = ''
  actionOpen.value = false
}

function openForm(name: string): void {
  formData.name = ''
  formData.kind = 'Agent'
  formData.agent = '自动选择'
  formData.environment = ''
  resourceForm.name = ''
  resourceForm.address = ''
  resourceForm.kind = 'SSH'
  resourceForm.mcp = true
  resourceForm.mode = '只读'
  resourceForm.fd_sensitive = false
  resourceForm.fd_task_grants = ''
  activeForm.value = name
  moreOpen.value = false
}

function openTask(task: ProjectTask): void {
  activeTask.value = task
  show('task')
}

function closeForm(): void {
  activeForm.value = ''
}

function currentEnvironment(): Environment | undefined {
  return runtimeEnvironments.value[0]
}

async function requestJson(path: string, init?: RequestOptions): Promise<unknown> {
  const response = await fetch(path, init)
  if (!response.ok) {
    message.value = `操作失败：${response.status}`
    return null
  }
  return response.json()
}

function syncRuntimeEnvironment(environment: unknown): void {
  if (!environment || typeof environment !== 'object') return
  const updated = environment as Environment
  const index = runtimeEnvironments.value.findIndex((item) => item.name === updated.name)
  if (index >= 0) runtimeEnvironments.value[index] = updated
  else runtimeEnvironments.value.push(updated)
}

async function submitForm(): Promise<void> {
  const name = formData.name.trim()
  if (!name) {
    message.value = '请先填写名称'
    return
  }
  if (activeForm.value === 'project') {
    const result = await requestJson('/api/projects', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ name, environment: currentEnvironment()?.name ?? runtimeEnvironments.value[0]?.name ?? '' }),
    })
    if (!result) return
    const project = result as Project
    runtimeProjects.value = [...runtimeProjects.value, project]
    closeForm()
    message.value = `已创建：${name}`
    return
  }
  if (activeForm.value === 'environment') {
    const result = await requestJson('/api/environments', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ name }),
    })
    if (!result) return
    syncRuntimeEnvironment(result)
    closeForm()
    message.value = `已创建环境：${name}`
    return
  }
  if (activeForm.value === 'resource') {
    const environment = currentEnvironment()
    const source = environment?.name ?? environments[0].name
    const payload = { ...resourceForm, name: resourceForm.name || name }
    const result = await requestJson(`/api/environments/${encodeURIComponent(source)}/resources`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(payload),
    })
    if (!result) return
    await loadRuntime()
    closeForm()
    message.value = `已创建：${payload.name}`
    return
  }
  if (activeForm.value === 'bin') {
    const result = await requestJson('/api/registry/bin', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ bin: name }),
    })
    if (!result) return
    await loadRuntime()
    closeForm()
    message.value = `已登记 bin：${name}`
    return
  }
  if (activeForm.value === 'session' || activeForm.value === 'tab') {
    const environment = formData.environment || currentEnvironment()?.name || runtimeEnvironments.value[0]?.name || '主环境'
    if (activeForm.value === 'session' && runtimeLoaded.value) {
      const result = await requestJson('/api/sessions', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ title: name, node_name: runtimeNodes.value[0]?.name ?? 'devbox', agent: formData.agent === '自动选择' ? '' : formData.agent }),
      })
      if (!result) return
      await loadRuntime()
    }
    const session: AgentSession = {
      title: name,
      context: `Foundry Core · ${environment}`,
      agent: formData.kind === 'Agent' ? `${formData.agent}（自动选择）` : formData.kind,
      updated: '刚刚',
      node: 'mac-mini',
      kind: formData.kind,
    }
    sessions.value.unshift(session)
    activePane.value.tabs.push(session)
    activePane.value.active = activePane.value.tabs.length - 1
    message.value = `已创建：${name}${activeForm.value === 'session' ? ` · ${environment}` : ''}`
    closeForm()
    return
  }
  message.value = `已创建：${name}`
  closeForm()
}

async function scanRegistry(): Promise<void> {
  const result = await requestJson('/api/registry/scan', { method: 'POST' })
  if (!result) return
  message.value = 'Registry 重新扫描已触发'
}

function runReadOnlySql(sql: string): string {
  const normalized = sql.trim().replace(/;\s*$/, '')
  if (!normalized) return '没有可运行的查询'
  if (normalized.includes(';')) return '只读查询：仅允许 SELECT / SHOW / EXPLAIN；多语句与写操作被拒绝'
  const firstWord = normalized.split(/\s+/)[0]?.toUpperCase() ?? ''
  if (!['SELECT', 'SHOW', 'EXPLAIN'].includes(firstWord)) return '只读查询：仅允许 SELECT / SHOW / EXPLAIN；DELETE / UPDATE / DROP 等写操作被拒绝'
  return `只读查询已执行：${normalized.slice(0, 60)}`
}

function sendSshKey(key: string): void {
  message.value = `已发送按键：${key}`
}

function closeAction(): void {
  actionOpen.value = false
}

function submitAction(): void {
  if (actionTitle.value === '复制当前环境') void copyEnvironment()
  else if (actionTitle.value === '从其他环境复制配置') void copyConfig(copyTarget.value)
}

function addConfigItem(group: { key: 'providers' | 'skills' | 'rules' | 'context'; title: string }): void {
  const environment = currentEnvironment()
  if (!environment) {
    message.value = `已添加${group.title}`
    return
  }
  const config = environment.config ?? { providers: [], skills: [], rules: [], context: [] }
  environment.config = config
  config[group.key].push({ name: `${group.title} 新项`, value: '', secret: false })
  environment.config_version += 1
  environment.sync_status = '待同步'
  message.value = `已添加${group.title}`
}

function prepareEnvironmentCopy(): void {
  const fallback = environments[0]
  const environment = currentEnvironment()
  copySource.value = environment?.name ?? fallback.name
  copyTarget.value = `${copySource.value}-副本`
  actionTitle.value = '复制当前环境'
  actionNote.value = '一次性快照 · 非引用 / 非继承'
  actionOpen.value = true
}

async function copyEnvironment(): Promise<void> {
  const source = copySource.value || currentEnvironment()?.name || environments[0].name
  const name = copyTarget.value.trim()
  if (!name) {
    message.value = '请输入新环境名称'
    return
  }
  const result = await requestJson(`/api/environments/${encodeURIComponent(source)}/copy`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ name }),
  })
  closeAction()
  if (!result) return
  syncRuntimeEnvironment(result)
  message.value = `已复制环境：${name}`
}

async function syncConfig(): Promise<void> {
  const environment = currentEnvironment()
  if (!environment) {
    message.value = '请先创建环境'
    return
  }
  const result = await requestJson(`/api/environments/${encodeURIComponent(environment.name)}/sync`, {
    method: 'POST',
  })
  if (!result) return
  syncRuntimeEnvironment(result)
  message.value = `配置已同步：${(result as Environment)?.name ?? environment.name}`
}

async function initToken(): Promise<void> {
  const result = await requestJson('/api/nodes/tokens', { method: 'POST' })
  if (!result) return
  runtimeTokens.value = [result as AdmissionToken]
  message.value = '已初始化新令牌，旧令牌已失效'
}

async function revokeToken(token: string): Promise<void> {
  const result = await requestJson('/api/nodes/tokens/revoke', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ token }),
  })
  if (!result) return
  runtimeTokens.value = []
  await loadRuntime()
  message.value = '令牌已撤销'
}

async function copyConfig(source: string): Promise<void> {
  const environment = currentEnvironment() ?? { name: environments[0].name } as Environment
  const result = await requestJson(`/api/environments/${encodeURIComponent(environment.name)}/copy-config`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ source }),
  })
  closeAction()
  if (!result) return
  syncRuntimeEnvironment(result)
  message.value = `已复制配置：${source}`
}

function openConfigCopy(): void {
  const names = runtimeEnvironments.value.map((item) => item.name)
  actionTitle.value = '从其他环境复制配置'
  const source = names[1] ?? names[0] ?? '主环境'
  actionNote.value = names.length > 1 ? `源环境：${source}` : '请先创建另一个环境'
  copyTarget.value = source
  actionOpen.value = true
}

function openSession(session: AgentSession, newPane = false): void {
  if (runtimeLoaded.value && runtimeSessions.value.some((item) => item.title === session.title)) {
    const matched = runtimeSessions.value.find((item) => item.title === session.title)
    if (matched) {
      void requestJson('/api/sessions/resume', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ session_id: matched.id, fd_node: session.node, fd_agent: session.agent }),
      }).then((result) => {
        if (result) message.value = `已恢复会话：${session.title}`
      })
    }
  }
  if (newPane) addPane()
  const pane = activePane.value
  const index = pane.tabs.findIndex((tab) => tab.title === session.title)
  if (index >= 0) pane.active = index
  else {
    pane.tabs.push({ ...session })
    pane.active = pane.tabs.length - 1
  }
  show('workspace')
}

function openSessionMenu(session: AgentSession, index: number): void {
  sessionMenu.value = { session, index }
  paneMenu.value = null
}

function closeSessionMenu(): void {
  sessionMenu.value = null
}

async function startLongPress(action: () => void): Promise<void> {
  cancelLongPress()
  await new Promise((resolve) => {
    longPressTimer = setTimeout(() => {
      action()
      longPressTimer = null
      resolve(null)
    }, 420)
  })
}

function cancelLongPress(): void {
  if (!longPressTimer) return
  clearTimeout(longPressTimer)
  longPressTimer = null
}

function openSessionMenuLongPress(session: AgentSession, index: number): void {
  startLongPress(() => openSessionMenu(session, index))
}

function openPaneMenu(paneId: number, tabIndex: number, event?: MouseEvent): void {
  paneMenu.value = { paneId, tabIndex }
  sessionMenu.value = null
  railMenu.value = null
  if (event) {
    const right = window.innerWidth - event.clientX
    const bottom = window.innerHeight - event.clientY
    paneMenuAnchor.value = { left: right < 240 ? `auto` : `${event.clientX}px`, right: right < 240 ? `${right}px` : `auto`, top: bottom < 240 ? `auto` : `${event.clientY}px`, bottom: bottom < 240 ? `${bottom}px` : `auto` }
  }
}

function closePaneMenu(): void {
  paneMenu.value = null
}

function openRailMenu(
  type: string,
  label: string,
  event: MouseEvent,
  target: { environment?: string; resource?: Resource; project?: Project } = {},
): void {
  sessionMenu.value = null
  paneMenu.value = null
  railMenu.value = {
    type,
    label,
    x: event.clientX,
    y: event.clientY,
    ...target,
  }
}

function closeRailMenu(): void {
  railMenu.value = null
}

function railMenuItems(): Array<{ key: string; label: string }> {
  const menu = railMenu.value!
  if (menu.type === 'environment-root') return [{ key: 'new-environment', label: '新建环境' }, { key: 'open-environments', label: '打开环境管理' }]
  if (menu.type === 'environment') return [{ key: 'open-environment', label: '打开环境' }, { key: 'sync-config', label: '同步配置' }, { key: 'init-token', label: '生成准入令牌' }]
  if (menu.type === 'resource') return [
    { key: 'edit-resource', label: '编辑资源' },
    { key: 'open-resource', label: '在新面板打开' },
    { key: 'clone-resource', label: '克隆连接' },
    { key: 'toggle-mcp', label: '切换作为 MCP' },
    { key: 'toggle-mode', label: '切换 MCP 模式' },
    { key: 'view-grants', label: '查看授权' },
    { key: 'grant-resource', label: '登记任务授权' },
    { key: 'remove-resource', label: '从环境移除' },
  ]
  if (menu.type === 'project-root') return [{ key: 'new-project', label: '新建项目' }, { key: 'open-projects', label: '打开项目看板' }]
  if (menu.type === 'project') return [{ key: 'open-project', label: '打开项目' }, { key: 'rename-project', label: '重命名' }, { key: 'archive-project', label: '归档' }]
  if (menu.type === 'session-root') return [{ key: 'new-session', label: '新 Agent 会话' }, { key: 'open-workspace', label: '打开工作区' }]
  return [{ key: 'open-command', label: '打开命令面板' }]
}

function openResourcePane(resource: Resource): void {
  const session: AgentSession = {
    title: resource.name,
    context: resource.address,
    agent: resource.kind ?? 'SSH',
    updated: '刚刚',
    node: 'devbox',
    kind: resource.kind ?? 'SSH',
  }
  activePane.value.tabs.splice(activePane.value.active + 1, 0, session)
  activePane.value.active += 1
  show('workspace')
}

async function runRailMenuAction(key: string): Promise<void> {
  const menu = railMenu.value!
  closeRailMenu()
  const environment = menu.environment
  const resource = menu.resource
  if (key === 'new-environment' || key === 'new-project' || key === 'new-session') {
    openForm(key === 'new-session' ? 'session' : key.replace('new-', ''))
    return
  }
  if (key === 'clone-resource') {
    const payload = { ...resourceForm, name: `${menu.resource!.name} 副本`, address: menu.resource!.address, kind: menu.resource!.kind ?? 'SSH', mcp: menu.resource!.mcp, mode: menu.resource!.mode, fd_sensitive: menu.resource!.fd_sensitive ?? false, fd_task_grants: menu.resource!.fd_task_grants ?? '' }
    const result = await requestJson(`/api/environments/${encodeURIComponent(menu.environment!)}/resources/${menu.resource!.id}`, {
      method: 'PUT',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(payload),
    })
    if (result) {
      await loadRuntime()
      message.value = `${menu.resource!.name} clone-resource 已执行`
    }
    return
  }
  if (['open-environments', 'open-environment'].includes(key)) {
    show('environments')
    return
  }
  if (['open-projects', 'open-project'].includes(key)) {
    show('projects')
    return
  }
  if (key === 'open-workspace') {
    show('workspace')
    return
  }
  if (key === 'sync-config' && environment) {
    await syncConfig()
    return
  }
  if (key === 'init-token') {
    await initToken()
    return
  }
  if (resource && environment && ['edit-resource', 'toggle-mcp', 'toggle-mode', 'remove-resource'].includes(key)) {
    const payload = { ...resourceForm, name: resource.name, address: resource.address, kind: resource.kind ?? 'SSH', mcp: resource.mcp, mode: resource.mode, fd_sensitive: resource.fd_sensitive ?? false, fd_task_grants: resource.fd_task_grants ?? '' }
    if (key === 'toggle-mcp') payload.mcp = !resource.mcp
    if (key === 'toggle-mode') payload.mode = resource.mode === '只读' ? '可写' : '只读'
    if (key === 'remove-resource') {
      actionTitle.value = `从「${environment}」移除资源`
      actionNote.value = `${resource.name} 将从资源列表移除。`
      actionOpen.value = true
      return
    }
    const result = await requestJson(`/api/environments/${encodeURIComponent(environment)}/resources/${resource.id}`, {
      method: 'PUT',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(payload),
    })
    if (result) {
      await loadRuntime()
      message.value = `已更新：${resource.name}`
    }
    return
  }
  if (resource && key === 'open-resource') {
    openResourcePane(resource)
    return
  }
  if (resource && environment && key === 'view-grants') {
    const taskId = resource.fd_task_grants?.split(',')[0]?.trim() || ''
    const access = await requestJson(`/api/environments/${encodeURIComponent(environment)}/resources/${resource.id}/access?task=${encodeURIComponent(taskId)}`)
    actionTitle.value = `查看授权 · ${resource.name}`
    actionNote.value = access && typeof access === 'object' && 'allowed' in access
      ? `授权任务：${taskId || '无'} · 访问：${(access as { allowed: boolean }).allowed ? '允许' : '拒绝'}`
      : `授权任务：${resource.fd_task_grants || '未授权'}`
    actionOpen.value = true
    return
  }
  if (resource && environment && key === 'grant-resource') {
    const result = await requestJson(`/api/environments/${encodeURIComponent(environment)}/resources/${resource.id}/grant`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ task_id: resource.fd_task_grants?.split(',')[0]?.trim() || '#42' }),
    })
    if (result) {
      await loadRuntime()
      message.value = `已登记任务授权：${resource.name}`
    }
    return
  }
  if (key === 'rename-project' && menu.project) {
    actionTitle.value = `重命名项目 · ${menu.project.name}`
    actionNote.value = '请在项目页修改项目名称。'
    actionOpen.value = true
    return
  }
  if (key === 'archive-project') {
    archiveConfirmOpen.value = true
    return
  }
  if (key === 'open-command') {
    commandOpen.value = true
  }
}

function closePaneTab(paneId: number, index: number): void {
  const pane = panes.value.find((item) => item.id === paneId)
  if (!pane || pane.tabs.length <= 1) return
  pane.tabs.splice(index, 1)
  if (pane.active >= pane.tabs.length) pane.active = pane.tabs.length - 1
  closePaneMenu()
}

function closePaneTabsRight(paneId: number, index: number): void {
  const pane = panes.value.find((item) => item.id === paneId)
  if (!pane) return
  pane.tabs.splice(index + 1)
  if (pane.active > index) pane.active = index
  closePaneMenu()
}

function closePaneTabsOthers(paneId: number, index: number): void {
  const pane = panes.value.find((item) => item.id === paneId)
  if (!pane) return
  const kept = pane.tabs[index]
  if (!kept) return
  pane.tabs = [kept]
  pane.active = 0
  closePaneMenu()
}

function copyPaneTabTitle(paneId: number, index: number): void {
  const pane = panes.value.find((item) => item.id === paneId)
  const title = pane?.tabs[index]?.title ?? ''
  message.value = title ? `已复制标题：${title}` : '没有可复制的标题'
  closePaneMenu()
}

function addPane(): void {
  paneSeq += 1
  const tab = activeTab.value
  panes.value.push({ id: paneSeq, tabs: tab ? [{ ...tab }] : [], active: 0 })
  activePaneId.value = paneSeq
}

function closePane(id: number): void {
  if (panes.value.length === 1) return
  panes.value = panes.value.filter((pane) => pane.id !== id)
  if (activePaneId.value === id) activePaneId.value = panes.value[0].id
}

function onGlobalKeydown(event: KeyboardEvent): void {
  const commandTarget = routeForCommand(event.key)
  if (commandTarget) show(commandTarget)
  if (event.key === 'Escape') {
    drawerOpen.value = false
    moreOpen.value = false
    shortcutsOpen.value = false
    renewOpen.value = false
    logoutConfirmOpen.value = false
    commandOpen.value = false
    activeForm.value = ''
    actionOpen.value = false
    archiveConfirmOpen.value = false
    paneMenu.value = null
    sessionMenu.value = null
    return
  }
  const target = event.target as HTMLElement | null
  const typing = target?.tagName === 'INPUT' || target?.tagName === 'TEXTAREA'
  if (!typing && event.key === '?') shortcutsOpen.value = true
  if (!typing && (event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') commandOpen.value = true
}

async function submitRenew(): Promise<void> {
  if (!await postAuth('/api/auth/renew', renewPassword.value)) return
  renewOpen.value = false
  message.value = '会话已续期'
}

async function confirmLogout(): Promise<void> {
  await fetch('/api/auth/logout', { method: 'POST' })
  authState.authenticated = false
  logoutConfirmOpen.value = false
  scene.value = 'auth'
}

async function markAllRead(): Promise<void> {
  if (runtimeLoaded.value) {
    await fetch('/api/notifications/read-all', { method: 'POST' })
    await loadRuntime()
    return
  }
  fallbackNotices.value.splice(0, fallbackNotices.value.length)
}

async function archiveProject(): Promise<void> {
  const target = projects.value[0]
  if (target) {
    const result = await requestJson(`/api/projects/${encodeURIComponent(target.name)}/archive`, {
      method: 'PUT',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ archived: true }),
    })
    if (!result) return
    await loadRuntime()
  }
  archiveConfirmOpen.value = false
  message.value = '项目已归档'
}

watch(() => view.value, (next) => {
  if (next === 'notifications' || next === 'audit' || next === 'environments' || next === 'registry' || next === 'projects') {
    void loadRuntime()
  }
})

onMounted(() => {
  void loadAuth()
  void loadRuntime()
  window.addEventListener('keydown', onGlobalKeydown)
})
onUnmounted(() => window.removeEventListener('keydown', onGlobalKeydown))
</script>

<template>
  <section v-if="scene === 'auth'" class="auth-shell" data-scene="login">
    <div class="auth-card">
      <div class="brand-line"><span class="mark">F</span> FOUNDRY</div>
      <h1>登录 Foundry</h1>
      <p class="desc">单用户自托管。输入管理密码进入工作区；节点使用独立密钥对，不在这里登录。</p>
      <label>管理密码</label>
      <input v-model="password" type="password" data-test="login-password" placeholder="密码" />
      <button class="primary" data-test="login-submit" @click="submitLogin">登录</button>
      <p class="hint">未设置密码时会自动进入首次启动引导。会话过期不会回到这里。</p>
      <p v-if="message" class="message">{{ message }}</p>
    </div>
  </section>

  <section v-else-if="scene === 'setup-password'" class="auth-shell" data-scene="setup-password">
    <div class="auth-card">
      <div class="brand-line"><span class="mark">F</span> FOUNDRY</div>
      <div class="stepper"><span class="on">1 · 设置密码</span><span>2 · 完成</span></div>
      <h1>首次启动 · 设置密码</h1>
      <p class="desc">这是 Web 管理密码。设置后即可进入工作区；节点准入令牌在环境页生成。</p>
      <label>管理密码</label>
      <input v-model="password" type="password" data-test="setup-password" placeholder="至少 8 位" />
      <label>确认密码</label>
      <input v-model="confirm" type="password" data-test="setup-confirm" placeholder="确认密码" />
      <button class="primary" data-test="setup-submit" @click="submitSetup">设置并继续</button>
      <p v-if="message" class="message">{{ message }}</p>
    </div>
  </section>

  <section v-else-if="scene === 'guide'" class="auth-shell" data-scene="setup-done">
    <div class="auth-card">
      <div class="brand-line"><span class="mark">F</span> FOUNDRY</div>
      <div class="stepper"><span class="on">1 · 设置密码</span><span class="on">2 · 完成</span></div>
      <h1>密码已设置</h1>
      <p class="desc">Web 管理密码已写入；当前会话已登录，不需要再去登录页。</p>
      <div class="guide-list">
        <div class="guide-row" :class="{ current: setupStep === 0, done: setupStep > 0 }"><b>创建第一个环境</b><span>环境是最大管理项，资源放在环境下；当前不支持没有环境的项目</span><button data-test="guide-environment" @click="openGuideStep(0)">去创建</button></div>
        <div class="guide-row" :class="{ current: setupStep === 1, done: setupStep > 1 }"><b>创建第一个项目</b><span>项目选择可用环境；任务和通知都挂在项目下</span><button data-test="guide-project" @click="openGuideStep(1)">去创建</button></div>
        <div class="guide-row" :class="{ current: setupStep === 2, done: setupStep > 2 }"><b>接入节点</b><span>在环境页生成一次性准入令牌，节点主动外联</span><button data-test="guide-node" @click="openGuideStep(2)">看令牌</button></div>
      </div>
      <div class="auth-actions"><button data-test="guide-later" @click="openGuideStep(2)">稍后再说 · 去环境</button><button class="primary" data-test="guide-next" @click="completeGuideStep">进入工作区</button></div>
    </div>
  </section>

  <main v-else class="app-shell" data-scene="app">
    <aside class="rail" :class="{ open: drawerOpen }" data-test="rail" @contextmenu.self.prevent="openRailMenu('blank', '左侧栏', $event)">
      <button class="brand" data-test="rail-brand" @click="show('workspace')"><span class="mark">F</span> FOUNDRY</button>
      <button class="rail-search" data-test="open-command-rail" @click="commandOpen = true">⌕ 搜索 / 命令 <span>⌘K</span></button>
      <nav>
        <section class="nav-group">
          <div class="nav-item" data-test="rail-environment-root" data-menu="environment-root" @contextmenu.prevent="openRailMenu('environment-root', '环境', $event)"><span class="ico">E</span><button data-test="rail-environments" @click="show('environments')">环境</button><span class="badge">{{ environments.length }}</span><button class="nav-add" data-test="add-environment" @click="openForm('environment')">＋</button></div>
          <div v-for="env in environments" :key="env.name" class="nav-children">
            <button class="nav-child" data-test="rail-environment" data-menu="environment" @click="show('environments')" @contextmenu.prevent="openRailMenu('environment', env.name, $event, { environment: env.name })"><span class="dot" :class="env.status === '在线' ? 'on' : 'off'"></span>{{ env.name }}<span>{{ env.status === '离线' ? '离线' : `${env.resources.length} 资源` }}</span></button>
            <div v-for="resource in env.resources" :key="`${env.name}-${resource.id}`" class="nav-res-item" data-test="rail-resource" data-menu="resource" @click="openResourcePane(resource)" @contextmenu.prevent="openRailMenu('resource', resource.name, $event, { environment: env.name, resource })"><span class="ic">{{ resource.kind === 'SQL' ? 'D' : resource.kind === 'S3' ? 'S' : '$' }}</span><span class="t">{{ resource.name }}</span><span class="kind">{{ resource.kind }}</span></div>
          </div>
        </section>
        <section class="nav-group">
          <div class="nav-item" data-test="rail-project-root" data-menu="project-root" @contextmenu.prevent="openRailMenu('project-root', '项目', $event)"><span class="ico">P</span><button data-test="rail-projects" @click="show('projects')">项目</button><span class="badge">{{ runtimeProjectStats.running }} 在跑</span><button class="nav-add" data-test="add-project" @click="openForm('project')">＋</button></div>
          <button v-for="project in projects" :key="project.name" class="nav-child" data-test="rail-project" data-menu="project" @click="show('projects')" @contextmenu.prevent="openRailMenu('project', project.name, $event, { project })">{{ project.name }}<span>{{ project.name === 'Foundry Core' ? runtimeProjectStats.running : Math.max(0, runtimeProjectStats.running - 2) }} 在跑</span></button>
        </section>
        <section class="nav-group session-group">
          <div class="nav-item" data-test="rail-session-root" data-menu="session-root" @contextmenu.prevent="openRailMenu('session-root', '最近会话', $event)"><span class="ico">W</span><button data-test="rail-sessions" @click="show('sessions')">最近会话</button><span class="badge">{{ sessions.length }}</span><button class="nav-add" data-test="add-session" @click="openForm('session')">＋</button></div>
          <div v-for="(session, index) in sessions" :key="session.title" class="nav-child-wrap">
            <button class="nav-child" data-test="rail-session" @click="openSession(session)" @contextmenu.prevent="openSessionMenu(session, index)" @touchstart.passive="openSessionMenuLongPress(session, index)" @touchend.passive="cancelLongPress" @touchmove.passive="cancelLongPress">{{ session.title }}<span>{{ session.updated }}</span></button>
            <button class="nav-menu-button" data-test="rail-session-menu" @click="openSessionMenu(session, index)" @contextmenu.prevent="openSessionMenu(session, index)">⋯</button>
            <div v-if="sessionMenu?.index === index" class="ctx-menu on" data-test="session-context-menu">
              <button data-test="session-menu-continue" @click="openSession(session); closeSessionMenu()">继续</button>
              <button data-test="session-menu-new-pane" @click="openSession(session, true); closeSessionMenu()">新分栏打开</button>
            </div>
          </div>
        </section>
      </nav>
      <footer>
        <button data-test="rail-notifications" @click="show('notifications')"><span class="ico">N</span>通知 <span class="badge">4</span></button>
        <button data-test="rail-more" @click="moreOpen = !moreOpen"><span class="ico">⋯</span>更多</button>
        <div v-if="moreOpen" class="more-menu">
          <button data-test="more-audit" @click="show('audit')"><span class="ico">A</span>审计日志</button>
          <button data-test="more-settings" @click="show('settings')"><span class="ico">G</span>设置</button>
          <button data-test="more-shortcuts" @click="shortcutsOpen = true"><span class="ico">?</span>快捷键</button>
          <div class="divider"></div>
          <button data-test="more-logout" @click="logoutConfirmOpen = true"><span class="ico">L</span>退出</button>
        </div>
      </footer>
    </aside>

    <section class="content" :data-test="`view-${view}`">
      <template v-if="view === 'workspace'">
        <div class="page-head" data-test="view-workspace"><h2>工作区</h2><span>默认单 pane；按需分栏；会话上下文在顶部展开收起；消息区为单列事件流</span><span class="sp"></span><button data-test="new-session" @click="openForm('session')">＋ 新 Agent 会话</button><button data-test="new-pane" @click="addPane">＋ 新分栏</button></div>
        <div class="ws-panes" :class="panes.length > 1 ? 'multi' : 'single'">
          <article v-for="pane in panes" :key="pane.id" class="pane">
            <div class="pane-tabs">
              <button v-for="(tab, index) in pane.tabs" :key="tab.title" :class="{ active: index === pane.active }" data-test="pane-tab" @click="pane.active = index" @contextmenu.prevent="openPaneMenu(pane.id, index, $event)" @touchstart.passive="startLongPress(() => openPaneMenu(pane.id, index))" @touchend.passive="cancelLongPress" @touchmove.passive="cancelLongPress">{{ tab.title }}</button>
              <button data-test="pane-tab-menu" @click="openPaneMenu(pane.id, pane.active)" @contextmenu.prevent="openPaneMenu(pane.id, pane.active, $event)">⋯</button>
              <div v-if="paneMenu?.paneId === pane.id" class="ctx-menu on pane-tab-context" data-test="pane-tab-context-menu" :style="paneMenuAnchor">
                <button data-test="pane-menu-close-current" @click="closePaneTab(pane.id, paneMenu.tabIndex)">关闭当前</button>
                <button data-test="pane-menu-close-right" @click="closePaneTabsRight(pane.id, paneMenu.tabIndex)">关闭右侧</button>
                <button data-test="pane-menu-close-others" @click="closePaneTabsOthers(pane.id, paneMenu.tabIndex)">关闭其他</button>
                <button data-test="pane-menu-new-connection" @click="openForm('tab'); closePaneMenu()">新建连接</button>
                <button data-test="pane-menu-copy-title" @click="copyPaneTabTitle(pane.id, paneMenu.tabIndex)">复制标题</button>
              </div>
              <button v-if="pane.tabs[pane.active]" data-test="new-connection" @click="openForm('tab')">＋</button>
              <span class="sp"></span>
              <button v-if="panes.length > 1" data-test="close-pane" @click="closePane(pane.id)">×</button>
            </div>
            <template v-if="activeTab">
              <template v-if="activeTab.kind === 'SQL'">
                <div class="sql-wrap" data-test="sql-pane">
                  <div class="sql-bar"><span class="dot run"></span><b>{{ activeTab.title }} · 已保存查询</b><span class="sp"></span><span class="chip">只读保护：仅 SELECT / SHOW / EXPLAIN</span><button data-test="sql-run" @click="message = runReadOnlySql(sqlEditor)">只读运行</button><button data-test="sql-save" @click="message = '已保存到当前 SQL 资源'">保存</button></div>
                  <div class="sql-body">
                    <div class="sql-list">
                      <button v-for="query in ['在线任务状态','最近失败任务','节点心跳']" :key="query" class="sql-query" :class="{ on: activeSavedQuery === query }" data-test="sql-saved-query" @click="activeSavedQuery = query">{{ query }}</button>
                    </div>
                    <div class="sql-main">
                      <textarea v-model="sqlEditor" class="sql-editor" data-test="sql-editor" spellcheck="false"></textarea>
                      <table class="tbl sql-table"><thead><tr><th>id</th><th>title</th><th>status</th></tr></thead><tbody><tr><td>#60</td><td>v0.12 时间线接入</td><td>running</td></tr><tr><td>#42</td><td>迁移脚本 schema 冲突</td><td>failed</td></tr></tbody></table>
                    </div>
                  </div>
                </div>
              </template>
              <template v-else-if="activeTab.kind === 'SSH' || activeTab.kind === 'Redis' || activeTab.kind === 'Files' || activeTab.kind === 'S3'">
                <div class="term" data-test="ssh-pane">
                  <div><span class="p">{{ activeTab.title }}$</span> git status --short</div>
                  <div> M crates/hub/src/executor.rs</div>
                  <div><span class="cursor"></span></div>
                  <div class="dim">— {{ activeTab.context }} —</div>
                </div>
                <div class="term-keys" data-test="ssh-key-bar">
                  <button v-for="key in ['↑','↓','←','→','Tab','Esc']" :key="key" data-test="ssh-key" @click="sendSshKey(key)">{{ key }}</button>
                </div>
              </template>
              <template v-else>
                <div class="agent-context">
                  <span class="dot run"></span><b>#18 · {{ activeTab.title }}</b><span>agent: {{ activeTab.agent }}</span><span>node: {{ activeTab.node }}</span><span class="sp"></span>
                  <button data-test="toggle-context" @click="contextExpanded = !contextExpanded">{{ contextExpanded ? '收起上下文' : '展开上下文' }}</button>
                  <div v-if="contextExpanded" class="agent-context-details">关联任务 #42 · 资源 MCP repo/docs/staging-mysql · 配置 v12 · 环境 主环境</div>
                </div>
                <div class="events">
                  <div class="event"><span class="who">user</span><span>请检查登录过期后的处理。</span></div>
                  <div class="event"><span class="who">agent</span><span>已定位到 token 续期分支，正在核对工作区状态。</span></div>
                  <div class="event"><span class="who">tool</span><span>ACP · session/list → sessions: 4 · resume_allowed: true</span></div>
                  <div class="event"><span class="who">warn</span><span>权限确认必须在节点本机完成，Hub 不中转确认结果。</span></div>
                </div>
                <div class="chat-input">
                  <div><button data-test="chat-at">@ 引用</button><button data-test="chat-file">文件</button><button data-test="chat-command">/ 命令</button></div>
                  <textarea placeholder="@ 引用上下文，/ 输入命令；Shift+Enter 换行"></textarea>
                  <div><span>Enter 发送 · Shift+Enter 换行</span><span class="sp"></span><span>agent: {{ activeTab.agent }}</span></div>
                </div>
              </template>
            </template>
          </article>
        </div>
      </template>

      <template v-else-if="view === 'sessions'">
        <div class="page-head" data-test="view-sessions"><h2>会话列表</h2><span>最近会话入口；点击会话在工作区当前 pane 打开；支持新分栏打开</span><span class="sp"></span><button data-test="new-session" @click="openForm('session')">＋ 新 Agent 会话</button></div>
        <div class="panel">
          <h3>最近会话</h3>
          <table class="tbl">
            <thead><tr><th>会话</th><th>上下文</th><th>Agent</th><th>更新</th><th>操作</th></tr></thead>
            <tbody>
              <tr v-for="session in sessions" :key="session.title">
                <td>{{ session.title }}</td><td>{{ session.context }}</td><td>{{ session.agent }}</td><td>{{ session.updated }}</td>
                <td><button data-test="session-continue" @click="openSession(session)">继续</button><button data-test="session-new-pane" @click="openSession(session, true)">新分栏打开</button><button data-test="session-row-menu" @click="openSessionMenu(session, sessions.indexOf(session))">⋯</button></td>
              </tr>
            </tbody>
          </table>
        </div>
      </template>

      <template v-else-if="view === 'projects'">
        <div class="page-head" data-test="view-projects"><h2>项目</h2><span>Foundry Core · 有代码 · 可用多个环境</span><span class="sp"></span><button data-test="new-project" @click="openForm('project')">＋ 新建项目</button><button data-test="archive-project" @click="archiveConfirmOpen = true">归档项目</button><button data-test="new-task" @click="openForm('task')">＋ 新建任务</button></div>
        <div class="stat-row" data-test="project-stats"><div class="stat"><b>{{ runtimeProjectStats.running }}</b><span>在跑</span></div><div class="stat"><b>{{ runtimeProjectStats.pending_decision }}</b><span>等你决定</span></div><div class="stat"><b>{{ runtimeProjectStats.pending_acceptance }}</b><span>待验收</span></div><div class="stat"><b>{{ runtimeProjectStats.recent_failed }}</b><span>最近失败</span></div></div>
        <div class="panel"><h3>可用环境</h3><p>项目可选择多个可用运行环境；任务运行时从其中选择一个环境，继承该环境的配置与资源 MCP 候选。敏感资源仍按任务授权。</p><label><input type="checkbox" checked> 主环境 · 默认</label><label><input type="checkbox" checked> 家庭实验室 · 可用</label><label><input type="checkbox"> 实验沙箱 · 可用</label><button data-test="manage-environments" @click="show('environments')">管理环境</button></div>
        <div class="board">
          <div v-for="status in ['待办','在跑','待验收','失败']" :key="status" class="board-col">
            <h3>{{ status }} <span>{{ tasks.filter((task) => task.status === status).length }}</span></h3>
            <button v-for="task in tasks.filter((task) => task.status === status)" :key="task.id" class="task-card" data-test="task-card" @click="openTask(task)"><b>{{ task.title }}</b><span>{{ task.meta }} · {{ task.id }}</span></button>
          </div>
        </div>
      </template>

      <template v-else-if="view === 'task'">
        <div class="page-head" data-test="view-task"><h2>{{ activeTask ? `任务 ${activeTask.id} · ${activeTask.title}` : '任务详情' }}</h2><span>项目 Foundry Core · 环境 主环境 · 配置 v12</span><span class="sp"></span><button data-test="close-task" @click="show('projects')">关闭抽屉</button></div>
        <div class="panel" data-test="task-context"><p>状态：{{ activeTask?.status ?? '失败' }}</p><p>约束：{{ activeTask?.meta ?? '仅 mac-mini · dsh' }}</p><p>验收：迁移幂等；测试全绿；写回失败原因</p><p v-if="activeTask?.fd_step">mdflow · {{ activeTask.fd_step }} · {{ activeTask.fd_review }} · Bugs {{ activeTask.fd_bugs }} · git {{ activeTask.fd_git_ref }}</p><p v-if="activeTask?.fd_report">报告 {{ activeTask.fd_report }}</p><h3>时间线 / 因果链</h3><p v-if="activeTask?.fd_events" data-test="task-events">{{ activeTask.fd_events }}</p><p>执行 #1 失败 · schema conflict</p><p>执行 #2 失败 · 同因：{{ activeTask?.why ?? '残留 worktree' }}</p><p>唯一操作面：换节点重派 / 改任务再跑 / 打开执行现场</p></div>
      </template>

      <template v-else-if="view === 'environments'">
        <div class="page-head" data-test="view-environments"><h2>环境</h2><span>最大管理项：节点 / 资源 MCP / 配置同步 · 接入边界 · 主环境</span><span class="sp"></span><button data-test="open-registry" @click="show('registry')">Agent 注册表</button><button data-test="copy-environment" @click="prepareEnvironmentCopy">复制当前环境</button><button data-test="new-environment" @click="openForm('environment')">＋ 新建环境</button></div>
        <div class="env-page">
          <aside class="env-list">
            <div class="rail-sec">环境</div>
            <button v-for="env in environments" :key="env.name" class="env-card" :class="{ on: env.name === environments[0].name }" @click="show('environments')"><span class="t"><span class="dot" :class="env.status === '在线' ? 'on' : 'off'"></span>{{ env.name }}</span><span class="d">{{ env.nodes }} 节点 · {{ env.agents }} Agent · {{ env.resourcesCount }} 资源</span><span class="v">{{ env.config }}</span></button>
          </aside>
          <div class="env-detail">
            <div class="panel env-section"><h3>从这里开始</h3><p>项目必须选择环境；当前不支持没有环境的项目。按顺序完成四步，环境就能承接项目任务。</p><div class="setup-steps"><div class="setup-step done"><div class="step-n">01 · 已完成</div><div class="step-t">创建环境</div><div class="step-d">当前：{{ currentEnvironment()?.name ?? '未创建' }}</div></div><div class="setup-step current"><div class="step-n">02 · 下一步</div><div class="step-t">接入节点</div><div class="step-d">生成准入令牌，节点主动外联</div></div><div class="setup-step"><div class="step-n">03 · 待配置</div><div class="step-t">登记资源 / MCP</div><div class="step-d">SSH / SQL / Redis / S3 / Files</div></div><div class="setup-step"><div class="step-n">04 · 待同步</div><div class="step-t">同步环境配置</div><div class="step-d">模型提供商 · 技能 · 规则 · 上下文</div></div></div><div class="env-toc"><button data-test="toc-agents" @click="message = '已定位到 Agent 可用性'">查看 Agent</button><button @click="initToken">去接入节点</button><button @click="openForm('resource')">去登记资源</button><button @click="syncConfig">去同步配置</button><button @click="show('registry')">查看 Agent 注册表</button></div></div>
            <div class="stat-row" data-test="env-stats">
              <div class="stat"><b>{{ runtimeNodes.filter((node) => node.status === '在线').length }}</b><span>在线节点</span></div>
              <div class="stat"><b>{{ runtimeNodes.reduce((sum, node) => sum + (node.agents || []).length, 0) }}</b><span>Agent</span></div>
              <div class="stat"><b>{{ currentEnvironment()?.resources?.length ?? 0 }}</b><span>资源 / MCP 候选</span></div>
              <div class="stat"><b>v{{ currentEnvironment()?.config_version ?? 1 }}</b><span>配置版本</span></div>
            </div>
            <div class="env-section"><div class="env-section-title"><h3>1 · Agent 可用性</h3><span>按节点查看哪些 Agent 能用，以及不能用的原因</span></div><div class="panel"><div class="panel-head"><h3>当前环境 Agent</h3><span class="sp"></span><button data-test="rescan-agents" @click="message = '已重新扫描'">重新扫描</button><button @click="show('registry')">Agent 注册表</button></div><p>Registry 元数据只说明可发现 / 可启动模板；这里只展示已发现的 Agent 和实测状态。2s initialize 握手决定最终可用性。</p><table class="tbl"><thead><tr><th>节点</th><th>状态</th><th>Agent</th><th>版本</th></tr></thead><tbody><template v-for="node in runtimeNodes" :key="node.name"><tr v-for="agent in node.agents" :key="`${node.name}-${agent.name}`"><td>{{ node.name }}</td><td>{{ node.status }}</td><td>{{ agent.name }}</td><td>{{ agent.status }}</td></tr></template><tr v-if="runtimeNodes.length === 0"><td>devbox</td><td>在线</td><td>opencode · dsh</td><td>v0.12.0</td></tr></tbody></table></div></div>
            <div class="env-section"><div class="env-section-title"><h3>2 · Agent 配置</h3><span>直接编辑模型提供商、技能、规则和上下文</span></div><div class="panel"><div class="panel-head"><h3>配置内容</h3><span class="sp"></span><button @click="openConfigCopy">从其他环境复制配置</button><button class="primary" data-test="sync-config" @click="syncConfig">同步到全部 Agent</button></div><p>这里不填抽象引用。每个清单都可以直接新增 / 编辑；同步后 node 把这些具体配置下发给当前环境的 Agent。</p><div class="config-grid"><div v-for="group in configGroups" :key="group.key" class="config-card"><div class="h"><span class="ico">{{ group.mark }}</span>{{ group.title }}<span class="sp"></span><button data-test="add-config" @click="addConfigItem(group)">＋ 添加</button></div><ul><li v-for="item in currentEnvironment()?.config?.[group.key] ?? []" :key="item.name"><span>{{ item.name }}</span><span class="meta">{{ item.secret ? 'secret-ref' : item.value }}</span></li></ul></div></div></div><div class="panel"><div class="sync-bar"><div><b>环境配置 v{{ currentEnvironment()?.config_version ?? 1 }}</b><span class="meta">当前版本 · 修改任一清单后生成新版本</span></div><span class="state">{{ currentEnvironment()?.sync_status ?? '待同步' }}</span></div><table class="tbl"><thead><tr><th>Agent</th><th>状态</th></tr></thead><tbody><tr><td>当前环境 Agent</td><td>{{ currentEnvironment()?.sync_status ?? '待同步' }}</td></tr></tbody></table></div></div>
            <div class="env-section"><div class="env-section-title"><h3>3 · 资源 / MCP 候选</h3><span>资源嵌在环境下；敏感资源仍按任务授权</span></div><div class="panel"><div class="panel-head"><h3>已登记资源</h3><span class="sp"></span><button data-test="new-resource" @click="openForm('resource')">＋ 新建资源</button></div><p>「作为 MCP」决定资源是否会暴露给 Agent；关闭后只保留人工连接入口。敏感资源即使作为 MCP，仍需任务授权。</p><table class="tbl"><thead><tr><th>资源</th><th>地址</th><th>作为 MCP</th><th>MCP 模式</th><th>授权</th></tr></thead><tbody><template v-for="environment in runtimeEnvironments" :key="environment.name"><tr v-for="resource in environment.resources" :key="resource.id"><td>{{ resource.name }}</td><td>{{ resource.address }}</td><td>{{ resource.mcp ? '是' : '否' }}</td><td>{{ resource.mode }}</td><td>任务授权</td></tr></template></tbody></table></div></div>
            <div class="env-section"><div class="env-section-title"><h3>4 · 节点与准入</h3><span>节点主动外联；Hub 不暴露入站端口</span></div><div class="panel"><h3>已连接节点</h3><table class="tbl"><thead><tr><th>节点</th><th>状态</th><th>Agent</th></tr></thead><tbody><tr v-for="node in runtimeNodes" :key="node.name"><td>{{ node.name }}</td><td>{{ node.status }}</td><td>{{ (node.agents || []).length }}</td></tr><tr v-if="runtimeNodes.length === 0"><td>devbox</td><td>在线</td><td>2</td></tr></tbody></table></div><div class="panel"><div class="panel-head"><h3>一次性准入令牌</h3><span class="sp"></span><button data-test="init-token" @click="initToken">＋ 初始化新令牌</button></div><p>节点首次接入使用；生成后可撤销。生成新令牌会使旧令牌立即失效。</p><table class="tbl"><thead><tr><th>令牌</th><th>状态</th><th>操作</th></tr></thead><tbody><tr v-for="token in runtimeTokens" :key="token.token"><td class="mono">{{ token.token }}</td><td>{{ token.revoked ? '已撤销' : token.used ? '已使用' : '有效' }}</td><td><button data-test="revoke-token" @click="revokeToken(token.token)">撤销</button></td></tr><tr v-if="runtimeTokens.length === 0"><td class="mono">fdjoin_9c2…</td><td>有效</td><td><button data-test="revoke-token" @click="message = '令牌已撤销'">撤销</button></td></tr></tbody></table></div></div>
            <div class="env-section"><div class="env-section-title"><h3>5 · Agent 来源</h3><span>通用 ACP 客户端 + Registry 元数据</span></div><div class="panel"><h3>Agent 注册表</h3><p>查看 Agent Client Protocol Registry 元数据与通用接入入口；Foundry 不为具体 agent 写适配逻辑。</p><button @click="show('registry')">打开 Agent 注册表</button></div></div>
          </div>
        </div>
      </template>

      <template v-else-if="view === 'registry'">
        <div class="page-head"><h2>Agent 注册表</h2><span>Agent Client Protocol Registry · 通用 ACP 客户端</span><span class="sp"></span><button @click="show('environments')">返回环境</button><button data-test="registry-scan" @click="scanRegistry">重新扫描</button><button data-test="registry-bin-open" @click="openForm('bin')">＋ 手填 bin</button></div>
        <div class="panel"><h3>Registry 元数据</h3><p>Foundry 只消费 id / name / version / license / icon / distribution / authMethods 等通用元数据；实际可用性由 node 启动后的 ACP initialize 握手决定。</p><table class="tbl"><thead><tr><th>Agent</th><th>版本</th><th>许可</th><th>分发</th><th>ACP 状态</th></tr></thead><tbody><tr v-for="row in runtimeRegistry" :key="row.id"><td>{{ row.name }}</td><td>{{ row.version }}</td><td>Apache-2.0</td><td>registry</td><td>{{ Array.isArray(row.authMethods) && row.authMethods.length ? '待握手' : '能用' }}</td></tr><tr v-if="runtimeRegistry.length === 0"><td>Amp</td><td>0.13.0</td><td>Apache-2.0</td><td>binary</td><td>能用</td></tr></tbody></table></div>
      </template>

      <template v-else-if="view === 'notifications'">
        <div class="page-head"><h2>通知</h2><span>审批 / 完成 / 失败 / 系统</span><span class="sp"></span><button data-test="read-all" @click="markAllRead">全部已读</button></div>
        <div class="panel"><h3>待处理</h3><div v-for="notice in noticeList" :key="notice.title" class="notice"><span class="chip">{{ notice.kind }}</span><div><b>{{ notice.title }}</b><span>{{ notice.meta }}</span><span class="meta" data-test="notice-context">{{ noticeContextText(notice.context) }}</span></div><button v-if="notice.taskId" data-test="notice-decide" @click="submitTaskDecision(notice, '审批')">审批</button><button v-if="notice.taskId" data-test="notice-reject" @click="submitTaskDecision(notice, '拒绝')">拒绝</button><button data-test="notice-open" @click="openNoticeTask(notice)">查看任务</button></div></div>
      </template>

      <template v-else-if="view === 'audit'">
        <div class="page-head"><h2>审计日志</h2><span>跨项目 / 节点 / 资源的统一操作留痕</span></div>
        <table class="tbl"><thead><tr><th>时间</th><th>对象</th><th>动作</th><th>来源</th><th>结果</th></tr></thead><tbody><tr v-for="row in runtimeAudit" :key="`${row.object}-${row.action}-${row.result}`"><td>刚刚</td><td>{{ row.object }}</td><td>{{ row.action }}</td><td>{{ row.source }}</td><td>{{ row.result }}</td></tr><tr v-if="runtimeAudit.length === 0"><td>2m ago</td><td>主环境配置 v12</td><td>同步到 Agent</td><td>环境页</td><td>成功</td></tr></tbody></table>
      </template>

      <template v-else-if="view === 'settings'">
        <div class="page-head"><h2>设置</h2><span>登录状态 / 节点准入 / 主题</span></div>
        <div class="panel"><h3>登录状态</h3><p>Web 会话有效 · token 剩余 14:32</p><button data-test="simulate-expired" @click="renewOpen = true">模拟 token 过期</button></div>
        <div class="panel"><h3>主题</h3><button @click="message = 'dark'">dark</button><button @click="message = 'eye'">eye</button><button @click="message = 'light'">light</button></div>
      </template>
    </section>

    <div v-if="drawerOpen" class="scrim" data-test="drawer-scrim" @click="drawerOpen = false"></div>
    <div class="mobile-topbar" data-test="mobile-topbar">
      <button class="mobile-rail-button" data-test="open-drawer" @click="drawerOpen = !drawerOpen">{{ drawerOpen ? '×' : '☰' }}</button>
      <button data-test="mobile-quick-environments" @click="show('environments'); drawerOpen = false">环境</button>
      <button data-test="mobile-quick-projects" @click="show('projects'); drawerOpen = false">项目</button>
      <button data-test="mobile-quick-sessions" @click="show('sessions'); drawerOpen = false">会话</button>
      <button data-test="mobile-quick-search" @click="commandOpen = true; drawerOpen = false">搜索</button>
    </div>
    <div v-if="commandOpen" class="dialog" data-test="command-dialog">
      <input v-model="commandText" data-test="command-input" placeholder="跳项目 / 找任务 / 开资源 / 新建" />
      <button v-for="item in commandItems()" :key="item.key" :data-test="`command-${item.key}`" @click="runCommand(item)">{{ item.main }} <small>{{ item.sub }}</small></button>
    </div>
    <div v-if="activeForm" class="dialog" data-test="form-dialog">
      <h3>{{ activeForm === 'session' ? '新建 Agent 会话' : activeForm === 'resource' ? `在「${formData.environment || currentEnvironment()?.name || environments[0]?.name}」中新建资源` : activeForm === 'task' ? '新建任务' : '新建' }}</h3>
      <input v-model="formData.name" data-test="form-name" :placeholder="activeForm === 'resource' ? '资源名称' : '名称'" />
      <template v-if="activeForm === 'resource'">
        <input v-model="resourceForm.name" data-test="resource-name" placeholder="资源名称" />
        <input v-model="resourceForm.address" data-test="resource-address" placeholder="地址" />
        <select v-model="resourceForm.kind" data-test="resource-kind"><option>SSH</option></select>
        <label class="check-row"><input v-model="resourceForm.mcp" type="checkbox" data-test="resource-mcp" />作为 MCP 暴露给 Agent</label>
        <label class="check-row"><input v-model="resourceForm.fd_sensitive" type="checkbox" data-test="resource-sensitive" />敏感资源，需任务授权</label>
        <input v-model="resourceForm.fd_task_grants" data-test="resource-grants" placeholder="授权任务 ID，逗号分隔" />
        <select v-model="resourceForm.mode" data-test="resource-mode"><option>只读</option><option>可写</option></select>
      </template>
      <select v-if="activeForm === 'session' || activeForm === 'tab'" v-model="formData.environment" data-test="form-environment"><option value="">自动选择环境</option><option v-for="environment in environments" :key="environment.name" :value="environment.name">{{ environment.name }}</option></select>
      <select v-if="activeForm === 'tab'" v-model="formData.kind" data-test="form-kind"><option>Agent</option><option>SSH</option><option>SQL</option><option>Redis</option><option>Files</option><option>S3</option></select>
      <select v-if="activeForm === 'session' || (activeForm === 'tab' && formData.kind === 'Agent')" v-model="formData.agent" data-test="form-agent"><option>自动选择</option><option>opencode</option><option>goose</option><option>dsh</option></select>
      <button data-test="form-cancel" @click="closeForm">取消</button><button class="primary" data-test="form-submit" @click="submitForm">{{ activeForm === 'environment' || activeForm === 'resource' ? '保存' : '创建' }}</button>
    </div>
    <div v-if="actionOpen" class="dialog" data-test="action-dialog"><h3>{{ actionTitle }}</h3><p>{{ actionNote }}</p><input v-if="actionTitle === '复制当前环境'" v-model="copyTarget" data-test="copy-name" placeholder="新环境名称" /><input v-if="actionTitle === '从其他环境复制配置'" v-model="copyTarget" data-test="copy-source" placeholder="源环境" /><button data-test="action-cancel" @click="closeAction()">取消</button><button class="primary" data-test="action-submit" @click="submitAction">确定</button></div>
    <div v-if="archiveConfirmOpen" class="dialog" data-test="archive-confirm"><h3>归档项目</h3><p>归档后项目不再出现在默认列表，历史任务和审计仍保留。</p><button @click="archiveConfirmOpen = false">取消</button><button class="danger" data-test="archive-submit" @click="archiveProject">确认归档</button></div>
    <div v-if="shortcutsOpen" class="dialog" data-test="shortcuts-dialog"><h3>快捷键</h3><p v-for="key in shortcutKeys" :key="key">{{ key }}</p></div>
    <div v-if="renewOpen" class="dialog" data-test="renew-dialog"><h3>登录已过期</h3><input v-model="renewPassword" type="password" data-test="renew-password" /><button data-test="renew-submit" @click="submitRenew">续期</button></div>
    <div v-if="logoutConfirmOpen" class="dialog" data-test="logout-confirm"><p>退出后会回到登录页</p><button data-test="logout-submit" @click="confirmLogout">确认退出</button></div>
    <div v-if="railMenu" class="ctx-scrim" data-test="rail-menu-scrim" @click="closeRailMenu" @contextmenu.prevent="closeRailMenu"></div>
    <div v-if="railMenu" class="ctx-menu on rail-context-menu" data-test="rail-context-menu" :style="{ left: `${railMenu.x}px`, top: `${railMenu.y}px` }" @click.stop>
      <button v-for="item in railMenuItems()" :key="item.key" :data-test="`rail-menu-${item.key}`" @click="runRailMenuAction(item.key)">{{ item.label }}</button>
    </div>
    <p v-if="message" class="message">{{ message }}</p>
  </main>
</template>
