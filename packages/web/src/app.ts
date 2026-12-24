import { computed, onMounted, onUnmounted, provide, reactive, ref, watch } from 'vue'
import {
  addResource,
  archiveProject as archiveProjectApi,
  deleteProject as deleteProjectApi,
  deleteEnvironment as deleteEnvironmentApi,
  copyEnvironment as copyEnvironmentApi,
  copyEnvironmentConfig,
  createToken as createTokenApi,
  decideTask as decideTaskApi,
  getAuthState,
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
  AUTO_AGENT,
  DEFAULT_RESOURCE_KIND,
  MCP_READ_ONLY,
  MCP_READ_WRITE,
  TASK_ACTION_REASSIGN,
  TASK_ACTION_RERUN,
  TASK_FAILED,
  TASK_RUNNING,
  NODE_ONLINE,
  SYNC_DONE,
  pageRoutes,
  resourceFields,
  resourceKinds,
  type ResourceFields,
  shortcutKeys,
  formatSessionClock,
  formatTimestamp,
  validatePassword,
  firstGrant,
  NEEDS_ENVIRONMENT,
  NEEDS_PROJECT,
  type ViewName,
} from './model'
import { appContextKey } from './app-key'
import { useKeyboard } from './use-keyboard'
import { usePanes, type AgentSession } from './use-panes'
import { useForms } from './use-forms'
import { errorMessage, isUnauthorized } from './errors'
import { API_FAILED } from './api-failed'
import { copyText } from './clipboard'

export const TOAST_MS = 4000

