import { computed, onMounted, onUnmounted, provide, reactive, ref, watch } from 'vue'
import {
  addRegistryBin,
  addResource,
  archiveProject as archiveProjectApi,
  deleteProject as deleteProjectApi,
  deleteEnvironment as deleteEnvironmentApi,
  copyEnvironment as copyEnvironmentApi,
  copyEnvironmentConfig,
  createEnvironment as createEnvironmentApi,
  createProject as createProjectApi,
  createSession as createSessionApi,
  createTask as createTaskApi,
  createToken as createTokenApi,
  decideTask as decideTaskApi,
  getAuthState,
  type ApiError,
  type AuthPath,
  grantResource as grantResourceApi,
  loadRuntimeData,
  logout as logoutApi,
  postAuth,
  readAllNotifications,
  removeResource as removeResourceApi,
  renameProject as renameProjectApi,
  requestRegistryScan,
  resourceAccess,
  resumeSession as resumeSessionApi,
  revokeToken as revokeTokenApi,
  syncEnvironment,
  taskAction as taskActionApi,
  updateEnvironmentConfig,
  updateResource as updateResourceApi,
  type AdmissionToken,
  type AuditRecord,
  type Environment,
  type Notification,
  type Project,
  type ProjectOverview,
  type ProjectTask,
  type Resource,
  type RuntimeNode,
  type RuntimeRegistry,
  type RuntimeSession,
} from './api'
import {
  pageRoutes,
  routeForCommand,
  shortcutKeys,
  formatTimestamp,
  validatePassword,
  firstGrant,
  type ViewName,
} from './model'
import { appContextKey } from './app-context'

