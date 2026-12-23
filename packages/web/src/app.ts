import { computed, onMounted, onUnmounted, provide, reactive, ref, watch } from 'vue'
import {
  addRegistryBin,
  addResource,
  archiveProject as archiveProjectApi,
  copyEnvironment as copyEnvironmentApi,
  copyEnvironmentConfig,
  createEnvironment as createEnvironmentApi,
  createProject as createProjectApi,
  createSession as createSessionApi,
  createToken as createTokenApi,
  decideTask as decideTaskApi,
  getAuthState,
  type ApiError,
  grantResource as grantResourceApi,
  loadRuntimeData,
  logout as logoutApi,
  postAuth,
  readAllNotifications,
  requestRegistryScan,
  resourceAccess,
  resumeSession as resumeSessionApi,
  revokeToken as revokeTokenApi,
  syncEnvironment,
  updateEnvironmentConfig,
  updateResource as updateResourceApi,
  type AdmissionToken,
  type Environment,
  type Project,
  type ProjectOverview,
  type ProjectTask,
  type Resource,
  type RuntimeRegistry,
  type RuntimeSession,
} from './api'
import {
  pageRoutes,
  routeForCommand,
  shortcutKeys,
  formatTimestamp,
  validatePassword,
  type ViewName,
} from './model'
import { appContextKey } from './app-context'