export function useAppState() {

  type Scene = 'auth' | 'setup-password' | 'guide' | 'app'
  type NoticeContext = { step: string; review: string; bugs: string; report: string; gitRef: string }
  type Notice = { id: number; kind: string; title: string; meta: string; read: boolean; context: NoticeContext; taskId: string }

  const scene = ref<Scene>('auth')
  const view = ref<ViewName>('workspace')
  const password = ref('')
  const confirm = ref('')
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
    if (toast.text) toastTimer = setTimeout(() => { toastVisible.value = false }, TOAST_MS)
  })
  function showError(text: string): void {
    toast.text = text
    toast.kind = 'error'
    toast.seq += 1
  }
  // Saved queries are editor templates: picking one loads it into the editor.
  // They must match the Hub schema (project_tasks, Chinese status words).
  const savedQueries: Record<string, string> = {
    '在线任务状态': `select id, title, status\nfrom project_tasks\nwhere status in ('${TASK_RUNNING}', '${TASK_FAILED}')\norder by id desc limit 20;`,
    '最近失败任务': `select id, title, why\nfrom project_tasks\nwhere status = '${TASK_FAILED}'\norder by id desc limit 20;`,
    '节点心跳': 'select name, status, last_seen\nfrom nodes\norder by last_seen desc;',
  }
  const sqlEditor = ref(savedQueries['在线任务状态'])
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
  let toastTimer: ReturnType<typeof setTimeout> | null = null
  const runtimeTokens = ref<AdmissionToken[]>([])
  const freshToken = ref('')
  /// Nodes and tokens are bound to one environment; the environment page and
  /// the token actions only ever show the selected environment's.
  const environmentNodes = computed(() =>
    runtimeNodes.value.filter((node) => node.environment === currentEnvironment()?.name),
  )
  const environmentTokens = computed(() =>
    runtimeTokens.value.filter((token) => token.environment === currentEnvironment()?.name),
  )
  const taskActionOpen = ref(false)
  const taskActionKind = ref('')
  const taskActionForm = reactive({ node: '', meta: '', acceptance: '' })

  /// The editable fields of a resource, shared by clone and toggle updates.
  function resourcePayload(resource: Resource, changes: Partial<ResourceFields> = {}): ResourceFields {
    return { ...resourceFields(resource), ...changes }
  }

  function resourceIcon(resource: Resource): string {
    const kind = resource.fd_kind || DEFAULT_RESOURCE_KIND
    if (kind === 'SQL' || kind === 'MySQL' || kind === 'Redis') return 'D'
    if (kind === 'S3') return 'S'
    if (kind === 'Files') return 'F'
    return '$'
  }
  const passwordVisible = reactive({ login: false, setup: false, confirm: false, renew: false })
  const railMenu = ref<{ type: string; label: string; x: number; y: number; environment?: string; resource?: Resource; project?: Project } | null>(null)
  const copySource = ref('')
  const copyTarget = ref('')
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
  const {
    expandedPanes, toggleContext, paneMenu, paneMenuAnchor, sessionMenu,
    sessions, panes, activePane,
    openSession, openSessionMenu, closeSessionMenu, sessionMenuItems, runSessionMenuAction,
    cancelLongPress, openSessionMenuLongPress, openPaneMenu, openActivePaneMenu,
    openPaneMenuLongPress, closePaneMenu, closePaneTab, closePaneTabsRight,
    closePaneTabsOthers, copyPaneTabTitle, addPane, focusPane, closePane,
  } = usePanes({
    runtimeLoaded,
    runtimeSessions,
    resumeSession,
    message,
    showError,
    show,
    clearRailMenu: closeRailMenu,
  })
  const selectedEnvironmentName = ref('')
  // The environment a create form was opened for when it differs from the
  // current one, e.g. a resource started from another environment's rail menu.
  const formEnvironment = ref('')
  // The project the user drilled into from the rail; empty means the all-projects view.
  const selectedProjectName = ref('')
  const {
    formData, formTitles, resourceForm, editingResource, activeForm, submitting,
    openForm, openResourceForm, closeForm, submitForm, submitFormAndOpen,
  } = useForms({
    selectedProjectName,
    runtimeProjects,
    runtimeNodes,
    activeTask,
    drawerOpen,
    moreOpen,
    activePane,
    currentEnvironment,
    requireEnvironment,
    formEnvironment,
    callApi,
    loadRuntime,
    syncRuntimeEnvironment,
    placedResource,
    message,
    showError,
    errorMessage,
    show,
  })

  // A resource created from a pane tab opens as that pane's next tab, so the
  // prototype's "new connection in this pane" lands next to what was asked.
  const paneConnection = ref(false)

  function openCreateForm(kind: string, paneId?: number): void {
    // "New connection" from a pane's own menu targets that pane, which is not
    // necessarily the active one when several panes are open.
    if (paneId !== undefined) focusPane(paneId)
    openForm(kind)
    paneConnection.value = kind === 'resource'
  }

  /// Runs after a new resource is stored: a "new connection" in a pane adds the
  /// resource as that pane's next tab, any other form keeps the page as it was.
  function placedResource(resource: Resource | undefined): void {
    if (!paneConnection.value || !resource) return
    paneConnection.value = false
    openResourcePane(resource, currentEnvironment()?.name ?? '')
  }

  const noticeList = computed<Notice[]>(() => runtimeNotifications.value.map((item) => {
    const context = item.context ?? {}
    return {
      id: item.id,
      kind: item.kind,
      title: item.title,
      meta: item.meta,
      read: item.read,
      taskId: item.taskId ?? '',
      context: {
        step: context.step || '未记录',
        review: context.review || '未记录',
        bugs: context.bugs || '未记录',
        report: context.report || '未记录',
        gitRef: context.gitRef || '未记录',
      },
    }
  }))

  function noticeContextText(context: NoticeContext): string {
    return `mdflow · ${context.step} · ${context.review} · Bugs ${context.bugs} · 报告 ${context.report} · git ${context.gitRef}`
  }

  function openNoticeTask(notice: Notice): void {
    const task = tasks.value.find((item) => item.id === notice.taskId)
    if (!task) {
      // The notice can outlive its task; inventing a status would show the
      // user a task that never existed.
      showError(`任务 ${notice.taskId} 不存在或已删除`)
      return
    }
    openTask(task)
  }

  async function decideTask(taskId: string, title: string, decision: string): Promise<void> {
    // The task's own project owns the decision; only legacy tasks without one
    // fall back to the first project.
    const projectName = tasks.value.find((task) => task.id === taskId)?.project || runtimeProjects.value[0]?.name || ''
    if (!projectName) {
      message.value = NEEDS_PROJECT
      return
    }
    if (await callApi(() => decideTaskApi(projectName, taskId, decision, title)) === API_FAILED) return
    message.value = `任务 ${taskId} ${decision}已记录`
    await loadRuntime()
  }

  async function submitTaskDecision(notice: Notice, decision: string): Promise<void> {
    await decideTask(notice.taskId, notice.title, decision)
  }

  const commandMatches = computed(() => {
    const query = commandText.value.trim().toLowerCase()
    const views = Object.entries(pageRoutes)
      .filter(([, label]) => label.toLowerCase().includes(query))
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
      if (state.needs_setup) scene.value = 'setup-password'
      else if (!state.authenticated) scene.value = 'auth'
      else {
        scene.value = 'app'
        await loadRuntime()
      }
    } catch (error) {
      showError(`无法读取登录状态：${errorMessage(error, '请检查 Hub 是否可达')}`)
      scene.value = 'auth'
    }
  }

  async function loadRuntime(): Promise<void> {
    try {
      const data = await loadRuntimeData()
      runtimeNodes.value = data.nodes
      runtimeTokens.value = data.tokens
      runtimeRegistry.value = data.registry
      runtimeNotifications.value = data.notifications
      runtimeAudit.value = data.audit
      runtimeEnvironments.value = data.environments
      runtimeProjects.value = data.projects.projects
      runtimeProjectStats.value = data.projects.stats
      runtimeTasks.value = data.projects.tasks
      runtimeSessions.value = data.sessions
      sessions.value = data.sessions.map((item) => ({
        id: item.id,
        title: item.title,
        context: item.cwd || 'ACP 会话',
        agent: item.fd_agent || AUTO_AGENT,
        updatedAt: item.fd_updated_at || 0,
        node: item.fd_node || '未知节点',
      }))
      runtimeLoaded.value = true
    } catch (error) {
      showError(errorMessage(error, '无法读取运行时数据'))
    }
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

  /// Credentials never outlive the screen that collected them, and a
  /// revealed password must not stay revealed on the next visit.
  function clearCredentials(): void {
    password.value = ''
    confirm.value = ''
    passwordVisible.login = false
    passwordVisible.setup = false
    passwordVisible.confirm = false
    passwordVisible.renew = false
    renewPassword.value = ''
  }

  async function submitLogin(): Promise<void> {
    message.value = ''
    if (!await callAuth('/api/auth/login', password.value)) return
    scene.value = 'app'
    clearCredentials()
    // The first page after login needs nodes and recent sessions, which the
    // per-view watchers do not request for the workspace view.
    await loadRuntime()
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
    // The guide rows report what already exists, so the counts must be loaded
    // before the user reaches the guide.
    await loadRuntime()
  }

  function openGuideStep(index: number): void {
    scene.value = 'app'
    const targets: ViewName[] = ['environments', 'projects', 'environments']
    const target = targets[index] ?? 'workspace'
    show(target)
    if (index === 0) openForm('environment')
    else if (index === 1) openForm('project')
  }

  function completeGuideStep(): void {
    scene.value = 'app'
    // The workspace view is the starting view, so its watcher never fires;
    // load here so the rail badges and recent sessions are present.
    void loadRuntime()
    show('workspace')
  }

  function setTheme(theme: string): void {
    document.documentElement.dataset.theme = theme
    message.value = `主题：${theme}`
  }

  // Global keys: Escape closes overlays, `?` opens shortcuts, Ctrl/Cmd+K
  // opens commands, and bare letters drive the chord navigation.
  useKeyboard({
    overlays: {
      drawerOpen, railOpen, moreOpen, shortcutsOpen, renewOpen, logoutConfirmOpen,
      commandOpen, activeForm, actionOpen, taskActionOpen, archiveConfirmOpen,
      deleteConfirmOpen, paneMenu, sessionMenu, railMenu,
    },
    closeRenew,
    show,
    openForm,
    currentEnvironment,
    openResourcePane,
    message,
  })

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
      message.value = NEEDS_PROJECT
      return
    }
    const result = await callApi(() => taskActionApi(projectName, task.id, kind, values))
    if (result === API_FAILED) return
    activeTask.value = result
    taskActionOpen.value = false
    message.value = `任务 ${task.id}：${kind}`
    await loadRuntime()
  }

  async function submitTaskAction(): Promise<void> {
    if (taskActionKind.value === TASK_ACTION_REASSIGN) {
      if (!taskActionForm.node.trim()) {
        message.value = '请填写节点'
        return
      }
      await applyTaskAction(TASK_ACTION_REASSIGN, { node: taskActionForm.node.trim() })
      return
    }
    await applyTaskAction(TASK_ACTION_RERUN, { meta: taskActionForm.meta, acceptance: taskActionForm.acceptance })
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

  function closeShortcuts(): void {
    shortcutsOpen.value = false
  }

  function closeArchiveConfirm(): void {
    archiveConfirmOpen.value = false
  }

  function closeLogoutConfirm(): void {
    logoutConfirmOpen.value = false
  }

  function currentEnvironment(): Environment | undefined {
    return environments.value.find((item) => item.name === selectedEnvironmentName.value) ?? environments.value[0]
  }

  /// Returns the current environment, or reports that one must be created first.
  function requireEnvironment(): Environment | null {
    const environment = currentEnvironment()
    if (!environment) message.value = NEEDS_ENVIRONMENT
    return environment ?? null
  }

  /// An environment is reachable while at least one of its nodes is online;
  /// the Hub environment itself carries no status field.
  function environmentOnline(environment: Environment): boolean {
    return (environment.nodes || []).some((name) =>
      runtimeNodes.value.some((node) => node.name === name && node.status === NODE_ONLINE),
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
      { title: '同步环境配置', detail: '模型提供商 · 技能 · 规则 · 上下文', done: currentEnvironment()?.sync_status === SYNC_DONE },
    ]
    const currentIndex = items.findIndex((item) => !item.done)
    return items.map((item, index) => ({
      ...item,
      state: item.done ? 'done' : index === currentIndex ? 'current' : '',
      label: item.done ? '已完成' : index === currentIndex ? '下一步' : '待完成',
    }))
  })

  /// Runs an API call and reports its failure. Failures return a unique
  /// sentinel instead of a falsy value, so a successful `null`/`false`/`0`
  /// body is never mistaken for a failure.
  async function callApi<T>(call: () => Promise<T>): Promise<T | typeof API_FAILED> {
    try {
      return await call()
    } catch (error) {
      // An expired web session is recoverable: keep the page and offer renewal
      // from wherever the user hit it, instead of a dead-end error toast.
      if (isUnauthorized(error)) {
        renewOpen.value = true
        message.value = '登录已过期，请续期'
      } else {
        showError(`操作失败：${errorMessage(error, '未知错误')}`)
      }
      return API_FAILED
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

  async function scanRegistry(): Promise<void> {
    const result = await callApi(() => requestRegistryScan())
    if (result === API_FAILED) return
    message.value = 'Registry 重新扫描已触发'
  }

  function saveSqlDraft(): string {
    return '保存接口尚未接入：当前编辑内容只在本页有效，不会持久化'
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
    if (result === API_FAILED) return
    await loadRuntime()
    actionOpen.value = false
    message.value = `已登记任务授权：${pending.resource.name}`
  }

  async function removePendingResource(): Promise<void> {
    const pending = pendingResource.value
    if (!pending) return
    const result = await callApi(() => removeResourceApi(pending.environment, pending.resource.id))
    if (result === API_FAILED) return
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
    if (result === API_FAILED) return
    await loadRuntime()
    actionOpen.value = false
    message.value = `项目已重命名：${next}`
  }

  async function addConfigItem(group: { key: 'providers' | 'skills' | 'rules' | 'context'; title: string }): Promise<void> {
    const environment = requireEnvironment()
    if (!environment) return
    const config = environment.config ?? { providers: [], skills: [], rules: [], context: [] }
    const next = {
      providers: [...config.providers],
      skills: [...config.skills],
      rules: [...config.rules],
      context: [...config.context],
    }
    next[group.key].push({ name: `${group.title} 新项`, value: '', secret: false })
    const result = await callApi(() => updateEnvironmentConfig(environment.name, next))
    if (result === API_FAILED) return
    syncRuntimeEnvironment(result)
    message.value = `已添加${group.title}`
  }

  function prepareEnvironmentCopy(): void {
    const environment = requireEnvironment()
    if (!environment) return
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
    if (result === API_FAILED) return
    closeAction()
    syncRuntimeEnvironment(result)
    message.value = `已复制环境：${name}`
  }

  async function syncConfig(): Promise<void> {
    const environment = requireEnvironment()
    if (!environment) return
    const result = await callApi(() => syncEnvironment(environment.name))
    if (result === API_FAILED) return
    syncRuntimeEnvironment(result)
    message.value = `配置已下发，等待节点确认：${result.name ?? environment.name}`
  }

  async function initToken(): Promise<void> {
    const environment = requireEnvironment()
    if (!environment) return
    const result = await callApi(() => createTokenApi(environment.name))
    if (result === API_FAILED) return
    freshToken.value = result.token
    await loadRuntime()
    message.value = '已生成新令牌，旧令牌已失效'
  }

  async function revokeToken(id: number): Promise<void> {
    const result = await callApi(() => revokeTokenApi(id))
    if (result === API_FAILED) return
    freshToken.value = ''
    await loadRuntime()
    message.value = '令牌已撤销'
  }

  async function copyAdmissionPrompt(): Promise<void> {
    if (await copyText(admissionPrompt.value)) {
      message.value = '已复制接入提示词'
    } else {
      showError('复制失败，请手动选择提示词文本')
    }
  }

  async function copyEnvironmentName(): Promise<void> {
    const environment = requireEnvironment()
    if (!environment) return
    if (await copyText(environment.name)) {
      message.value = `已复制环境名：${environment.name}`
    } else {
      showError('复制失败，请手动选择环境名')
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
    const environment = requireEnvironment()
    if (!environment) {
      closeAction()
      return
    }
    const result = await callApi(() => copyEnvironmentConfig(environment.name, source))
    if (result === API_FAILED) return
    closeAction()
    syncRuntimeEnvironment(result)
    message.value = `已复制配置：${source}`
  }

  function openConfigCopy(): void {
    const names = runtimeEnvironments.value.map((item) => item.name)
    const source = names[1] ?? names[0] ?? '主环境'
    copyTarget.value = source
    openAction('copy-config', '从其他环境复制配置', names.length > 1 ? `源环境：${source}` : '请先创建另一个环境')
  }

  function openRailMenu(
    type: string,
    label: string,
    event: MouseEvent,
    target: { environment?: string; resource?: Resource; project?: Project } = {},
  ): void {
    closeSessionMenu()
    closePaneMenu()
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
    const menu = railMenu.value
    if (!menu) return []
    if (menu.type === 'environment-root') return [{ key: 'new-environment', label: '新建环境' }, { key: 'open-environments', label: '打开环境管理' }]
    if (menu.type === 'environment') return [
      { key: 'open-environment', label: '打开环境' },
      { key: 'new-resource', label: '新建资源' },
      { key: 'sync-config', label: '同步配置' },
      { key: 'init-token', label: '生成准入令牌' },
      { key: 'copy-environment', label: '复制环境（快照）' },
      { key: 'copy-environment-name', label: '复制环境名' },
      { key: 'delete-environment', label: '删除环境' },
    ]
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

  /// The node an environment's resources run on; empty until a node joins it.
  function environmentNode(environment: string): string {
    return environments.value.find((item) => item.name === environment)?.nodes?.[0] ?? ''
  }

  function openResourcePane(resource: Resource, environment: string): void {
    const kind = resource.fd_kind || DEFAULT_RESOURCE_KIND
    const id = `resource-${environment}-${resource.id}`
    const pane = activePane.value
    // Tabs are keyed by id, so a second open must focus the existing tab
    // instead of pushing a duplicate key.
    const open = pane.tabs.findIndex((tab) => tab.id === id)
    if (open >= 0) {
      pane.active = open
      show('workspace')
      return
    }
    const session: AgentSession = {
      id,
      title: resource.name,
      context: resource.address,
      agent: kind,
      updatedAt: 0,
      node: environmentNode(environment) || '未接入节点',
      kind,
    }
    const index = pane.tabs.length === 0 ? 0 : pane.active + 1
    pane.tabs.splice(index, 0, session)
    pane.active = index
    show('workspace')
  }

  async function runRailMenuAction(key: string): Promise<void> {
    const menu = railMenu.value
    if (!menu) return
    closeRailMenu()
    const environment = menu.environment
    const resource = menu.resource
    if (key === 'new-environment' || key === 'new-project' || key === 'new-session') {
      openForm(key === 'new-session' ? 'session' : key.replace('new-', ''))
      return
    }
    if (key === 'clone-resource' && resource && environment) {
      const payload = resourcePayload(resource, { name: `${resource.name} 副本` })
      const result = await callApi(() => addResource(environment, payload))
      if (result !== API_FAILED) {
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
    if (key === 'new-resource' && environment) {
      openCreateForm('resource')
      formEnvironment.value = environment
      return
    }
    if (key === 'copy-environment' && environment) {
      selectEnvironment(environment)
      prepareEnvironmentCopy()
      return
    }
    if (key === 'copy-environment-name') {
      await copyEnvironmentName()
      return
    }
    if (resource && environment && ['edit-resource', 'toggle-mcp', 'toggle-mode', 'remove-resource'].includes(key)) {
      if (key === 'edit-resource') {
        openResourceForm(environment, resource)
        paneConnection.value = false
        return
      }
      if (key === 'remove-resource') {
        pendingResource.value = { environment, resource }
        openAction('remove-resource', `从「${environment}」移除资源`, `${resource.name} 将从资源列表移除。`)
        return
      }
      const payload = resourcePayload(resource, {
        mcp: key === 'toggle-mcp' ? !resource.mcp : resource.mcp,
        mode: key === 'toggle-mode' ? (resource.mode === MCP_READ_ONLY ? MCP_READ_WRITE : MCP_READ_ONLY) : resource.mode,
      })
      const result = await callApi(() => updateResourceApi(environment, resource.id, payload))
      if (result !== API_FAILED) {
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
          access !== API_FAILED && access && typeof access === 'object' && 'allowed' in access
            ? `授权任务：${taskId || '无'} · 访问：${access.allowed ? '允许' : '拒绝'}`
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

  function closeRenew(): void {
    renewOpen.value = false
    renewPassword.value = ''
    passwordVisible.renew = false
  }

  function loadSavedQuery(name: string): void {
    activeSavedQuery.value = name
    sqlEditor.value = savedQueries[name] ?? sqlEditor.value
  }

  /// Resumes the node-side ACP session behind a tab; the tab opens either way.
  function resumeSession(id: string, node: string, agent: string, title: string): void {
    void callApi(() => resumeSessionApi(id, node, agent)).then((result) => {
      if (result !== API_FAILED) message.value = `已恢复会话：${title}`
    })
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
    if (done === API_FAILED) return
    logoutConfirmOpen.value = false
    scene.value = 'auth'
    clearCredentials()
  }

  async function markAllRead(): Promise<void> {
    const result = await callApi(() => readAllNotifications())
    if (result === API_FAILED) return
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
    if (result === API_FAILED) return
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
    if (result === API_FAILED) return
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
  })
  onUnmounted(() => {
    // A pending toast timer would otherwise fire after the component is gone.
    if (toastTimer) clearTimeout(toastTimer)
    toastTimer = null
  })

  const state = {
    shortcutKeys,
    formatSessionClock,
    formatTimestamp,
    scene,
    view,
    password,
    confirm,
    message,
    toastVisible,
    toastKind,
    sqlEditor,
    activeSavedQuery,
    savedQueries,
    loadSavedQuery,
    saveSqlDraft,
    drawerOpen,
    railOpen,
    moreOpen,
    shortcutsOpen,
    renewOpen,
    logoutConfirmOpen,
    commandOpen,
    commandText,
    renewPassword,
    expandedPanes,
    toggleContext,
    runtimeNodes,
    environmentNodes,
    runtimeRegistry,
    runtimeAudit,
    runtimeProjectStats,
    activeTask,
    paneMenu,
    paneMenuAnchor,
    sessionMenu,
    environmentTokens,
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
    closeShortcuts,
    closeArchiveConfirm,
    closeLogoutConfirm,
    currentEnvironment,
    environmentOnline,
    selectEnvironment,
    setupSteps,
    submitForm,
    submitFormAndOpen,
    submitting,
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
    sessionMenuItems,
    runSessionMenuAction,
    cancelLongPress,
    openSessionMenuLongPress,
    openPaneMenu,
    openActivePaneMenu,
    openPaneMenuLongPress,
    closePaneMenu,
    openCreateForm,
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