export function useAppState() {

  type Scene = 'auth' | 'setup-password' | 'guide' | 'app'
  type AuthState = { needs_setup: boolean; authenticated: boolean }
  type NoticeContext = { step: string; review: string; bugs: string; report: string; gitRef: string }
  type Notice = { id: number; kind: string; title: string; meta: string; read: boolean; context: NoticeContext; taskId: string }
  type AgentSession = { title: string; context: string; agent: string; status: string; node: string; kind?: string }
  type Pane = { id: number; tabs: AgentSession[]; active: number }

  const scene = ref<Scene>('auth')
  const authState = reactive<AuthState>({ needs_setup: false, authenticated: false })
  const view = ref<ViewName>('workspace')
  const password = ref('')
  const confirm = ref('')
  const setupStep = ref(0)
  // The toast is keyed by a sequence number, not by the text: repeating the
  // same message (e.g. submitting the same failing form twice) must re-show it
  // and restart its timer.
  const toast = reactive({ text: '', kind: 'info' as 'info' | 'error', seq: 0 })
  const message = computed({
    get: () => toast.text,
    set: (value: string) => {
      toast.text = value
      toast.kind = 'info'
      toast.seq += 1
    },
  })
  const toastKind = computed(() => toast.kind)
  const toastVisible = ref(false)
  watch(() => toast.seq, () => {
    if (toastTimer) clearTimeout(toastTimer)
    toastVisible.value = toast.text.length > 0
    if (toast.text) toastTimer = setTimeout(() => { toastVisible.value = false }, 4000)
  })
  function showError(text: string): void {
    toast.text = text
    toast.kind = 'error'
    toast.seq += 1
  }
  const sqlEditor = ref("select id, title, status\nfrom tasks\nwhere status in ('running', 'failed')\norder by updated_at desc limit 20;")
  const activeSavedQuery = ref('在线任务状态')
  const drawerOpen = ref(false)
  const railOpen = ref(false)
  const moreOpen = ref(false)
  const shortcutsOpen = ref(false)
  const renewOpen = ref(false)
  const logoutConfirmOpen = ref(false)
  const commandOpen = ref(false)
  const commandText = ref('')
  const renewPassword = ref('')
  const contextExpanded = ref(false)
  const runtimeLoaded = ref(false)
  const runtimeNodes = ref<RuntimeNode[]>([])
  const runtimeSessions = ref<RuntimeSession[]>([])
  const runtimeRegistry = ref<RuntimeRegistry[]>([])
  const runtimeNotifications = ref<Notification[]>([])
  const runtimeAudit = ref<AuditRecord[]>([])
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
  const freshToken = ref('')
  const formData = reactive({ name: '', kind: 'Agent', agent: '自动选择', environment: '', purpose: '', admission: '一次性令牌', project: '', meta: '', acceptance: '' })
  const formTitles: Record<string, string> = { project: '新建项目', environment: '新建环境', bin: '手填 Agent bin', session: '新建 Agent 会话', task: '新建任务' }
  const taskActionOpen = ref(false)
  const taskActionKind = ref('')
  const taskActionForm = reactive({ node: '', meta: '', acceptance: '' })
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
  const archiveTarget = ref<Project | null>(null)
  const deleteConfirmOpen = ref(false)
  const deleteTarget = ref<{ kind: 'project' | 'environment'; name: string } | null>(null)
  const actionKind = ref('')
  const actionInput = ref('')
  const pendingResource = ref<{ environment: string; resource: Resource } | null>(null)
  const pendingProject = ref<Project | null>(null)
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
  // The project the user drilled into from the rail; empty means the all-projects view.
  const selectedProjectName = ref('')

  const noticeList = computed<Notice[]>(() => {
    const source = runtimeNotifications.value.map((item) => ({
      id: item.id,
      kind: item.kind,
      title: item.title,
      meta: item.meta,
      read: item.read,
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
    // The task's own project owns the decision; only legacy tasks without one
    // fall back to the first project.
    const projectName = tasks.value.find((task) => task.id === taskId)?.project || runtimeProjects.value[0]?.name || ''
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
      .map((task) => ({ key: `task-${task.id.replace('#', '')}`, main: `任务 ${task.id} · ${task.title}`, sub: `${task.project || '未归属项目'} · ${task.status}`, keyHint: '打开' }))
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
      if (Array.isArray(data.sessions)) {
        runtimeSessions.value = data.sessions
        sessions.value = data.sessions.map((item) => ({
          title: item.title,
          context: item.cwd || 'ACP 会话',
          agent: item.fd_agent || '自动选择',
          status: item.fd_status || '未知',
          node: item.fd_node || '未知节点',
        }))
      }
      runtimeLoaded.value = true
    } catch (error) {
      showError(errorMessage(error, '无法读取运行时数据'))
    }
  }

  function errorMessage(error: unknown, fallback: string): string {
    if (typeof error !== 'object' || !error) return fallback
    const candidate = error as Partial<ApiError>
    const detail = typeof candidate.message === 'string' ? candidate.message.trim() : ''
    return typeof candidate.status === 'number' && detail ? detail : fallback
  }

  async function callAuth(path: AuthPath, value: string, confirmValue = ''): Promise<boolean> {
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
    // The task detail is a drawer over the page, never a page of its own.
    view.value = value === 'task' ? 'projects' : value
    drawerOpen.value = value === 'task' && activeTask.value !== null
    railOpen.value = false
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
    formData.purpose = ''
    formData.admission = '一次性令牌'
    formData.project = selectedProjectName.value || runtimeProjects.value[0]?.name || ''
    formData.meta = ''
    formData.acceptance = ''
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
    drawerOpen.value = true
  }

  function closeTask(): void {
    drawerOpen.value = false
    taskActionOpen.value = false
  }

  function openTaskAction(kind: string): void {
    if (!activeTask.value) return
    taskActionKind.value = kind
    taskActionForm.node = ''
    taskActionForm.meta = activeTask.value.meta
    taskActionForm.acceptance = activeTask.value.fd_acceptance ?? ''
    taskActionOpen.value = true
  }

  async function applyTaskAction(
    kind: string,
    values: { node?: string; meta?: string; acceptance?: string } = {},
  ): Promise<void> {
    const task = activeTask.value
    if (!task) return
    // Actions go to the task's own project, never to whichever project happens
    // to be first in the list.
    const projectName = task.project || runtimeProjects.value[0]?.name || ''
    if (!projectName) {
      message.value = '请先创建项目'
      return
    }
    const result = await callApi(() => taskActionApi(projectName, task.id, kind, values))
    if (!result) return
    activeTask.value = result
    taskActionOpen.value = false
    message.value = `任务 ${task.id}：${kind}`
    await loadRuntime()
  }

  async function submitTaskAction(): Promise<void> {
    if (taskActionKind.value === '换节点重派') {
      if (!taskActionForm.node.trim()) {
        message.value = '请填写节点'
        return
      }
      await applyTaskAction('换节点重派', { node: taskActionForm.node.trim() })
      return
    }
    await applyTaskAction('改任务再跑', { meta: taskActionForm.meta, acceptance: taskActionForm.acceptance })
  }

  /// Task ids are tokens like `#42`: match them only on token boundaries so
  /// `#42` does not claim a session titled `讨论 #421`.
  function mentionsTask(title: string, id: string): boolean {
    return title.split(/[^#\w]+/).includes(id)
  }

  /// The execution site of a task is its agent session; when none is known the
  /// workspace is still the honest landing place, with a note saying so.
  function openTaskSite(): void {
    const task = activeTask.value
    if (!task) return
    const session = sessions.value.find(
      (item) => item.title === task.title || mentionsTask(item.title, task.id),
    )
    if (session) {
      openSession(session)
      return
    }
    show('workspace')
    message.value = `任务 ${task.id} 暂无会话记录，已打开工作区`
  }

  function closeForm(): void {
    activeForm.value = ''
  }

  function currentEnvironment(): Environment | undefined {
    return environments.value.find((item) => item.name === selectedEnvironmentName.value) ?? environments.value[0]
  }

  /// An environment is reachable while at least one of its nodes is online;
  /// the Hub environment itself carries no status field.
  function environmentOnline(environment: Environment): boolean {
    return (environment.nodes || []).some((name) =>
      runtimeNodes.value.some((node) => node.name === name && node.status === '在线'),
    )
  }

  function selectEnvironment(name: string): void {
    selectedEnvironmentName.value = name
    show('environments')
  }

  function openProject(name: string): void {
    selectedProjectName.value = name
    show('projects')
  }

  function openProjects(): void {
    selectedProjectName.value = ''
    show('projects')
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
      showError(`操作失败：${errorMessage(error, '未知错误')}`)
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
      try {
        const result = await createEnvironmentApi(name, formData.purpose.trim(), formData.admission)
        syncRuntimeEnvironment(result)
        closeForm()
        message.value = `已创建环境：${name}`
      } catch (error) {
        showError(`操作失败：${errorMessage(error, '未知错误')}`)
        // The Hub may already hold this environment (created elsewhere); reload
        // so the one the error is about becomes visible instead of staying hidden.
        await loadRuntime()
      }
      return
    }
    if (activeForm.value === 'resource') {
      // Resources belong to the environment the user is working in; the form is
      // only opened from that environment, so it never asks them to pick again.
      const environment = currentEnvironment()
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
    if (activeForm.value === 'task') {
      const projectName = formData.project || runtimeProjects.value[0]?.name || ''
      if (!projectName) {
        message.value = '请先创建项目'
        return
      }
      const result = await callApi(() => createTaskApi(projectName, name, formData.meta.trim(), formData.acceptance.trim()))
      if (!result) return
      await loadRuntime()
      const task = result as ProjectTask
      activeTask.value = task
      closeForm()
      drawerOpen.value = true
      message.value = `已创建任务：${task.id}`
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
        status: '已打开',
        node: nodeName || '本机',
        kind: formData.kind,
      }
      activePane.value.tabs.push(session)
      activePane.value.active = activePane.value.tabs.length - 1
      message.value = activeForm.value === 'session' ? `已提交：${name} · ${environment}` : `已打开标签：${name}`
      closeForm()
      return
    }
  }

  async function submitFormAndOpen(): Promise<void> {
    await submitForm()
    if (!activeForm.value) show('workspace')
  }

  async function scanRegistry(): Promise<void> {
    const result = await callApi(() => requestRegistryScan())
    if (!result) return
    message.value = 'Registry 重新扫描已触发'
  }

  function runReadOnlySql(sql: string): string {
    if (!sql.trim()) return '没有可运行的查询'
    // No SQL resource MCP is connected in this prototype, so the run button
    // states the read-only guard instead of pretending the query executed.
    return '只读查询：仅允许 SELECT / SHOW / EXPLAIN；DELETE / UPDATE / DROP 等多语句与写操作被拒绝'
  }

  function sendSshKey(key: string): void {
    message.value = `已发送按键：${key}`
  }

  function openAction(kind: string, title: string, note: string, input = ''): void {
    actionKind.value = kind
    actionTitle.value = title
    actionNote.value = note
    actionInput.value = input
    actionOpen.value = true
  }

  function closeAction(): void {
    actionOpen.value = false
  }

  function submitAction(): void {
    if (actionKind.value === 'copy-environment') void copyEnvironment()
    else if (actionKind.value === 'copy-config') void copyConfig(copyTarget.value)
    else if (actionKind.value === 'remove-resource') void removePendingResource()
    else if (actionKind.value === 'rename-project') void renamePendingProject()
    else if (actionKind.value === 'grant-resource') void grantPendingResource()
    // Information dialogs have nothing to submit; OK closes them.
    else actionOpen.value = false
  }

  async function grantPendingResource(): Promise<void> {
    const pending = pendingResource.value
    if (!pending) return
    const taskId = actionInput.value.trim()
    if (!taskId) {
      message.value = '请输入任务 ID'
      return
    }
    const result = await callApi(() => grantResourceApi(pending.environment, pending.resource.id, taskId))
    if (!result) return
    await loadRuntime()
    actionOpen.value = false
    message.value = `已登记任务授权：${pending.resource.name}`
  }

  async function removePendingResource(): Promise<void> {
    const pending = pendingResource.value
    if (!pending) return
    const result = await callApi(() => removeResourceApi(pending.environment, pending.resource.id))
    if (!result) return
    await loadRuntime()
    actionOpen.value = false
    message.value = `已移除：${pending.resource.name}`
  }

  async function renamePendingProject(): Promise<void> {
    const target = pendingProject.value
    if (!target) return
    const next = actionInput.value.trim()
    if (!next) {
      message.value = '请输入项目名称'
      return
    }
    const result = await callApi(() => renameProjectApi(target.name, next))
    if (!result) return
    await loadRuntime()
    actionOpen.value = false
    message.value = `项目已重命名：${next}`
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
    openAction('copy-environment', '复制当前环境', '一次性快照 · 非引用 / 非继承')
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
    message.value = `配置已下发，等待节点确认：${(result as Environment)?.name ?? environment.name}`
  }

  async function initToken(): Promise<void> {
    const result = await callApi(() => createTokenApi())
    if (!result) return
    freshToken.value = result.token
    await loadRuntime()
    message.value = '已生成新令牌，旧令牌仍需手动撤销'
  }

  async function revokeToken(id: number): Promise<void> {
    const result = await callApi(() => revokeTokenApi(id))
    if (!result) return
    freshToken.value = ''
    await loadRuntime()
    message.value = '令牌已撤销'
  }

  async function copyAdmissionPrompt(): Promise<void> {
    try {
      await navigator.clipboard.writeText(admissionPrompt.value)
      message.value = '已复制接入提示词'
    } catch {
      showError('复制失败，请手动选择提示词文本')
    }
  }

  const admissionPrompt = computed(() => {
    if (!freshToken.value) return ''
    return `请把一台电脑接入 Foundry Hub：
1. 取得 fdnode（与本 Hub 同一版本，节点程序不在此页面代装）：
   - 在本仓库构建：cargo build -p fdnode --release，产物 target/release/fdnode
   - 或使用运维提供的 fdnode 二进制 / 容器镜像，并给它一个持久化数据目录
2. 在节点机器上启动（容器则用 -e 传同样的变量，并把数据目录挂成卷）：
   FDHUB_URL=${window.location.origin}
   FDJOIN_TOKEN=${freshToken.value}
   FDNODE_NAME=<节点名>
   FDNODE_DATA_DIR=data/node ./fdnode
3. 节点会主动外联 Hub；权限确认只在本机应答，不经 Hub 中转。
4. 需要常驻时用 systemd / launchd / 计划任务托管进程；升级时替换二进制并重启。`
  })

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
    const source = names[1] ?? names[0] ?? '主环境'
    copyTarget.value = source
    openAction('copy-config', '从其他环境复制配置', names.length > 1 ? `源环境：${source}` : '请先创建另一个环境')
  }

  function openSession(session: AgentSession, newPane = false): void {
    // Resuming an already-running ACP session would start it a second time on
    // the node; an open tab is just focused instead.
    const alreadyOpen = panes.value.some((pane) => pane.tabs.some((tab) => tab.title === session.title))
    if (!newPane) {
      const existing = panes.value.find((pane) => pane.tabs.some((tab) => tab.title === session.title))
      if (existing) {
        activePaneId.value = existing.id
        existing.active = existing.tabs.findIndex((tab) => tab.title === session.title)
        show('workspace')
        return
      }
    }
    if (!alreadyOpen && runtimeLoaded.value) {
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

  function startLongPress(action: () => void): void {
    cancelLongPress()
    longPressTimer = setTimeout(() => {
      action()
      longPressTimer = null
    }, 420)
  }

  function cancelLongPress(): void {
    if (!longPressTimer) return
    clearTimeout(longPressTimer)
    longPressTimer = null
  }

  function openSessionMenuLongPress(session: AgentSession, index: number): void {
    startLongPress(() => openSessionMenu(session, index))
  }

  function openPaneMenu(paneId: number, tabIndex: number, event: MouseEvent | Element): void {
    paneMenu.value = { paneId, tabIndex }
    sessionMenu.value = null
    railMenu.value = null
    let x: number
    let y: number
    if (event instanceof MouseEvent) {
      x = event.clientX
      y = event.clientY
    } else {
      const rect = event.getBoundingClientRect()
      x = rect.left
      y = rect.bottom
    }
    const right = window.innerWidth - x
    const bottom = window.innerHeight - y
    paneMenuAnchor.value = { left: right < 240 ? `auto` : `${x}px`, right: right < 240 ? `${right}px` : `auto`, top: bottom < 240 ? `auto` : `${y}px`, bottom: bottom < 240 ? `${bottom}px` : `auto` }
  }

  function openPaneMenuLongPress(paneId: number, tabIndex: number, event: Event): void {
    const target = event.currentTarget as Element
    startLongPress(() => openPaneMenu(paneId, tabIndex, target))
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
    if (menu.type === 'environment') return [{ key: 'open-environment', label: '打开环境' }, { key: 'sync-config', label: '同步配置' }, { key: 'init-token', label: '生成准入令牌' }, { key: 'delete-environment', label: '删除环境' }]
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
    if (menu.type === 'project') return [{ key: 'open-project', label: '打开项目' }, { key: 'rename-project', label: '重命名' }, { key: 'archive-project', label: '归档' }, { key: 'delete-project', label: '删除项目' }]
    if (menu.type === 'session-root') return [{ key: 'new-session', label: '新 Agent 会话' }, { key: 'open-workspace', label: '打开工作区' }]
    return [{ key: 'open-command', label: '打开命令面板' }]
  }

  function openResourcePane(resource: Resource, environment: string): void {
    const kind = resource.fd_kind || 'SSH'
    const session: AgentSession = {
      title: resource.name,
      context: resource.address,
      agent: kind,
      status: '已打开',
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
        pendingResource.value = { environment, resource }
        openAction('remove-resource', `从「${environment}」移除资源`, `${resource.name} 将从资源列表移除。`)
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
      const taskId = firstGrant(resource.fd_task_grants)
      void callApi(() => resourceAccess(environment, resource.id, taskId)).then((access) => {
        openAction(
          'view-grants',
          `查看授权 · ${resource.name}`,
          access && typeof access === 'object' && 'allowed' in access
            ? `授权任务：${taskId || '无'} · 访问：${(access as { allowed: boolean }).allowed ? '允许' : '拒绝'}`
            : `授权任务：${resource.fd_task_grants || '未授权'}`,
        )
      })
      return
    }
    if (resource && environment && key === 'grant-resource') {
      pendingResource.value = { environment, resource }
      const existing = firstGrant(resource.fd_task_grants) || tasks.value[0]?.id || ''
      openAction('grant-resource', `登记任务授权 · ${resource.name}`, '填写已存在的任务 ID；授权只对该任务生效。', existing)
      return
    }
    if (key === 'rename-project' && menu.project) {
      pendingProject.value = menu.project
      openAction('rename-project', `重命名项目 · ${menu.project.name}`, '输入新的项目名称。', menu.project.name)
      return
    }
    if (key === 'archive-project') {
      openArchive(menu.project)
      return
    }
    if (key === 'delete-environment' && environment) {
      openDelete('environment', environment)
      return
    }
    if (key === 'delete-project' && menu.project) {
      openDelete('project', menu.project.name)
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
      railOpen.value = false
      moreOpen.value = false
      shortcutsOpen.value = false
      renewOpen.value = false
      logoutConfirmOpen.value = false
      commandOpen.value = false
      activeForm.value = ''
      actionOpen.value = false
      archiveConfirmOpen.value = false
      deleteConfirmOpen.value = false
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
    // An expired token only prompts for renewal; the user keeps the page they
    // were on and can renew later from the dialog or the settings page.
    renewOpen.value = false
    renewPassword.value = ''
    message.value = '登录已过期，可稍后在设置中续期'
  }

  async function confirmLogout(): Promise<void> {
    const done = await callApi(async () => {
      await logoutApi()
      return true
    })
    if (!done) return
    authState.authenticated = false
    logoutConfirmOpen.value = false
    scene.value = 'auth'
  }

  async function markAllRead(): Promise<void> {
    const result = await callApi(() => readAllNotifications())
    if (!result) return
    await loadRuntime()
  }

  function openArchive(project?: Project): void {
    archiveTarget.value = project ?? projects.value[0] ?? null
    archiveConfirmOpen.value = true
  }

  async function archiveProject(): Promise<void> {
    const target = archiveTarget.value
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

  function openDelete(kind: 'project' | 'environment', name: string): void {
    deleteTarget.value = { kind, name }
    deleteConfirmOpen.value = true
  }

  async function confirmDelete(): Promise<void> {
    const target = deleteTarget.value
    if (!target) return
    const result = await callApi(() =>
      target.kind === 'project' ? deleteProjectApi(target.name) : deleteEnvironmentApi(target.name),
    )
    if (!result) return
    if (target.kind === 'environment' && selectedEnvironmentName.value === target.name) selectedEnvironmentName.value = ''
    deleteConfirmOpen.value = false
    deleteTarget.value = null
    await loadRuntime()
    message.value = `已删除${target.kind === 'project' ? '项目' : '环境'}：${target.name}`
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
    toastKind,
    sqlEditor,
    activeSavedQuery,
    drawerOpen,
    railOpen,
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
    admissionPrompt,
    copyAdmissionPrompt,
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
    taskActionOpen,
    taskActionKind,
    taskActionForm,
    actionTitle,
    actionNote,
    actionOpen,
    actionKind,
    actionInput,
    archiveConfirmOpen,
    deleteConfirmOpen,
    deleteTarget,
    configGroups,
    environments,
    projects,
    tasks,
    sessions,
    panes,
    selectedEnvironmentName,
    selectedProjectName,
    openProject,
    openProjects,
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
    closeTask,
    openTaskAction,
    applyTaskAction,
    submitTaskAction,
    openTaskSite,
    closeForm,
    currentEnvironment,
    environmentOnline,
    selectEnvironment,
    setupSteps,
    submitForm,
    submitFormAndOpen,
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
    cancelLongPress,
    openSessionMenuLongPress,
    openPaneMenu,
    openPaneMenuLongPress,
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
    openArchive,
    openDelete,
    confirmDelete,
  }
  provide(appContextKey, state)
  return state
}
