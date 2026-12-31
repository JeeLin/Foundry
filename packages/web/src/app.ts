import { computed, onMounted, onUnmounted, provide, reactive, ref } from 'vue'
import { appContextKey } from './app-key'
import { API_FAILED } from './api-failed'
import { copyText } from './clipboard'
import { errorMessage, isUnauthorized } from './errors'
import {
  decidePermissionRequest,
  getPermission,
  listSessions,
  setSessionBypass,
  type AdmissionToken,
  type ApprovalRule,
  type AuditRecord,
  type ChatSession,
  type Environment,
  type GitIssue,
  type HubSettings,
  type Notification,
  type PermissionRequestView,
  type Preference,
  type Resource,
  type Provider,
  type RuntimeNode,
  type RuntimeRegistry,
  type SessionEvent,
  type SessionStep,
  type SessionOptions,
  type Skill,
  type Project,
  addRegistryBin,
  createEnvironment,
  createSession,
  createToken,
  deleteEnvironment,
  deletePreference,
  deleteProvider,
  deleteSkill,
  getAuthState,
  addResource,
  updateResource,
  grantSessionResource,
  getSessionOptions,
  importSession,
  listImportableSessions,
  listApprovalRules,
  listPreferences,
  listProviders,
  listSkills,
  listProjects,
  listProjectIssues,
  listGitPlatforms,
  completeSession,
  archiveSession,
  restoreSession,
  deleteSession,
  handoffSession,
  mergeSession,
  switchSessionAgent,
  switchSessionModel,
  cleanupWorktree,
  syncSessionBranch,
  createProject,
  updateProject,
  archiveProject,
  restoreProject,
  createGitPlatform,
  updateGitPlatform,
  deleteGitPlatform,
  startGitOAuth,
  type GitPlatform,
  type GitOAuthStart,
  type GitPlatformInput,
  type ProjectInput,
  loadRuntimeData,
  logout as apiLogout,
  postAuth,
  type AuthPath,
  type ImportableSession,
  readAllNotifications,
  refreshRegistry,
  removeResource,
  requestRegistryScan,
  resumeSession,
  revokeToken,
  savePreference,
  saveProvider,
  saveSkill,
  sessionEvents,
  sessionSteps,
  setAvailableResources,
  updateSettings,
  uploadAttachment,
} from './api'
import {
  NODE_AUTO,
  NODE_ONLINE,
  pageRoutes,
  SESSION_REVIEW,
  SESSION_FAILED,
  SESSION_PENDING_DECISION,
  SESSION_RUNNING,
  type ViewName,
  sessionDotClass,
  nodeDotClass,
  formatClock,
  formatTimestamp,
  truncateTitle,
  validatePassword,
} from './model'
import { useKeyboard } from './use-keyboard'

export type SceneName = 'auth' | 'setup-password' | 'guide' | 'app'
export type ToastKind = 'info' | 'error'

const TOAST_MS = 4000
const MAX_ATTACHMENT_BYTES = 5 * 1024 * 1024
const MAX_ATTACHMENTS = 5
const ALLOWED_ATTACHMENT_MIMES = new Set([
  'image/png',
  'image/jpeg',
  'image/gif',
  'image/webp',
  'text/plain',
  'text/markdown',
  'text/csv',
  'application/json',
  'application/pdf',
])

type PendingAttachment = { name: string; mime: string; size: number; file: File }