export function useAppState() {

  type Scene = 'auth' | 'setup-password' | 'guide' | 'app'
  type AuthState = { needs_setup: boolean; authenticated: boolean }
  type NoticeContext = { step: string; review: string; bugs: string; report: string; gitRef: string }
  type Notice = { kind: string; title: string; meta: string; context: NoticeContext; taskId: string }
  type AgentSession = { title: string; context: string; agent: string; updated: string; node: string; kind?: string }
  type Pane = { id: number; tabs: AgentSession[]; active: number }

  const scene = ref<Scene>('auth')
  const authState = reactive<AuthState>({ needs_setup: false, authenticated: false })
  const view = ref<ViewName>('workspace')
  const password = ref('')
  const confirm = ref('')
  const setupStep = ref(0)
  const message = ref('')
  const toastVisible = ref(false)
  watch(message, (value) => {
    if (toastTimer) clearTimeout(toastTimer)
    toastVisible.value = value.length > 0
    if (value) toastTimer = setTimeout(() => { toastVisible.value = false }, 4000)
  })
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
  const runtimeSessions = ref<RuntimeSession[]>([])
  const runtimeRegistry = ref<RuntimeRegistry[]>([])
  const runtimeNotifications = ref<Array<{ kind: string; title: string; meta: string; read: boolean; context?: Partial<NoticeContext>; taskId?: string }>>([])
  const runtimeAudit = ref<Array<{ id: number; object: string; action: string; source: string; result: string; at: number }>>([])
  const runtimeEnvironments = ref<Environment[]>([])
  const runtimeProjects = ref<Project[]>([])
  const runtimeProjectStats = ref<ProjectOverview['stats']>({ running: 0, pending_decision: 0, pending_acceptance: 0, recent_failed: 0 })
  const runtimeTasks = ref<ProjectTask[]>([])
  const activeTask = ref<ProjectTask | null>(null)
  const paneMenu = ref<{ paneId: number; tabIndex: number } | null>(null)
  const paneMenuAnchor = ref({ left: '0px', right: 'auto', top: '0px', bottom: 'auto' })
  const sessionMenu = ref<{ session: AgentSession; index: number } | null>(null)
  let longPressTimer: ReturnType<typeof setTimeout> | null = null
  let toastTimer: ReturnType<typeof setTimeout> | null = null
  let chordKeys: string[] = []
  let chordTimer: ReturnType<typeof setTimeout> | null = null
  const runtimeTokens = ref<AdmissionToken[]>([])
  const formData = reactive({ name: '', kind: 'Agent', agent: '自动选择', environment: '' })
  const formTitles: Record<string, string> = { project: '新建项目', environment: '新建环境', bin: '手填 Agent bin', session: '新建 Agent 会话' }
  const resourceForm = reactive({ name: '', address: '', fd_kind: 'SSH', fd_username: '', fd_credential_ref: '', mcp: true, mode: '只读', fd_sensitive: false, fd_task_grants: '' })
  const resourceKinds = ['SSH', 'SQL', 'MySQL', 'Redis', 'S3', 'Files']
  const editingResource = ref<{ environment: string; id: number } | null>(null)

  function resourceIcon(resource: Resource): string {
    const kind = resource.fd_kind || 'SSH'
    if (kind === 'SQL' || kind === 'MySQL' || kind === 'Redis') return 'D'
    if (kind === 'S3') return 'S'
    if (kind === 'Files') return 'F'
    return '$'
  }
  const passwordVisible = reactive({ login: false, setup: false, confirm: false, renew: false })
  const railMenu = ref<{ type: string; label: string; x: number; y: number; environment?: string; resource?: Resource; project?: Project } | null>(null)
  const copySource = ref('')
  const copyTarget = ref('')
  const activeForm = ref('')
  const actionTitle = ref('')
  const actionNote = ref('')
  const actionOpen = ref(false)
  const archiveConfirmOpen = ref(false)
  const configGroups = [
    { key: 'providers' as const, mark: 'M', title: '模型提供商' },
    { key: 'skills' as const, mark: 'S', title: 'Skills 技能' },
    { key: 'rules' as const, mark: 'R', title: 'Rules / Instructions' },
    { key: 'context' as const, mark: 'C', title: 'Context 上下文' },
  ]
  const environments = computed<Environment[]>(() => runtimeEnvironments.value)
  const projects = computed(() => runtimeProjects.value)
  const tasks = computed(() => runtimeTasks.value)
  const sessions = ref<AgentSession[]>([])
  let paneSeq = 1
  const panes = ref<Pane[]>([{ id: paneSeq, tabs: [], active: 0 }])
  const activePaneId = ref(paneSeq)
  const selectedEnvironmentName = ref('')

  const noticeList = computed<Notice[]>(() => {
    const source = runtimeNotifications.value.map((item) => ({
      kind: item.kind,
      title: item.title,
      meta: item.meta,
      context: item.context ?? {},
      taskId: item.taskId ?? '',
    }))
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

  async function decideTask(taskId: string, title: string, decision: string): Promise<void> {
    const projectName = runtimeProjects.value[0]?.name ?? ''
    if (!projectName) {
      message.value = '请先创建项目'
      return
    }
    if (!await callApi(() => decideTaskApi(projectName, taskId, decision, title))) return
    message.value = `任务 ${taskId} ${decision}已记录`
    await loadRuntime()
  }

  async function submitTaskDecision(notice: Notice, decision: string): Promise<void> {
    await decideTask(notice.taskId, notice.title, decision)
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
      show(item.key as ViewName)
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
    try {
      const state = await getAuthState()
      authState.needs_setup = state.needs_setup
      authState.authenticated = state.authenticated
      if (state.needs_setup) scene.value = 'setup-password'
      else if (!state.authenticated) scene.value = 'auth'
      else {
        scene.value = 'app'
        await loadRuntime()
      }
    } catch {
      message.value = ''
      scene.value = 'auth'
    }
  }

  async function loadRuntime(): Promise<void> {
    try {
      const data = await loadRuntimeData()
      if (Array.isArray(data.nodes)) runtimeNodes.value = data.nodes
      if (Array.isArray(data.tokens)) runtimeTokens.value = data.tokens
      if (Array.isArray(data.registry)) runtimeRegistry.value = data.registry
      if (Array.isArray(data.notifications)) runtimeNotifications.value = data.notifications
      if (Array.isArray(data.audit)) runtimeAudit.value = data.audit
      if (Array.isArray(data.environments)) runtimeEnvironments.value = data.environments
      if (data.projects && typeof data.projects === 'object') {
        if (Array.isArray(data.projects.projects)) runtimeProjects.value = data.projects.projects
        if (data.projects.stats && typeof data.projects.stats === 'object') runtimeProjectStats.value = data.projects.stats
        if (Array.isArray(data.projects.tasks)) runtimeTasks.value = data.projects.tasks
      }
      if (Array.isArray(data.sessions)) runtimeSessions.value = data.sessions
      if (Array.isArray(data.sessions)) {
        sessions.value = data.sessions.map((item) => ({
          title: item.title,
          context: item.cwd || 'ACP 会话',
          agent: item.fd_agent || '自动选择',
          updated: item.fd_status || '未知',
          node: item.fd_node || '未知节点',
        }))
      }
      runtimeLoaded.value = true
    } catch (error) {
      message.value = errorMessage(error, '无法读取运行时数据')
    }
  }

  function errorMessage(error: unknown, fallback: string): string {
    if (typeof error !== 'object' || !error) return fallback
    const candidate = error as Partial<ApiError>
    const detail = typeof candidate.message === 'string' ? candidate.message.trim() : ''
    return typeof candidate.status === 'number' && detail ? detail : fallback
  }

  async function callAuth(path: '/api/auth/login' | '/api/auth/setup' | '/api/auth/renew', value: string, confirmValue = ''): Promise<boolean> {
    try {
      await postAuth(path, value, confirmValue)
      return true
    } catch (error) {
      message.value = `操作失败：${errorMessage(error, '请检查密码')}`
      return false
    }
  }

  async function submitLogin(): Promise<void> {
    message.value = ''
    if (!await callAuth('/api/auth/login', password.value)) return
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
    if (!await callAuth('/api/auth/setup', password.value, confirm.value)) return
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

  function setTheme(theme: string): void {
    document.documentElement.dataset.theme = theme
    message.value = `主题：${theme}`
  }

  function resetChord(): void {
    chordKeys = []
    if (chordTimer) clearTimeout(chordTimer)
    chordTimer = null
  }

  const chordCombos = [
    { keys: ['g', 'w'], command: 'g w' },
    { keys: ['g', 's'], command: 'g s' },
    { keys: ['g', 'p'], command: 'g p' },
    { keys: ['g', 'e'], command: 'g e' },
    { keys: ['g', 'n'], command: 'g n' },
    { keys: ['n', 'p'], command: 'n p' },
    { keys: ['n', 'e'], command: 'n e' },
    { keys: ['n', 'r'], command: 'n r' },
    { keys: ['r', 's', 's', 'h'], command: 'r ssh' },
    { keys: ['r', 's', 'q', 'l'], command: 'r sql' },
  ]

  function handleChord(key: string): boolean {
    const keys = [...chordKeys, key]
    const match = chordCombos.find((combo) => combo.keys.length === keys.length && combo.keys.every((item, index) => item === keys[index]))
    if (match) {
      const combo = match.command
      resetChord()
      const target = routeForCommand(combo)
      if (target) {
        show(target)
        return true
      }
      if (combo.startsWith('n ')) {
        openForm(combo === 'n p' ? 'project' : combo === 'n e' ? 'environment' : 'resource')
        return true
      }
      const wanted = combo === 'r ssh' ? ['SSH'] : ['SQL', 'MySQL']
      const environment = currentEnvironment()
      const resource = environment?.resources?.find((item) => wanted.includes(item.fd_kind || 'SSH'))
      if (resource && environment) openResourcePane(resource, environment.name)
      else message.value = `当前环境没有 ${combo === 'r ssh' ? 'SSH' : 'SQL'} 资源`
      return true
    }
    if (chordCombos.some((combo) => combo.keys.length > keys.length && keys.every((item, index) => combo.keys[index] === item))) {
      chordKeys = keys
      if (chordTimer) clearTimeout(chordTimer)
      chordTimer = setTimeout(resetChord, 1200)
      return true
    }
    resetChord()
    return false
  }

  function show(value: ViewName): void {
    closeSessionMenu()
    closePaneMenu()
    closeRailMenu()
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
    editingResource.value = null
    resourceForm.name = ''
    resourceForm.address = ''
    resourceForm.fd_kind = 'SSH'
    resourceForm.fd_username = ''
    resourceForm.fd_credential_ref = ''
    resourceForm.mcp = true
    resourceForm.mode = '只读'
    resourceForm.fd_sensitive = false
    resourceForm.fd_task_grants = ''
    activeForm.value = name
    moreOpen.value = false
  }

  function openResourceForm(environment: string, resource: Resource): void {
    openForm('resource')
    editingResource.value = { environment, id: resource.id }
    formData.environment = environment
    resourceForm.name = resource.name
    resourceForm.address = resource.address
    resourceForm.fd_kind = resource.fd_kind || 'SSH'
    resourceForm.fd_username = resource.fd_username || ''
    resourceForm.fd_credential_ref = resource.fd_credential_ref || ''
    resourceForm.mcp = resource.mcp
    resourceForm.mode = resource.mode
    resourceForm.fd_sensitive = resource.fd_sensitive ?? false
    resourceForm.fd_task_grants = resource.fd_task_grants ?? ''
  }

  function openTask(task: ProjectTask): void {
    activeTask.value = task
    show('task')
  }

  function closeForm(): void {
    activeForm.value = ''
  }

  function currentEnvironment(): Environment | undefined {
    return environments.value.find((item) => item.name === selectedEnvironmentName.value) ?? environments.value[0]
  }

  function selectEnvironment(name: string): void {
    selectedEnvironmentName.value = name
    show('environments')
  }

  const setupSteps = computed(() => {
    const items = [
      { title: '创建环境', detail: `当前：${currentEnvironment()?.name ?? '未创建'}`, done: environments.value.length > 0 },
      { title: '接入节点', detail: '生成准入令牌，节点主动外联', done: runtimeNodes.value.length > 0 },
      { title: '登记资源 / MCP', detail: 'SSH / SQL / Redis / S3 / Files', done: (currentEnvironment()?.resources?.length ?? 0) > 0 },
      { title: '同步环境配置', detail: '模型提供商 · 技能 · 规则 · 上下文', done: currentEnvironment()?.sync_status === '已同步' },
    ]
    const currentIndex = items.findIndex((item) => !item.done)
    return items.map((item, index) => ({
      ...item,
      state: item.done ? 'done' : index === currentIndex ? 'current' : '',
      label: item.done ? '已完成' : index === currentIndex ? '下一步' : '待完成',
    }))
  })

  async function callApi<T>(call: () => Promise<T | null>): Promise<T | null> {
    try {
      return await call()
    } catch (error) {
      message.value = `操作失败：${errorMessage(error, '未知错误')}`
      return null
    }
  }

  function syncRuntimeEnvironment(environment: unknown): void {
    if (!environment || typeof environment !== 'object') return
    const updated = environment as Environment
    if (typeof updated.name !== 'string' || !updated.name) return
    runtimeLoaded.value = true
    const index = runtimeEnvironments.value.findIndex((item) => item.name === updated.name)
    if (index >= 0) runtimeEnvironments.value[index] = updated
    else runtimeEnvironments.value.push(updated)
  }

  async function submitForm(): Promise<void> {
    const name = (activeForm.value === 'resource' ? resourceForm.name : formData.name).trim()
    if (!name) {
      message.value = '请先填写名称'
      return
    }
    if (activeForm.value === 'project') {
      const result = await callApi(() => createProjectApi(name, formData.environment || currentEnvironment()?.name || ''))
      if (!result) return
      const project = result as Project
      runtimeProjects.value = [...runtimeProjects.value, project]
      closeForm()
      message.value = `已创建：${name}`
      return
    }
    if (activeForm.value === 'bin') {
      const result = await callApi(() => addRegistryBin(name))
      if (!result) return
      await loadRuntime()
      closeForm()
      message.value = `已登记 bin：${name}`
      return
    }
    if (activeForm.value === 'environment') {
      const result = await callApi(() => createEnvironmentApi(name))
      if (!result) return
      syncRuntimeEnvironment(result)
      closeForm()
      message.value = `已创建环境：${name}`
      return
    }
    if (activeForm.value === 'resource') {
      const environment = formData.environment
        ? environments.value.find((item) => item.name === formData.environment)
        : currentEnvironment()
      if (!environment) {
        message.value = '请先创建环境'
        return
      }
      const result = editingResource.value
        ? await callApi(() => updateResourceApi(editingResource.value!.environment, editingResource.value!.id, resourceForm))
        : await callApi(() => addResource(environment.name, resourceForm))
      if (!result) return
      await loadRuntime()
      closeForm()
      message.value = `${editingResource.value ? '已更新' : '已创建'}：${name}`
      return
    }
    if (activeForm.value === 'session' || activeForm.value === 'tab') {
      const environment = formData.environment || currentEnvironment()?.name || '自动选择环境'
      const nodeName = runtimeNodes.value[0]?.name ?? ''
      if (activeForm.value === 'session') {
        if (!nodeName) {
          message.value = '请先接入节点'
          return
        }
        const result = await callApi(() => createSessionApi(name, nodeName, formData.agent === '自动选择' ? '' : formData.agent))
        if (!result) return
        await loadRuntime()
      }
      const session: AgentSession = {
        title: name,
        context: environment,
        agent: formData.kind === 'Agent' ? formData.agent : formData.kind,
        updated: '刚刚',
        node: nodeName || '本机',
        kind: formData.kind,
      }
      activePane.value.tabs.push(session)
      activePane.value.active = activePane.value.tabs.length - 1
      message.value = activeForm.value === 'session' ? `已创建：${name} · ${environment}` : `已打开标签：${name}`
      closeForm()
      return
    }
  }

  async function scanRegistry(): Promise<void> {
    const result = await callApi(() => requestRegistryScan())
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

  async function addConfigItem(group: { key: 'providers' | 'skills' | 'rules' | 'context'; title: string }): Promise<void> {
    const environment = currentEnvironment()
    if (!environment) {
      message.value = '请先创建环境'
      return
    }
    const config = environment.config ?? { providers: [], skills: [], rules: [], context: [] }
    const next = {
      providers: [...config.providers],
      skills: [...config.skills],
      rules: [...config.rules],
      context: [...config.context],
    }
    next[group.key].push({ name: `${group.title} 新项`, value: '', secret: false })
    const result = await callApi(() => updateEnvironmentConfig(environment.name, next))
    if (!result) return
    syncRuntimeEnvironment(result)
    message.value = `已添加${group.title}`
  }

  function prepareEnvironmentCopy(): void {
    const environment = currentEnvironment()
    if (!environment) {
      message.value = '请先创建环境'
      return
    }
    copySource.value = environment.name
    copyTarget.value = `${copySource.value}-副本`
    actionTitle.value = '复制当前环境'
    actionNote.value = '一次性快照 · 非引用 / 非继承'
    actionOpen.value = true
  }

  async function copyEnvironment(): Promise<void> {
    const source = copySource.value || currentEnvironment()?.name || ''
    const name = copyTarget.value.trim()
    if (!name) {
      message.value = '请输入新环境名称'
      return
    }
    const result = await callApi(() => copyEnvironmentApi(source, name))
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
    const result = await callApi(() => syncEnvironment(environment.name))
    if (!result) return
    syncRuntimeEnvironment(result)
    message.value = `配置已同步：${(result as Environment)?.name ?? environment.name}`
  }

  async function initToken(): Promise<void> {
    const result = await callApi(() => createTokenApi())
    if (!result) return
    await loadRuntime()
    message.value = '已初始化新令牌，旧令牌已失效'
  }

  async function revokeToken(token: string): Promise<void> {
    const result = await callApi(() => revokeTokenApi(token))
    if (!result) return
    await loadRuntime()
    message.value = '令牌已撤销'
  }

  async function copyConfig(source: string): Promise<void> {
    const environment = currentEnvironment()
    if (!environment) {
      message.value = '请先创建环境'
      closeAction()
      return
    }
    const result = await callApi(() => copyEnvironmentConfig(environment.name, source))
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
    if (runtimeLoaded.value) {
      const matched = runtimeSessions.value.find((item) => item.id === session.title || item.title === session.title)
      if (matched) {
        void callApi(() => resumeSessionApi(matched.id, session.node, session.agent)).then((result) => {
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

  function openResourcePane(resource: Resource, environment: string): void {
    const kind = resource.fd_kind || 'SSH'
    const session: AgentSession = {
      title: resource.name,
      context: resource.address,
      agent: kind,
      updated: '刚刚',
      node: environment,
      kind,
    }
    const pane = activePane.value
    const index = pane.tabs.length === 0 ? 0 : pane.active + 1
    pane.tabs.splice(index, 0, session)
    pane.active = index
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
    if (key === 'clone-resource' && resource && environment) {
      const payload = {
        name: `${resource.name} 副本`,
        address: resource.address,
        fd_kind: resource.fd_kind || 'SSH',
        fd_username: resource.fd_username || '',
        fd_credential_ref: resource.fd_credential_ref || '',
        mcp: resource.mcp,
        mode: resource.mode,
        fd_sensitive: resource.fd_sensitive ?? false,
        fd_task_grants: resource.fd_task_grants ?? '',
      }
      const result = await callApi(() => addResource(environment, payload))
      if (result) {
        await loadRuntime()
        message.value = `已克隆：${payload.name}`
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
      if (key === 'edit-resource') {
        openResourceForm(environment, resource)
        return
      }
      if (key === 'remove-resource') {
        actionTitle.value = `从「${environment}」移除资源`
        actionNote.value = `${resource.name} 将从资源列表移除。`
        actionOpen.value = true
        return
      }
      const payload = {
        name: resource.name,
        address: resource.address,
        fd_kind: resource.fd_kind || 'SSH',
        fd_username: resource.fd_username || '',
        fd_credential_ref: resource.fd_credential_ref || '',
        mcp: key === 'toggle-mcp' ? !resource.mcp : resource.mcp,
        mode: key === 'toggle-mode' ? (resource.mode === '只读' ? '可写' : '只读') : resource.mode,
        fd_sensitive: resource.fd_sensitive ?? false,
        fd_task_grants: resource.fd_task_grants ?? '',
      }
      const result = await callApi(() => updateResourceApi(environment, resource.id, payload))
      if (result) {
        await loadRuntime()
        message.value = `已更新：${resource.name}`
      }
      return
    }
    if (resource && environment && key === 'open-resource') {
      openResourcePane(resource, environment)
      return
    }
    if (resource && environment && key === 'view-grants') {
      const taskId = resource.fd_task_grants?.split(',')[0]?.trim() || ''
      void callApi(() => resourceAccess(environment, resource.id, taskId)).then((access) => {
        actionTitle.value = `查看授权 · ${resource.name}`
        actionNote.value = access && typeof access === 'object' && 'allowed' in access
          ? `授权任务：${taskId || '无'} · 访问：${(access as { allowed: boolean }).allowed ? '允许' : '拒绝'}`
          : `授权任务：${resource.fd_task_grants || '未授权'}`
        actionOpen.value = true
      })
      return
    }
    if (resource && environment && key === 'grant-resource') {
      const result = await callApi(() => grantResourceApi(environment, resource.id, resource.fd_task_grants?.split(',')[0]?.trim() || '#42'))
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

  function closePaneTab(pane: Pane, index: number): void {
    if (pane.tabs.length <= 1) return
    pane.tabs.splice(index, 1)
    if (pane.active >= pane.tabs.length) pane.active = pane.tabs.length - 1
    closePaneMenu()
  }

  function closePaneTabsRight(pane: Pane, index: number): void {
    pane.tabs.splice(index + 1)
    if (pane.active > index) pane.active = index
    closePaneMenu()
  }

  function closePaneTabsOthers(pane: Pane, index: number): void {
    pane.tabs = [pane.tabs[index]]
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
    panes.value = panes.value.filter((pane) => pane.id !== id)
    if (activePaneId.value === id) activePaneId.value = panes.value[0]?.id ?? activePaneId.value
  }

  function onGlobalKeydown(event: KeyboardEvent): void {
    if (event.key === 'Escape') {
      resetChord()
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
      railMenu.value = null
      return
    }
    const target = event.target as HTMLElement | null
    const typing = target?.tagName === 'INPUT' || target?.tagName === 'TEXTAREA' || target?.tagName === 'SELECT'
    if (typing) {
      resetChord()
      return
    }
    if (event.key === '?') {
      shortcutsOpen.value = true
      return
    }
    if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') {
      commandOpen.value = true
      return
    }
    if (event.metaKey || event.ctrlKey || event.altKey) return
    if (event.key.length === 1) handleChord(event.key.toLowerCase())
  }

  async function submitRenew(): Promise<void> {
    if (!await callAuth('/api/auth/renew', renewPassword.value)) return
    renewOpen.value = false
    renewPassword.value = ''
    message.value = '会话已续期'
  }

  function deferRenew(): void {
    renewOpen.value = false
    renewPassword.value = ''
    scene.value = 'auth'
  }

  async function confirmLogout(): Promise<void> {
    await logoutApi()
    authState.authenticated = false
    logoutConfirmOpen.value = false
    scene.value = 'auth'
  }

  async function markAllRead(): Promise<void> {
    const result = await callApi(() => readAllNotifications())
    if (!result) return
    await loadRuntime()
  }

  async function archiveProject(): Promise<void> {
    const target = projects.value[0]
    if (!target) {
      archiveConfirmOpen.value = false
      message.value = '没有可归档的项目'
      return
    }
    const result = await callApi(() => archiveProjectApi(target.name))
    if (!result) return
    await loadRuntime()
    archiveConfirmOpen.value = false
    message.value = `项目已归档：${target.name}`
  }

  watch(() => view.value, (next) => {
    if (next === 'notifications' || next === 'audit' || next === 'environments' || next === 'registry' || next === 'projects') {
      void loadRuntime()
    }
  })

  onMounted(() => {
    void loadAuth()
    window.addEventListener('keydown', onGlobalKeydown)
  })
  onUnmounted(() => window.removeEventListener('keydown', onGlobalKeydown))

  const state = {
    shortcutKeys,
    formatTimestamp,
    scene,
    view,
    password,
    confirm,
    setupStep,
    message,
    toastVisible,
    sqlEditor,
    activeSavedQuery,
    drawerOpen,
    moreOpen,
    shortcutsOpen,
    renewOpen,
    logoutConfirmOpen,
    commandOpen,
    commandText,
    renewPassword,
    contextExpanded,
    runtimeNodes,
    runtimeRegistry,
    runtimeAudit,
    runtimeEnvironments,
    runtimeProjectStats,
    activeTask,
    paneMenu,
    paneMenuAnchor,
    sessionMenu,
    runtimeTokens,
    formData,
    formTitles,
    resourceForm,
    resourceKinds,
    editingResource,
    resourceIcon,
    passwordVisible,
    railMenu,
    copyTarget,
    activeForm,
    actionTitle,
    actionNote,
    actionOpen,
    archiveConfirmOpen,
    configGroups,
    environments,
    projects,
    tasks,
    sessions,
    panes,
    selectedEnvironmentName,
    noticeList,
    noticeContextText,
    openNoticeTask,
    decideTask,
    submitTaskDecision,
    activeTab,
    commandItems,
    runCommand,
    submitLogin,
    submitSetup,
    openGuideStep,
    completeGuideStep,
    setTheme,
    show,
    openForm,
    openTask,
    closeForm,
    currentEnvironment,
    selectEnvironment,
    setupSteps,
    submitForm,
    scanRegistry,
    runReadOnlySql,
    sendSshKey,
    closeAction,
    submitAction,
    addConfigItem,
    prepareEnvironmentCopy,
    syncConfig,
    initToken,
    revokeToken,
    openConfigCopy,
    openSession,
    openSessionMenu,
    closeSessionMenu,
    startLongPress,
    cancelLongPress,
    openSessionMenuLongPress,
    openPaneMenu,
    closePaneMenu,
    openRailMenu,
    closeRailMenu,
    railMenuItems,
    openResourcePane,
    runRailMenuAction,
    closePaneTab,
    closePaneTabsRight,
    closePaneTabsOthers,
    copyPaneTabTitle,
    addPane,
    closePane,
    submitRenew,
    deferRenew,
    confirmLogout,
    markAllRead,
    archiveProject,
  }
  provide(appContextKey, state)
  return state
}