export function useAppState() {
  const scene = ref<SceneName>('auth')
  const view = ref<ViewName>('chat')
  const guideActive = ref(false)
  const guideStep = ref(0)
  const objectNav: { scene: ViewName; label: string; ico: string }[] = [
    { scene: 'environments', label: '环境', ico: 'E' },
    { scene: 'nodes', label: '节点', ico: 'N' },
    { scene: 'resources', label: '资源 / MCP', ico: 'R' },
    { scene: 'providers', label: '模型提供商', ico: 'M' },
    { scene: 'skills', label: '技能', ico: 'S' },
    { scene: 'git-platforms', label: 'Git 平台', ico: 'G' },
  ]
  const commandOpen = ref(false)
  const commandText = ref('')
  const shortcutsOpen = ref(false)
  const renewOpen = ref(false)
  const renewPassword = ref('')
  const password = ref('')
  const confirm = ref('')
  const passwordVisible = reactive({ login: false, setup: false, confirm: false, renew: false })
  const message = ref('')
  const toastKind = ref<ToastKind>('info')
  const toastVisible = ref(false)
  let toastTimer: ReturnType<typeof setTimeout> | undefined
  let activePoll: ReturnType<typeof setInterval> | undefined

  const runtimeNodes = ref<RuntimeNode[]>([])
  const sessions = ref<ChatSession[]>([])
  const importableSessions = ref<ImportableSession[]>([])
  const runtimeRegistry = ref<RuntimeRegistry[]>([])
  const runtimeNotifications = ref<Notification[]>([])
  const runtimeAudit = ref<AuditRecord[]>([])
  const environments = ref<Environment[]>([])
  const allResources = ref<Resource[]>([])
  const tokens = ref<AdmissionToken[]>([])
  const settings = ref<HubSettings>({ default_environment: '', last_choices: { agent: '', provider: '', model: '', project_id: '', node: '' } })
  const sessionOptions = ref<SessionOptions | null>(null)

  const projects = ref<Project[]>([])
  const projectIssues = ref<GitIssue[]>([])
  const projectIssuesLoading = ref(false)
  const projectIssuesError = ref('')
  const gitPlatforms = ref<GitPlatform[]>([])
  const activeProjectId = ref('')
  const projectFormOpen = ref(false)
  const editingProjectId = ref('')
  const archiveProjectTarget = ref<Project | null>(null)
  const showArchivedProjects = ref(false)
  const showArchivedSessions = ref(false)
  const deleteSessionTarget = ref<ChatSession | null>(null)
  const railSessionProjectFilter = ref('all')
  const providers = ref<Provider[]>([])
  const skills = ref<Skill[]>([])
  const preferences = ref<Preference[]>([])
  const approvalRules = ref<ApprovalRule[]>([])

  const sel = reactive({ agent: '', provider: '', model: '', project: '', node: '', environment: '' })
  const openSel = ref<string | null>(null)
  const prompt = ref('')
  const composeError = ref('')
  const sending = ref(false)
  const uploading = ref(false)
  const composeAttachments = ref<PendingAttachment[]>([])

  const activeSession = ref<ChatSession | null>(null)
  type SessionViewState = {
    events: SessionEvent[]
    permRequest: PermissionRequestView | null
    permNote: string
    draft: string
    attachments: PendingAttachment[]
    stepsClosed: boolean
    toolOpen: Record<number, boolean>
    loaded: boolean
  }
  const sessionViews = reactive<Record<string, SessionViewState>>({})
  function viewFor(sessionId: string): SessionViewState {
    if (!sessionViews[sessionId]) {
      sessionViews[sessionId] = {
        events: [],
        permRequest: null,
        permNote: '',
        draft: '',
        attachments: [],
        stepsClosed: false,
        toolOpen: {},
        loaded: false,
      }
    }
    return sessionViews[sessionId]
  }
  const dockOpen = ref(false)
  const railOpen = ref(false)
  const toolOpen = reactive<Record<string, boolean>>({})
  const environmentTab = ref('')
  type WorkspaceTab =
    | { key: string; kind: 'session'; sessionId: string; title: string }
    | { key: string; kind: 'resource'; tabKind: 'sql' | 'term'; resource: Resource | null; environment: string; sessionId: string; title: string }
  type WorkspacePane = { id: number; tabs: WorkspaceTab[]; active: number }
  const panes = ref<WorkspacePane[]>([{ id: 1, tabs: [], active: 0 }])
  const activePaneId = ref(1)
  let paneSeq = 1
  const activePane = computed(() => panes.value.find((pane) => pane.id === activePaneId.value) ?? panes.value[0])
  const activeTab = (pane: WorkspacePane): WorkspaceTab | undefined => pane.tabs[pane.active]
  const sessionTab = (pane: WorkspacePane) => {
    const tab = activeTab(pane)
    return tab?.kind === 'session' ? tab : null
  }
  const resourceTab = (pane: WorkspacePane) => {
    const tab = activeTab(pane)
    return tab?.kind === 'resource' ? tab : null
  }

  function toast(text: string, kind: ToastKind = 'info'): void {
    message.value = text
    toastKind.value = kind
    toastVisible.value = true
    if (toastTimer !== undefined) clearTimeout(toastTimer)
    toastTimer = setTimeout(() => {
      toastVisible.value = false
    }, TOAST_MS)
  }

  function showError(text: string): void {
    toast(text, 'error')
  }

  function applyTheme(): void {
    if (!document.documentElement.dataset.theme) document.documentElement.dataset.theme = 'dark'
  }
  applyTheme()

  async function callApi<T>(action: () => Promise<T>): Promise<T | typeof API_FAILED> {
    try {
      return await action()
    } catch (error) {
      if (isUnauthorized(error)) {
        renewOpen.value = true
        showError('登录已过期，请续期')
      } else {
        showError(`操作失败：${errorMessage(error, '请稍后重试')}`)
      }
      return API_FAILED
    }
  }

  function applyLastChoices(): void {
    const last = sessionOptions.value?.last_choices
    if (!last) return
    if (last.agent) sel.agent = last.agent
    if (last.provider) sel.provider = last.provider
    if (last.model) sel.model = last.model
    if (last.project_id) {
      const remembered = projects.value.find((project) => project.id === last.project_id && !project.archived)
      sel.project = remembered ? remembered.id : ''
    }
    if (last.node) sel.node = last.node
  }

  async function refreshOptions(applyLast = false): Promise<void> {
    const options = await getSessionOptions({ agent: sel.agent, provider: sel.provider, model: sel.model, project_id: sel.project, node: sel.node, environment: sel.environment })
    sessionOptions.value = options
    if (applyLast) applyLastChoices()
  }

  async function loadObjects(): Promise<void> {
    const [projectRows, providerRows, skillRows, prefRows, ruleRows, platformRows] = await Promise.all([
      listProjects(),
      listProviders(),
      listSkills(),
      listPreferences(),
      listApprovalRules(),
      listGitPlatforms(),
    ])
    projects.value = projectRows
    providers.value = providerRows
    skills.value = skillRows
    preferences.value = prefRows
    approvalRules.value = ruleRows
    gitPlatforms.value = platformRows
  }

  async function refreshObjectOptions(): Promise<void> {
    await Promise.all([loadObjects(), refreshOptions()])
  }

  async function loadRuntime(): Promise<void> {
    try {
      const data = await loadRuntimeData()
      runtimeNodes.value = data.nodes
      sessions.value = data.sessions
      runtimeRegistry.value = data.registry
      runtimeNotifications.value = data.notifications
      runtimeAudit.value = data.audit
      environments.value = data.environments
      allResources.value = data.resources
      tokens.value = data.tokens
      settings.value = data.settings
      sessionOptions.value = data.sessionOptions
      if (!environmentTab.value && environments.value.length) {
        environmentTab.value = settings.value.default_environment || environments.value[0].name
      }
      await loadObjects()
      applyLastChoices()
      const params = new URLSearchParams(window.location.search)
      const gitOAuth = params.get('git_oauth')
      if (gitOAuth) {
        params.delete('git_oauth')
        params.delete('git_platform')
        const rest = params.toString()
        window.history.replaceState({}, '', `${window.location.pathname}${rest ? `?${rest}` : ''}${window.location.hash}`)
        if (gitOAuth === 'ok') {
          show('git-platforms')
          toast('Git 平台已接入')
        } else {
          toast('Git 平台接入失败，请重试', 'error')
        }
      }
    } catch (error) {
      if (isUnauthorized(error)) {
        renewOpen.value = true
        showError('登录已过期，请续期')
      } else {
        showError(`无法读取运行时数据：${errorMessage(error, '请稍后重试')}`)
      }
    }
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
      scene.value = 'auth'
      showError(`无法读取登录状态：${errorMessage(error, '请检查 Hub 是否可达')}`)
    }
  }

  async function callAuth(path: AuthPath, value: string, confirmValue = ''): Promise<boolean> {
    try {
      await postAuth(path, value, confirmValue)
      return true
    } catch (error) {
      showError(`操作失败：${errorMessage(error, '请检查密码')}`)
      return false
    }
  }

  function clearCredentials(): void {
    password.value = ''
    confirm.value = ''
    renewPassword.value = ''
    passwordVisible.login = false
    passwordVisible.setup = false
    passwordVisible.confirm = false
    passwordVisible.renew = false
  }

  async function submitLogin(): Promise<void> {
    if (!await callAuth('/api/auth/login', password.value)) return
    scene.value = 'app'
    clearCredentials()
    await loadRuntime()
  }

  async function submitSetup(): Promise<void> {
    const error = validatePassword(password.value, confirm.value)
    if (error) {
      showError(error)
      return
    }
    if (!await callAuth('/api/auth/setup', password.value, confirm.value)) return
    guideStep.value = 0
    guideActive.value = true
    scene.value = 'guide'
    clearCredentials()
    await loadRuntime()
  }

  async function renewSession(): Promise<void> {
    if (!await callAuth('/api/auth/renew', renewPassword.value)) return
    renewOpen.value = false
    clearCredentials()
    await loadRuntime()
  }

  async function logout(): Promise<void> {
    await callApi(() => apiLogout())
    clearCredentials()
    scene.value = 'auth'
    toast('已退出登录')
  }

  function show(value: ViewName): void {
    view.value = value
    if (value !== 'conversation') stopPolling()
    railOpen.value = false
    commandOpen.value = false
    openSel.value = null
    if (value === 'inbox') void refreshSessions()
    if (value === 'projects' || value === 'project') void refreshSessions()
    if (value === 'sessions') {
      void refreshSessions()
      void refreshImportableSessions()
    }
    if (value === 'chat') void callApi(() => refreshOptions())
  }

  function openCommand(): void {
    commandText.value = ''
    commandOpen.value = true
  }

  function toggleSel(kind: string): void {
    openSel.value = openSel.value === kind ? null : kind
  }

  async function pick(kind: 'agent' | 'model' | 'project' | 'node' | 'environment', value: string, provider = ''): Promise<void> {
    openSel.value = null
    if (kind === 'agent') sel.agent = value
    if (kind === 'model') {
      sel.model = value
      sel.provider = provider
    }
    if (kind === 'project') {
      sel.project = value
      const project = projects.value.find((item) => item.id === value)
      if (project) {
        if (project.defaults.agent) sel.agent = project.defaults.agent
        if (project.defaults.provider) sel.provider = project.defaults.provider
        if (project.defaults.model) sel.model = project.defaults.model
        if (!project.environments.includes(sel.environment)) sel.environment = project.environments[0] ?? ''
      }
    }
    if (kind === 'node') sel.node = value
    if (kind === 'environment') sel.environment = value
    const result = await callApi(() => refreshOptions())
    if (result !== API_FAILED) composeError.value = sessionOptions.value?.preview.can_submit ? '' : (sessionOptions.value?.preview.reason ?? '')
  }

  const preview = computed(() => sessionOptions.value?.preview ?? null)
  const canSend = computed(() => (prompt.value.trim().length > 0 || composeAttachments.value.length > 0) && (preview.value?.can_submit ?? false) && !sending.value)
  const nodePreviewText = computed(() => {
    const plan = preview.value
    if (!plan) return NODE_AUTO
    if (sel.node && sel.node !== NODE_AUTO) return `${sel.node}（${plan.environment}）`
    return plan.candidates.length ? `${NODE_AUTO}（${plan.candidates.join('、')}）` : NODE_AUTO
  })
  const modelPreviewText = computed(() => sel.model ? `${sel.model}${sel.provider ? `（${sel.provider}）` : ''}` : 'agent 默认')

  function addAttachments(target: PendingAttachment[], files: File[]): void {
    for (const file of files) {
      if (target.length >= MAX_ATTACHMENTS) {
        toast(`最多添加 ${MAX_ATTACHMENTS} 个附件`, 'error')
        return
      }
      if (!ALLOWED_ATTACHMENT_MIMES.has(file.type)) {
        toast(`不支持的附件类型：${file.name}`, 'error')
        continue
      }
      if (file.size > MAX_ATTACHMENT_BYTES) {
        toast(`附件超过 5 MiB：${file.name}`, 'error')
        continue
      }
      target.push({ name: file.name, mime: file.type, size: file.size, file })
    }
  }

  async function uploadAttachments(items: PendingAttachment[]): Promise<string[] | null> {
    if (items.length === 0) return []
    uploading.value = true
    try {
      const ids: string[] = []
      for (const item of items) {
        const uploaded = await callApi(() => uploadAttachment(item.file))
        if (uploaded === API_FAILED) return null
        ids.push(uploaded.id)
      }
      return ids
    } finally {
      uploading.value = false
    }
  }

  function onComposeFiles(event: Event): void {
    const input = event.target as HTMLInputElement
    addAttachments(composeAttachments.value, Array.from(input.files ?? []))
    input.value = ''
  }

  function onComposeDrop(event: DragEvent): void {
    event.preventDefault()
    addAttachments(composeAttachments.value, Array.from(event.dataTransfer?.files ?? []))
  }

  function removeComposeAttachment(index: number): void {
    composeAttachments.value.splice(index, 1)
  }

  function onDraftFiles(sessionId: string, event: Event): void {
    const input = event.target as HTMLInputElement
    addAttachments(viewFor(sessionId).attachments, Array.from(input.files ?? []))
    input.value = ''
  }

  function onDraftDrop(sessionId: string, event: DragEvent): void {
    event.preventDefault()
    addAttachments(viewFor(sessionId).attachments, Array.from(event.dataTransfer?.files ?? []))
  }

  function removeDraftAttachment(sessionId: string, index: number): void {
    viewFor(sessionId).attachments.splice(index, 1)
  }

  async function submitPrompt(): Promise<void> {
    const text = prompt.value.trim()
    if (!text && composeAttachments.value.length === 0) {
      toast('先写要做的事或添加附件')
      return
    }
    if (!preview.value?.can_submit) {
      const reason = preview.value?.reason || '当前选择无法提交'
      composeError.value = reason
      showError(reason)
      return
    }
    sending.value = true
    const attachmentIds = await uploadAttachments(composeAttachments.value)
    if (attachmentIds === null) {
      sending.value = false
      return
    }
    const created = await callApi(() => createSession({
      title: truncateTitle(text || composeAttachments.value[0]?.name || '附件'),
      node: sel.node && sel.node !== NODE_AUTO ? sel.node : '',
      agent: sel.agent,
      message: text,
      provider: sel.provider,
      model: sel.model,
      project_id: sel.project,
      bypass: false,
      environment: sel.environment || preview.value?.environment || '',
      attachments: attachmentIds,
    }))
    sending.value = false
    if (created === API_FAILED) return
    sessions.value = [created.session, ...sessions.value.filter((s) => s.id !== created.session.id)]
    openSessionTab(created.session)
    activeSession.value = created.session
    const state = viewFor(created.session.id)
    state.events = [created.event]
    state.permNote = ''
    state.permRequest = null
    prompt.value = ''
    composeAttachments.value = []
    composeError.value = ''
    show('conversation')
    startPolling()
    toast(`已创建会话 · 落到 ${created.session.environment} · ${created.session.node}`)
  }

  async function refreshSessions(): Promise<void> {
    const result = await callApi(() => listSessions(showArchivedSessions.value))
    if (result !== API_FAILED) sessions.value = result
  }

  async function refreshImportableSessions(): Promise<void> {
    const result = await callApi(() => listImportableSessions())
    if (result !== API_FAILED) importableSessions.value = result
  }

  async function importDiscoveredSession(item: ImportableSession): Promise<void> {
    const imported = await callApi(() => importSession(item.id, item.node))
    if (imported === API_FAILED) return
    sessions.value = [imported, ...sessions.value.filter((s) => s.id !== imported.id)]
    importableSessions.value = importableSessions.value.filter((s) => !(s.id === item.id && s.node === item.node))
    toast(`已导入会话 · ${imported.environment}`)
    await openSession(imported)
  }

  function sessionForPane(pane: WorkspacePane): ChatSession | null {
    const tab = sessionTab(pane)
    return tab ? sessionById(tab.sessionId) : null
  }

  function tabSessionId(pane: WorkspacePane): string {
    return activeTab(pane)?.sessionId ?? ''
  }

  function tabSession(pane: WorkspacePane): ChatSession | null {
    const id = tabSessionId(pane)
    return id ? sessionById(id) : null
  }

  function tabResourceGranted(pane: WorkspacePane): boolean {
    const tab = resourceTab(pane)
    const session = tabSession(pane)
    if (!tab?.resource || !session) return false
    return tab.resource.fd_session_grants.split(',').map((item) => item.trim()).includes(session.id)
  }

  function ensureSessionLoaded(session: ChatSession): void {
    const state = viewFor(session.id)
    if (state.loaded) return
    void refreshSessionState(session)
  }

  function openPaneResource(paneId: number, tab: 'sql' | 'term' = 'sql'): void {
    const pane = panes.value.find((item) => item.id === paneId)
    const session = pane ? tabSession(pane) : null
    if (!pane || !session) return
    const resource = sessionResourceFor(session, tab)
    if (tab === 'sql' && !resource) {
      toast('这个环境还没有可用的 MCP 资源', 'error')
      return
    }
    activePaneId.value = paneId
    activeSession.value = session
    openResourceTab(tab, resource, session.environment, session)
  }

  function sessionById(id: string): ChatSession | null {
    return sessions.value.find((row) => row.id === id) ?? (activeSession.value?.id === id ? activeSession.value : null)
  }

  function openSessionIds(): string[] {
    const ids = new Set<string>()
    for (const pane of panes.value) {
      for (const tab of pane.tabs) {
        if (tab.kind === 'session') ids.add(tab.sessionId)
      }
    }
    return [...ids]
  }

  function syncActiveSession(paneId: number): void {
    const pane = panes.value.find((item) => item.id === paneId)
    const tab = pane ? activeTab(pane) : undefined
    if (tab?.kind === 'session') {
      const session = sessionById(tab.sessionId)
      if (session) activeSession.value = session
    }
  }

  async function loadSessionData(session: ChatSession): Promise<void> {
    await refreshSessionState(session)
  }

  async function openSession(session: ChatSession): Promise<void> {
    openSessionTab(session)
    activeSession.value = session
    viewFor(session.id)
    show('conversation')
    await loadSessionData(session)
    startPolling()
  }

  async function sendFollowUp(): Promise<void> {
    const session = activeSession.value
    const state = session ? viewFor(session.id) : null
    const text = state?.draft.trim() ?? ''
    const attachments = state?.attachments ?? []
    if (!session || !state || (!text && attachments.length === 0)) return
    sending.value = true
    const ids = await uploadAttachments(attachments)
    if (ids === null) {
      sending.value = false
      return
    }
    const target = session.agent_session_id || session.id
    const result = await callApi(() => resumeSession(target, session.node, session.agent, text, ids))
    sending.value = false
    if (result === API_FAILED) return
    state.draft = ''
    state.attachments = []
    toast('已下发继续消息')
    await refreshSessionState(session)
  }

  async function sendFollowUpFor(paneId: number): Promise<void> {
    focusPane(paneId)
    await sendFollowUp()
  }

  function onPromptKey(event: KeyboardEvent): void {
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault()
      void submitPrompt()
    }
  }

  function onDraftKeyFor(paneId: number, event: KeyboardEvent): void {
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault()
      void sendFollowUpFor(paneId)
    }
  }

  function onDraftInput(paneId: number, event: Event): void {
    const pane = panes.value.find((item) => item.id === paneId)
    const session = pane ? sessionForPane(pane) : null
    if (session) viewFor(session.id).draft = (event.target as HTMLTextAreaElement).value
  }

  async function toggleBypassFor(paneId: number): Promise<void> {
    focusPane(paneId)
    await toggleBypass()
  }

  async function toggleBypass(): Promise<void> {
    const session = activeSession.value
    if (!session) return
    const state = viewFor(session.id)
    const next = !session.bypass
    const result = await callApi(() => setSessionBypass(session.id, next))
    if (result === API_FAILED) return
    session.bypass = next
    if (session.bypass) {
      state.permRequest = null
      state.permNote = '已开启 bypass：Hub 自动回复允许，审计照写。'
    } else {
      state.permNote = ''
    }
    toast(session.bypass ? '已开启 bypass：Hub 将自动回复允许，并记审计' : '已关闭 bypass：恢复需要批准')
    await refreshSessionState(session)
  }

  async function decidePermission(action: 'once' | 'session' | 'reject'): Promise<void> {
    const session = activeSession.value
    if (!session) return
    const state = viewFor(session.id)
    const wire = { once: 'approve_once', session: 'allow_session', reject: 'deny' } as const
    const result = await callApi(() => decidePermissionRequest(session.id, wire[action], state.permRequest?.request_id ?? ''))
    if (result === API_FAILED) return
    state.permRequest = null
    state.permNote = {
      once: '已批准这次：记入审计。',
      session: '本会话都允许此类：记入审计。',
      reject: '已拒绝：记入审计。',
    }[action]
    toast(state.permNote)
    await refreshSessionState(session)
  }

  async function decidePermissionFor(paneId: number, action: 'once' | 'session' | 'reject'): Promise<void> {
    focusPane(paneId)
    await decidePermission(action)
  }

  async function refreshSessionState(session: ChatSession): Promise<void> {
    const state = viewFor(session.id)
    const rows = await callApi(() => sessionEvents(session.id))
    if (rows !== API_FAILED) state.events = rows
    const steps = await callApi(() => sessionSteps(session.id))
    if (steps !== API_FAILED) stepsMap.value = { ...stepsMap.value, [session.id]: steps }
    const list = await callApi(() => listSessions(showArchivedSessions.value || session.archived))
    if (list !== API_FAILED) {
      sessions.value = list
      const fresh = list.find((row) => row.id === session.id)
      if (fresh) session.status = fresh.status
    }
    const current = await callApi(() => getPermission(session.id))
    state.permRequest = current === API_FAILED ? null : current
    state.loaded = true
  }

  function stopPolling(): void {
    if (activePoll !== undefined) clearInterval(activePoll)
    activePoll = undefined
  }

  function startPolling(): void {
    stopPolling()
    activePoll = setInterval(() => {
      if (view.value !== 'conversation') return stopPolling()
      const ids = openSessionIds()
      if (!ids.length) return stopPolling()
      for (const id of ids) {
        const session = sessionById(id)
        if (session) void refreshSessionState(session)
      }
    }, 1500)
  }

  function sessionResourceFor(session: ChatSession, tab: 'sql' | 'term'): Resource | null {
    const env = environments.value.find((item) => item.name === session.environment)
    return env?.resources.find((item) => (tab === 'term' ? item.fd_kind === 'SSH' : item.mcp)) ?? null
  }

  function focusPane(id: number): void {
    activePaneId.value = id
    syncActiveSession(id)
  }

  function addPane(): void {
    paneSeq += 1
    panes.value.push({ id: paneSeq, tabs: [], active: 0 })
    activePaneId.value = paneSeq
    activeSession.value = null
    dockOpen.value = false
  }

  function closePane(id: number): void {
    panes.value = panes.value.filter((pane) => pane.id !== id)
    if (activePaneId.value === id) activePaneId.value = panes.value[0]?.id ?? 1
    syncActiveSession(activePaneId.value)
  }

  function findTab(key: string): { pane: WorkspacePane; index: number } | null {
    for (const pane of panes.value) {
      const index = pane.tabs.findIndex((tab) => tab.key === key)
      if (index >= 0) return { pane, index }
    }
    return null
  }

  function openSessionTab(session: ChatSession): void {
    const key = `session-${session.id}`
    const existing = findTab(key)
    if (existing) {
      activePaneId.value = existing.pane.id
      existing.pane.active = existing.index
      dockOpen.value = false
      return
    }
    const pane = activePane.value
    pane.tabs.push({ key, kind: 'session', sessionId: session.id, title: session.title })
    pane.active = pane.tabs.length - 1
    dockOpen.value = false
    ensureSessionLoaded(session)
  }

  function selectTab(paneId: number, index: number): void {
    const pane = panes.value.find((item) => item.id === paneId)
    const tab = pane?.tabs[index]
    if (!pane || !tab) return
    activePaneId.value = paneId
    pane.active = index
    if (tab.kind === 'session') {
      dockOpen.value = false
      const session = sessionById(tab.sessionId)
      if (session) {
        activeSession.value = session
        ensureSessionLoaded(session)
      }
      return
    }
    dockOpen.value = true
    const session = tab.sessionId ? sessionById(tab.sessionId) : null
    if (session) activeSession.value = session
  }

  function closeActiveTab(paneId: number): void {
    const pane = panes.value.find((item) => item.id === paneId)
    if (!pane) return
    pane.tabs.splice(pane.active, 1)
    if (pane.active >= pane.tabs.length) pane.active = Math.max(0, pane.tabs.length - 1)
    const next = activeTab(pane)
    dockOpen.value = false
    if (next?.kind === 'resource') {
      dockOpen.value = true
    } else if (next?.kind === 'session') {
      const session = sessionById(next.sessionId)
      if (session) activeSession.value = session
    } else if (activePaneId.value === paneId) {
      activeSession.value = null
    }
  }

  function openResourceTab(tabKind: 'sql' | 'term', resource: Resource | null, environment: string, session: ChatSession | null = activeSession.value): void {
    const targetEnv = resource ? resource.environment : environment || session?.environment || ''
    const fallback = tabKind === 'term' ? session?.node ?? targetEnv : targetEnv
    const title = `${tabKind === 'term' ? 'ssh' : 'sql'}: ${resource?.name || fallback}`
    const key = resource ? `resource-${resource.id}` : `resource-${tabKind}-${targetEnv}-${session?.id ?? 'direct'}`
    const existing = findTab(key)
    if (existing) {
      const tab = existing.pane.tabs[existing.index]
      if (tab.kind === 'resource') {
        tab.environment = targetEnv
        tab.sessionId = session?.id ?? ''
        if (session) tab.title = title
      }
      activePaneId.value = existing.pane.id
      existing.pane.active = existing.index
      if (session) activeSession.value = session
      dockOpen.value = true
      return
    }
    const pane = activePane.value
    pane.tabs.push({ key, kind: 'resource', tabKind, resource, environment: targetEnv, sessionId: session?.id ?? '', title })
    pane.active = pane.tabs.length - 1
    if (session) activeSession.value = session
    dockOpen.value = true
  }

  async function grantDockResourceFor(paneId: number): Promise<void> {
    const pane = panes.value.find((item) => item.id === paneId)
    const tab = pane ? resourceTab(pane) : null
    const session = pane ? tabSession(pane) : null
    if (!pane || !tab?.resource || !session) return
    const updated = await callApi(() => grantSessionResource(session.id, tab.resource!.id))
    if (updated === API_FAILED) return
    for (const row of panes.value) {
      for (const item of row.tabs) {
        if (item.kind === 'resource' && item.resource?.id === updated.id && item.sessionId === session.id) item.resource = updated
      }
    }
    environments.value = environments.value.map((env) => ({
      ...env,
      resources: env.resources.map((item) => (item.id === updated.id && env.name === session.environment ? updated : item)),
    }))
    toast(`资源 ${updated.name} 已授权本会话`)
  }

  function eventsFor(sessionId: string): SessionEvent[] {
    return sessionId ? viewFor(sessionId).events : []
  }

  const stepsMap = ref<Record<string, SessionStep[]>>({})

  function stepsFor(sessionId: string): SessionStep[] {
    return sessionId ? stepsMap.value[sessionId] ?? [] : []
  }

  function stepsDoneFor(sessionId: string): number {
    return stepsFor(sessionId).filter((step) => step.status === 'completed').length
  }

  function stepClass(status: string): string {
    if (status === 'completed') return 'done'
    if (status === 'in_progress') return 'run'
    return ''
  }

  function sessionMetaFor(session: ChatSession | null): string {
    if (!session) return ''
    return `${session.id} · ${session.environment} · ${session.agent} · ${session.model_provider} ${session.model} · ${session.node}`
  }

  function permVisibleFor(sessionId: string): boolean {
    if (!sessionId) return false
    const state = viewFor(sessionId)
    return state.permRequest !== null || state.permNote !== ''
  }

  function permNoteFor(sessionId: string): string {
    return sessionId ? viewFor(sessionId).permNote : ''
  }

  function permRequestFor(sessionId: string): PermissionRequestView | null {
    return sessionId ? viewFor(sessionId).permRequest : null
  }

  function toggleStepsFor(sessionId: string): void {
    if (!sessionId) return
    const state = viewFor(sessionId)
    state.stepsClosed = !state.stepsClosed
  }

  function toggleToolFor(sessionId: string, eventId: number): void {
    const key = `${sessionId}:${eventId}`
    toolOpen[key] = !toolOpen[key]
  }

  function toolOpenFor(sessionId: string, eventId: number): boolean {
    return toolOpen[`${sessionId}:${eventId}`] ?? false
  }

  function toolLines(event: SessionEvent): string {
    return [event.tool_detail, event.body].filter((part) => part).join('\n') || '（无详细输出）'
  }

  function diffLines(event: SessionEvent): { text: string; cls: string }[] {
    return event.diff
      ? event.diff.split('\n').map((line) => ({ text: line, cls: line.startsWith('-') ? 'del' : 'add' }))
      : []
  }

  const inboxProjectFilter = ref('all')
  const sessionsProjectFilter = ref('all')
  function matchesProjectFilter(session: ChatSession, filter: string): boolean {
    if (filter === 'all') return true
    if (filter === 'none') return !session.project_id
    return session.project_id === filter
  }
  function projectNameOf(id: string): string {
    if (!id) return '无项目'
    return projects.value.find((project) => project.id === id)?.name ?? id
  }
  const inboxPending = computed(() => sessions.value.filter((s) => !s.archived && s.status === SESSION_PENDING_DECISION && matchesProjectFilter(s, inboxProjectFilter.value)))
  const inboxReview = computed(() => sessions.value.filter((s) => !s.archived && s.status === SESSION_REVIEW && matchesProjectFilter(s, inboxProjectFilter.value)))
  const inboxFailed = computed(() => sessions.value.filter((s) => !s.archived && s.status === SESSION_FAILED && matchesProjectFilter(s, inboxProjectFilter.value)))
  const inboxCount = computed(() => inboxPending.value.length + inboxReview.value.length + inboxFailed.value.length)
  const filteredSessions = computed(() => sessions.value.filter((s) => (showArchivedSessions.value || !s.archived) && matchesProjectFilter(s, sessionsProjectFilter.value)))
  const railSessions = computed(() => sessions.value.filter((s) => !s.archived && matchesProjectFilter(s, railSessionProjectFilter.value)))


  const commandItems = computed(() => {
    const pageCommands = (Object.keys(pageRoutes) as ViewName[]).filter((name) => name !== 'conversation' && name !== 'project').map((name) => ({ key: `page-${name}`, label: `页面：${pageRoutes[name]}`, run: () => show(name) }))
    const sessionCommands = sessions.value.filter((s) => !s.archived).map((s) => ({ key: `session-${s.id}`, label: `会话：${s.title}`, run: () => void openSession(s) }))
    const keyword = commandText.value.trim().toLowerCase()
    const all = [...pageCommands, ...sessionCommands]
    return keyword ? all.filter((item) => item.label.toLowerCase().includes(keyword)) : all
  })

  function toggleTheme(): void {
    const next = document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark'
    document.documentElement.dataset.theme = next
    toast(`主题：${next}`)
  }

  function selectEnvironmentTab(name: string): void {
    environmentTab.value = name
  }

  async function createEnvAction(name: string, purpose: string): Promise<boolean> {
    const result = await callApi(() => createEnvironment(name, purpose))
    if (result === API_FAILED) return false
    toast(`已创建环境 ${name}`)
    environmentTab.value = result.name
    await loadRuntime()
    return true
  }

  async function deleteEnvAction(name: string): Promise<void> {
    if ((await callApi(() => deleteEnvironment(name))) !== API_FAILED) {
      toast(`已删除环境 ${name}`)
      if (environmentTab.value === name) environmentTab.value = ''
      await loadRuntime()
    }
  }

  async function scanRegistry(): Promise<void> {
    if (await callApi(() => requestRegistryScan()) !== API_FAILED) toast('已通知节点重新扫描 Agent')
  }

  async function refreshRegistryAction(): Promise<void> {
    const result = await callApi(() => refreshRegistry())
    if (result !== API_FAILED) {
      toast(`Registry 已更新：${result.count} 个 Agent`)
      await loadRuntime()
    }
  }

  async function addBin(bin: string): Promise<void> {
    if (!bin.trim()) return
    if (await callApi(() => addRegistryBin(bin.trim())) !== API_FAILED) {
      toast(`已添加手填 bin：${bin.trim()}`)
      await loadRuntime()
    }
  }

  async function issueToken(environment: string): Promise<void> {
    const created = await callApi(() => createToken(environment))
    if (created !== API_FAILED) {
      tokens.value = [created, ...tokens.value.filter((t) => t.environment !== environment || t.revoked)]
      toast(`已生成 ${environment} 准入令牌`)
    }
  }

  async function revokeTokenAction(id: number): Promise<void> {
    if (await callApi(() => revokeToken(id)) !== API_FAILED) {
      tokens.value = tokens.value.map((t) => (t.id === id ? { ...t, revoked: true } : t))
      toast('已撤销准入令牌')
    }
  }

  async function copyAdmission(token: AdmissionToken): Promise<void> {
    const ok = await copyText(`fdnode --token ${token.token}  # 环境 ${token.environment}`)
    toast(ok ? '接入命令已复制' : '复制失败，请手动复制', ok ? 'info' : 'error')
  }

  function admissionPrompt(token: AdmissionToken): string {
    return `请把一台电脑接入 Foundry Hub：
1. 安装并启动 fdnode（FDJOIN_TOKEN 仅首次接入需要；Linux 自动注册 systemd 用户服务，macOS 自动注册 LaunchAgent；之后的版本升级由 fdnode 自己完成）：
   curl -fsSL ${window.location.origin}/install.sh | FDHUB_URL=${window.location.origin} FDJOIN_TOKEN=${token.token} FDNODE_NAME=<节点名> sh
2. 节点会主动外联 Hub；权限确认在会话内应答。
3. 容器或不希望注册系统服务时，设置 FDNODE_SERVICE=none 后手动启动（数据目录挂成卷）：
   FDHUB_URL=${window.location.origin} FDJOIN_TOKEN=${token.token} FDNODE_DATA_DIR=data/node fdnode`
  }

  async function copyAdmissionPrompt(token: AdmissionToken): Promise<void> {
    const ok = await copyText(admissionPrompt(token))
    toast(ok ? '已复制接入提示词' : '复制失败，请手动选择提示词文本', ok ? 'info' : 'error')
  }

  async function markAllRead(): Promise<void> {
    if (await callApi(() => readAllNotifications()) !== API_FAILED) {
      runtimeNotifications.value = runtimeNotifications.value.map((n) => ({ ...n, read: true }))
      toast('全部通知已标为已读（会话状态不变）')
    }
  }

  async function setDefaultEnvironment(name: string): Promise<void> {
    const updated = await callApi(() => updateSettings(name))
    if (updated !== API_FAILED) {
      settings.value = updated
      toast(`默认环境：${name || '未设置'}`)
    }
  }

  const mergeChoices = reactive<Record<string, string>>({})

  function projectForSession(session: ChatSession | null | undefined): Project | undefined {
    return session?.project_id ? projects.value.find((project) => project.id === session.project_id) : undefined
  }

  function branchTooltip(session: ChatSession | null | undefined): string {
    return `base_commit: ${session?.base_commit || '未锁定'}\n工作目录: ${session?.work_dir || '未设置'}`
  }

  function nodeOfflineFor(session: ChatSession | null | undefined): boolean {
    if (!session) return false
    const node = runtimeNodes.value.find((item) => item.name === session.node)
    return node ? node.status !== NODE_ONLINE : false
  }

  function mergeStrategyFor(session: ChatSession | null | undefined): string {
    if (!session) return 'pr_manual'
    return mergeChoices[session.id] || projectForSession(session)?.merge_strategy || 'pr_manual'
  }

  function mergeStateLabel(state: string | undefined): string {
    if (state === 'pushing') return '正在推送分支'
    if (state === 'creating_pr') return '正在创建 PR/MR'
    if (state === 'pr_open') return 'PR/MR 已建，等待合并'
    if (state === 'merging_local') return '正在本地合并'
    if (state === 'cleaning') return '正在清理工作目录'
    return ''
  }

  function replaceSession(updated: ChatSession): void {
    const exists = sessions.value.some((session) => session.id === updated.id)
    if (updated.archived && !showArchivedSessions.value) {
      sessions.value = sessions.value.filter((session) => session.id !== updated.id)
    } else if (exists) {
      sessions.value = sessions.value.map((session) => (session.id === updated.id ? updated : session))
    }
    if (activeSession.value?.id === updated.id) activeSession.value = updated
  }

  function removeSessionFromWorkspace(id: string): void {
    for (const pane of panes.value) {
      const activeKey = pane.tabs[pane.active]?.key
      pane.tabs = pane.tabs.filter((tab) => !(tab.kind === 'session' && tab.sessionId === id))
      const next = pane.tabs.findIndex((tab) => tab.key === activeKey)
      pane.active = next >= 0 ? next : Math.max(0, Math.min(pane.active, pane.tabs.length - 1))
    }
    delete sessionViews[id]
    stepsMap.value = Object.fromEntries(Object.entries(stepsMap.value).filter(([key]) => key !== id))
    if (activeSession.value?.id === id) activeSession.value = null
    syncActiveSession(activePaneId.value)
    if (!openSessionIds().length) stopPolling()
  }

  async function archiveSessionAction(id: string): Promise<void> {
    const updated = await callApi(() => archiveSession(id))
    if (updated === API_FAILED) return
    replaceSession(updated)
    removeSessionFromWorkspace(id)
    toast('会话已归档，可在会话列表勾选「显示已归档」后恢复或删除')
  }

  async function restoreSessionAction(id: string): Promise<void> {
    const updated = await callApi(() => restoreSession(id))
    if (updated === API_FAILED) return
    replaceSession(updated)
    toast('会话已恢复')
  }

  function askDeleteSession(session: ChatSession): void {
    deleteSessionTarget.value = session
  }

  async function confirmDeleteSession(): Promise<void> {
    const target = deleteSessionTarget.value
    if (!target) return
    if (await callApi(() => deleteSession(target.id)) === API_FAILED) return
    deleteSessionTarget.value = null
    sessions.value = sessions.value.filter((session) => session.id !== target.id)
    removeSessionFromWorkspace(target.id)
    toast('会话已删除')
  }

  async function mergeSessionAction(id: string, strategy: string): Promise<void> {
    const updated = await callApi(() => mergeSession(id, strategy))
    if (updated === API_FAILED) return
    replaceSession(updated)
    toast('已提交合入任务')
    void refreshSessionState(updated)
  }

  async function completeSessionAction(id: string): Promise<void> {
    const updated = await callApi(() => completeSession(id))
    if (updated === API_FAILED) return
    replaceSession(updated)
    toast('已标记完成')
    void refreshSessionState(updated)
  }

  async function syncBranchAction(id: string): Promise<void> {
    const updated = await callApi(() => syncSessionBranch(id))
    if (updated === API_FAILED) return
    replaceSession(updated)
    toast('已下发同步主分支任务')
    void refreshSessionState(updated)
  }

  async function cleanupWorktreeAction(id: string, force: boolean): Promise<void> {
    const updated = await callApi(() => cleanupWorktree(id, force))
    if (updated === API_FAILED) return
    replaceSession(updated)
    toast('已下发工作目录清理任务')
    void refreshSessionState(updated)
  }

  async function switchModelAction(id: string, payload: { model: string; provider: string }): Promise<void> {
    const result = await callApi(() => switchSessionModel(id, payload))
    if (result === API_FAILED) return
    const session = sessions.value.find((item) => item.id === id)
    toast('已下发切换模型任务')
    if (session) await refreshSessionState(session)
  }

  async function switchAgentAction(id: string, payload: { agent: string; message: string }): Promise<void> {
    const result = await callApi(() => switchSessionAgent(id, payload))
    if (result === API_FAILED) return
    const session = sessions.value.find((item) => item.id === id)
    toast('已下发切换 agent 任务')
    if (session) await refreshSessionState(session)
  }

  async function handoffAction(sessionId: string, payload: { project_id: string; environment: string; node: string; message: string }): Promise<void> {
    const created = await callApi(() => handoffSession(sessionId, payload))
    if (created === API_FAILED) return
    sessions.value = [created.session, ...sessions.value.filter((session) => session.id !== created.session.id)]
    toast('已创建交接会话')
    await openSession(created.session)
  }

  function openProject(id: string): void {
    activeProjectId.value = id
    show('project')
  }

  async function loadProjectIssues(projectId = activeProjectId.value): Promise<void> {
    if (!projectId) return
    projectIssuesLoading.value = true
    projectIssuesError.value = ''
    const result = await callApi(() => listProjectIssues(projectId))
    if (activeProjectId.value !== projectId) return
    projectIssuesLoading.value = false
    if (result === API_FAILED) {
      projectIssues.value = []
      projectIssuesError.value = '拉取 issue 失败，请重试'
      return
    }
    projectIssues.value = result
  }

  async function startIssueAction(issue: GitIssue): Promise<void> {
    const project = projects.value.find((item) => item.id === activeProjectId.value)
    if (!project) return
    const created = await callApi(() => createSession({
      title: '',
      node: '',
      agent: project.defaults.agent,
      message: '',
      provider: project.defaults.provider,
      model: project.defaults.model,
      project_id: project.id,
      bypass: false,
      environment: project.environments[0] ?? '',
      issue_number: issue.number,
    }))
    if (created === API_FAILED) return
    sessions.value = [created.session, ...sessions.value.filter((session) => session.id !== created.session.id)]
    openSessionTab(created.session)
    activeSession.value = created.session
    const state = viewFor(created.session.id)
    state.events = [created.event]
    state.permNote = ''
    state.permRequest = null
    show('conversation')
    startPolling()
    toast(`已从 issue #${issue.number} 创建会话`)
  }

  function openProjectForm(id = ''): void {
    editingProjectId.value = id
    projectFormOpen.value = true
    show('projects')
  }

  function closeProjectForm(): void {
    projectFormOpen.value = false
    editingProjectId.value = ''
  }

  async function saveProjectAction(id: string, input: ProjectInput): Promise<string | null> {
    try {
      await (id ? updateProject(id, input) : createProject(input))
    } catch (error) {
      if (isUnauthorized(error)) {
        renewOpen.value = true
        return '登录已过期，请续期'
      }
      return errorMessage(error, '请稍后重试')
    }
    await callApi(refreshObjectOptions)
    await callApi(refreshSessions)
    toast(id ? '项目已保存' : '项目已创建')
    return null
  }

  function askArchiveProject(project: Project): void {
    archiveProjectTarget.value = project
  }

  async function confirmArchiveProject(): Promise<void> {
    const target = archiveProjectTarget.value
    if (!target) return
    if (await callApi(() => archiveProject(target.id, true)) === API_FAILED) return
    archiveProjectTarget.value = null
    if (editingProjectId.value === target.id) closeProjectForm()
    if (activeProjectId.value === target.id) activeProjectId.value = ''
    await callApi(refreshObjectOptions)
    await callApi(refreshSessions)
    toast('项目已归档')
  }

  async function restoreProjectAction(id: string): Promise<void> {
    if (await callApi(() => restoreProject(id)) === API_FAILED) return
    await callApi(refreshObjectOptions)
    await callApi(refreshSessions)
    toast('项目已恢复')
  }

  async function startGitOAuthAction(input: { name: string; kind: string; base_url: string; clone_protocol: string }): Promise<GitOAuthStart | null> {
    const result = await callApi(() => startGitOAuth({ ...input, redirect_uri: `${window.location.origin}/api/git-platforms/oauth/callback` }))
    if (result === API_FAILED) return null
    return result
  }

  async function saveGitPlatformAction(input: GitPlatformInput, id = ''): Promise<boolean> {
    if (await callApi(() => (id ? updateGitPlatform(id, input) : createGitPlatform(input))) === API_FAILED) return false
    await callApi(refreshObjectOptions)
    toast(id ? 'Git 平台已保存' : 'Git 平台已创建')
    return true
  }

  async function deleteGitPlatformAction(id: string): Promise<void> {
    if (await callApi(() => deleteGitPlatform(id)) === API_FAILED) return
    await callApi(refreshObjectOptions)
    toast('Git 平台已删除')
  }

  async function saveProviderAction(form: { name: string; endpoint: string; default_model: string; models: string[]; credential?: string }, previous?: string): Promise<boolean> {
    if (await callApi(() => saveProvider(form, previous)) === API_FAILED) return false
    await callApi(refreshObjectOptions)
    toast('提供商已保存，凭据只写不回显')
    return true
  }

  async function deleteProviderAction(name: string): Promise<void> {
    if (await callApi(() => deleteProvider(name)) !== API_FAILED) {
      await callApi(refreshObjectOptions)
      toast('提供商已删除')
    }
  }

  async function saveSkillAction(skill: Skill, previous?: string): Promise<boolean> {
    if (await callApi(() => saveSkill(skill, previous)) === API_FAILED) return false
    await callApi(refreshObjectOptions)
    toast('技能已保存')
    return true
  }

  async function deleteSkillAction(name: string): Promise<void> {
    if (await callApi(() => deleteSkill(name)) !== API_FAILED) {
      await callApi(refreshObjectOptions)
      toast('技能已删除')
    }
  }

  async function savePreferenceAction(tag: string, text: string, id?: number): Promise<boolean> {
    if (!text.trim()) return false
    if (await callApi(() => savePreference({ tag, text: text.trim() }, id)) === API_FAILED) return false
    await callApi(refreshObjectOptions)
    toast('偏好已保存')
    return true
  }

  async function deletePreferenceAction(id: number): Promise<void> {
    if (await callApi(() => deletePreference(id)) !== API_FAILED) {
      await callApi(refreshObjectOptions)
      toast('偏好已删除')
    }
  }

  async function addResourceAction(form: import('./api').ResourceInput): Promise<boolean> {
    const created = await callApi(() => addResource(form))
    if (created === API_FAILED) return false
    await loadRuntime()
    toast(`已登记资源 ${created.name}`)
    return true
  }

  async function updateResourceAction(id: number, form: import('./api').ResourceInput): Promise<boolean> {
    const updated = await callApi(() => updateResource(id, form))
    if (updated === API_FAILED) return false
    await loadRuntime()
    toast(`已更新资源 ${updated.name}`)
    return true
  }

  async function setAvailableResourcesAction(envName: string, resourceIds: number[]): Promise<void> {
    if ((await callApi(() => setAvailableResources(envName, resourceIds))) !== API_FAILED) {
      await loadRuntime()
      toast(`已更新 ${envName} 可用资源`)
    }
  }

  function openResourceWorkspace(resource: Resource): void {
    const session = resource.environment && activeSession.value?.environment === resource.environment ? activeSession.value : null
    openResourceTab(resource.fd_kind === 'SSH' ? 'term' : 'sql', resource, resource.environment, session)
    show('conversation')
  }

  async function openResourceInSession(environment: string, resource: Resource): Promise<void> {
    const scope = resource.environment || environment
    if (!scope) {
      toast('请先创建环境，再打开资源', 'error')
      return
    }
    const session = sessions.value.find((item) => item.environment === scope)
    if (!session) {
      toast('这个环境还没有会话；先在「新对话」里开始一个会话', 'error')
      return
    }
    if (!activeSession.value || activeSession.value.id !== session.id) await openSession(session)
    else show('conversation')
    openResourceTab(resource.fd_kind === 'SSH' ? 'term' : 'sql', resource, scope, session)
    const granted = resource.fd_session_grants.split(',').map((item) => item.trim()).includes(session.id)
    if (granted && resource.mcp) toast(`资源 ${resource.name} 已授权本会话`)
    else toast(`资源 ${resource.name} 仅你可见；agent 不可用`, 'error')
  }

  function openResourceFromRail(environment: string, resource: Resource): void {
    const current = activeSession.value
    const session = current && current.environment === environment ? current : null
    openResourceTab(resource.fd_kind === 'SSH' ? 'term' : 'sql', resource, environment, session)
    show('conversation')
  }

  async function removeResourceAction(id: number): Promise<void> {
    if ((await callApi(() => removeResource(id))) !== API_FAILED) {
      await loadRuntime()
      toast('已移除资源')
    }
  }

  function guideOpen(index: number): void {
    guideStep.value = index
    scene.value = 'app'
    const pages: ViewName[] = ['environments', 'nodes', 'providers', 'skills', 'resources']
    show(pages[index] ?? 'chat')
  }

  function guideNextStep(): void {
    if (guideStep.value < 4) guideStep.value += 1
  }

  function guidePrevStep(): void {
    if (guideStep.value > 0) guideStep.value -= 1
  }

  function reopenGuide(): void {
    scene.value = 'guide'
  }

  function guideDone(): void {
    guideActive.value = false
    scene.value = 'app'
    show('chat')
  }

  useKeyboard({
    openSel,
    commandOpen,
    shortcutsOpen,
    renewOpen,
    commandText,
    show,
  })

  function onDocumentClick(event: MouseEvent): void {
    const target = event.target
    if (target instanceof Element && !target.closest('.sel')) openSel.value = null
  }

  onMounted(() => {
    document.addEventListener('click', onDocumentClick)
    void loadAuth()
  })
  onUnmounted(() => {
    document.removeEventListener('click', onDocumentClick)
    stopPolling()
    if (toastTimer !== undefined) clearTimeout(toastTimer)
  })
  const bag = {
    scene,
    view,
    commandOpen,
    commandText,
    shortcutsOpen,
    renewOpen,
    renewPassword,
    password,
    confirm,
    passwordVisible,
    message,
    toastKind,
    toastVisible,
    runtimeNodes,
    sessions,
    importableSessions,
    runtimeRegistry,
    runtimeAudit,
    environments,
    allResources,
    environmentTab,
    tokens,
    settings,
    sessionOptions,
    projects,
    projectIssues,
    projectIssuesLoading,
    projectIssuesError,
    loadProjectIssues,
    startIssueAction,
    gitPlatforms,
    mergeChoices,
    projectForSession,
    branchTooltip,
    nodeOfflineFor,
    mergeStrategyFor,
    mergeStateLabel,
    mergeSessionAction,
    completeSessionAction,
    syncBranchAction,
    cleanupWorktreeAction,
    handoffAction,
    switchModelAction,
    switchAgentAction,
    activeProjectId,
    projectFormOpen,
    editingProjectId,
    archiveProjectTarget,
    showArchivedProjects,
    showArchivedSessions,
    deleteSessionTarget,
    railSessionProjectFilter,
    railSessions,
    openProject,
    openProjectForm,
    closeProjectForm,
    saveProjectAction,
    askArchiveProject,
    confirmArchiveProject,
    restoreProjectAction,
    archiveSessionAction,
    restoreSessionAction,
    askDeleteSession,
    confirmDeleteSession,
    startGitOAuthAction,
    saveGitPlatformAction,
    deleteGitPlatformAction,
    providers,
    skills,
    preferences,
    approvalRules,
    sel,
    openSel,
    prompt,
    composeError,
    composeAttachments,
    onComposeFiles,
    onComposeDrop,
    removeComposeAttachment,
    onDraftFiles,
    onDraftDrop,
    removeDraftAttachment,
    sending,
    uploading,
    activeSession,
    dockOpen,
    panes,
    sessionTab,
    resourceTab,
    focusPane,
    addPane,
    closePane,
    selectTab,
    closeActiveTab,
    sessionForPane,
    openPaneResource,
    tabSessionId,
    tabSession,
    tabResourceGranted,
    grantDockResourceFor,
    onDraftInput,
    onDraftKeyFor,
    sendFollowUpFor,
    toggleBypassFor,
    decidePermissionFor,
    eventsFor,
    stepsFor,
    stepClass,
    stepsDoneFor,
    sessionMetaFor,
    permVisibleFor,
    sessionViews,
    toggleStepsFor,
    toggleToolFor,
    toolOpenFor,
    permNoteFor,
    permRequestFor,
    railOpen,
    preview,
    canSend,
    nodePreviewText,
    modelPreviewText,
    inboxPending,
    inboxReview,
    inboxFailed,
    inboxProjectFilter,
    sessionsProjectFilter,
    filteredSessions,
    projectNameOf,
    inboxCount,
    commandItems,
    toast,
    callApi,
    submitLogin,
    submitSetup,
    renewSession,
    logout,
    show,
    toggleSel,
    openCommand,
    pick,
    submitPrompt,
    openSession,
    refreshSessions,
    refreshImportableSessions,
    importDiscoveredSession,
    onPromptKey,
    toolLines,
    diffLines,
    selectEnvironmentTab,
    createEnvAction,
    deleteEnvAction,
    addResourceAction,
    updateResourceAction,
    removeResourceAction,
    setAvailableResourcesAction,
    openResourceWorkspace,
    openResourceInSession,
    openResourceFromRail,
    objectNav,
    scanRegistry,
    refreshRegistryAction,
    addBin,
    issueToken,
    revokeTokenAction,
    copyAdmission,
    admissionPrompt,
    copyAdmissionPrompt,
    markAllRead,
    setDefaultEnvironment,
    saveProviderAction,
    deleteProviderAction,
    saveSkillAction,
    deleteSkillAction,
    savePreferenceAction,
    deletePreferenceAction,
    toggleTheme,
    guideActive,
    guideStep,
    guideOpen,
    guideNextStep,
    guidePrevStep,
    reopenGuide,
    guideDone,
    formatTimestamp,
    formatClock,
    sessionDotClass,
    nodeDotClass,
    SESSION_RUNNING,
    NODE_ONLINE,
  }
  provide(appContextKey, bag)
  return bag
}

