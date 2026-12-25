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
  type HubSettings,
  type Notification,
  type PermissionRequestView,
  type Preference,
  type Resource,
  type Provider,
  type RuntimeNode,
  type RuntimeRegistry,
  type SessionEvent,
  type SessionOptions,
  type Skill,
  type Tag,
  addRegistryBin,
  createEnvironment,
  createSession,
  createToken,
  deleteEnvironment,
  deletePreference,
  deleteProvider,
  deleteSkill,
  deleteTag,
  getAuthState,
  addResource,
  grantSessionResource,
  getSessionOptions,
  listApprovalRules,
  listPreferences,
  listProviders,
  listSkills,
  listTags,
  loadRuntimeData,
  logout as apiLogout,
  postAuth,
  type AuthPath,
  readAllNotifications,
  refreshRegistry,
  removeResource,
  requestRegistryScan,
  resumeSession,
  revokeToken,
  savePreference,
  saveProvider,
  saveSkill,
  saveTag,
  sessionEvents,
  updateSettings,
} from './api'
import {
  NODE_AUTO,
  NODE_ONLINE,
  pageRoutes,
  SESSION_DONE,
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

export function useAppState() {
  const scene = ref<SceneName>('auth')
  const view = ref<ViewName>('chat')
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
  const runtimeRegistry = ref<RuntimeRegistry[]>([])
  const runtimeNotifications = ref<Notification[]>([])
  const runtimeAudit = ref<AuditRecord[]>([])
  const environments = ref<Environment[]>([])
  const tokens = ref<AdmissionToken[]>([])
  const settings = ref<HubSettings>({ default_environment: '', last_choices: { agent: '', provider: '', model: '', tag: '', node: '' } })
  const sessionOptions = ref<SessionOptions | null>(null)

  const tags = ref<Tag[]>([])
  const providers = ref<Provider[]>([])
  const skills = ref<Skill[]>([])
  const preferences = ref<Preference[]>([])
  const approvalRules = ref<ApprovalRule[]>([])

  const sel = reactive({ agent: '', provider: '', model: '', tag: '', node: '', environment: '' })
  const openSel = ref<string | null>(null)
  const prompt = ref('')
  const composeError = ref('')
  const sending = ref(false)

  const activeSession = ref<ChatSession | null>(null)
  const events = ref<SessionEvent[]>([])
  const stepsClosed = ref(false)
  const draft = ref('')
  const dockOpen = ref(false)
  const railOpen = ref(false)
  const dockTab = ref<'sql' | 'term'>('sql')
  const toolOpen = reactive<Record<number, boolean>>({})
  const permNote = ref('')
  const permRequest = ref<PermissionRequestView | null>(null)
  const environmentTab = ref('')
  const workbenchResource = ref<{ environment: string; resource: Resource } | null>(null)
  const dockResource = ref<Resource | null>(null)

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
    if (last.tag) sel.tag = last.tag
    if (last.node) sel.node = last.node
  }

  async function refreshOptions(applyLast = false): Promise<void> {
    const options = await getSessionOptions({ ...sel })
    sessionOptions.value = options
    if (applyLast) applyLastChoices()
  }

  async function loadObjects(): Promise<void> {
    const [tagRows, providerRows, skillRows, prefRows, ruleRows] = await Promise.all([
      listTags(),
      listProviders(),
      listSkills(),
      listPreferences(),
      listApprovalRules(),
    ])
    tags.value = tagRows
    providers.value = providerRows
    skills.value = skillRows
    preferences.value = prefRows
    approvalRules.value = ruleRows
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
      tokens.value = data.tokens
      settings.value = data.settings
      sessionOptions.value = data.sessionOptions
      applyLastChoices()
      if (!environmentTab.value && environments.value.length) {
        environmentTab.value = settings.value.default_environment || environments.value[0].name
      }
      await loadObjects()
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
    if (value !== 'conversation') dockOpen.value = false
    if (value === 'inbox') void refreshSessions()
    if (value === 'chat') void callApi(() => refreshOptions())
  }

  function openCommand(): void {
    commandText.value = ''
    commandOpen.value = true
  }

  function toggleSel(kind: string): void {
    openSel.value = openSel.value === kind ? null : kind
  }

  async function pick(kind: 'agent' | 'model' | 'tag' | 'node' | 'environment', value: string, provider = ''): Promise<void> {
    openSel.value = null
    if (kind === 'agent') sel.agent = value
    if (kind === 'model') {
      sel.model = value
      sel.provider = provider
    }
    if (kind === 'tag') sel.tag = value
    if (kind === 'node') sel.node = value
    if (kind === 'environment') sel.environment = value
    const result = await callApi(() => refreshOptions())
    if (result !== API_FAILED) composeError.value = sessionOptions.value?.preview.can_submit ? '' : (sessionOptions.value?.preview.reason ?? '')
  }

  const preview = computed(() => sessionOptions.value?.preview ?? null)
  const canSend = computed(() => prompt.value.trim().length > 0 && (preview.value?.can_submit ?? false) && !sending.value)
  const nodePreviewText = computed(() => {
    const plan = preview.value
    if (!plan) return NODE_AUTO
    if (sel.node && sel.node !== NODE_AUTO) return `${sel.node}（${plan.environment}）`
    return plan.candidates.length ? `${NODE_AUTO}（${plan.candidates.join('、')}）` : NODE_AUTO
  })
  const modelPreviewText = computed(() => sel.model ? `${sel.model}${sel.provider ? `（${sel.provider}）` : ''}` : 'agent 默认')

  async function submitPrompt(): Promise<void> {
    const text = prompt.value.trim()
    if (!text) {
      toast('先写要做的事')
      return
    }
    if (!preview.value?.can_submit) {
      const reason = preview.value?.reason || '当前选择无法提交'
      composeError.value = reason
      showError(reason)
      return
    }
    sending.value = true
    const created = await callApi(() => createSession({
      title: truncateTitle(text),
      node: sel.node && sel.node !== NODE_AUTO ? sel.node : '',
      agent: sel.agent,
      message: text,
      provider: sel.provider,
      model: sel.model,
      tag: sel.tag,
      bypass: false,
      environment: sel.environment || preview.value?.environment || '',
    }))
    sending.value = false
    if (created === API_FAILED) return
    sessions.value = [created.session, ...sessions.value.filter((s) => s.id !== created.session.id)]
    activeSession.value = created.session
    events.value = [created.event]
    permNote.value = ''
    permRequest.value = null
    prompt.value = ''
    composeError.value = ''
    show('conversation')
    toast(`已创建会话 · 落到 ${created.session.environment} · ${created.session.node}`)
  }

  async function refreshSessions(): Promise<void> {
    const result = await callApi(() => listSessions())
    if (result !== API_FAILED) sessions.value = result
  }

  async function openSession(session: ChatSession): Promise<void> {
    activeSession.value = session
    permNote.value = ''
    permRequest.value = null
    events.value = []
    show('conversation')
    const rows = await callApi(() => sessionEvents(session.id))
    if (rows !== API_FAILED) events.value = rows
    await refreshSessionState(session)
    startPolling(session)
  }


  async function sendFollowUp(): Promise<void> {
    const session = activeSession.value
    const text = draft.value.trim()
    if (!session || !text) return
    const target = session.agent_session_id || session.id
    const result = await callApi(() => resumeSession(target, session.node, session.agent, text))
    if (result === API_FAILED) return
    draft.value = ''
    toast('已下发继续消息')
    const rows = await callApi(() => sessionEvents(session.id))
    if (rows !== API_FAILED) events.value = rows
  }

  function onPromptKey(event: KeyboardEvent): void {
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault()
      void submitPrompt()
    }
  }

  function onDraftKey(event: KeyboardEvent): void {
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault()
      void sendFollowUp()
    }
  }

  async function toggleBypass(): Promise<void> {
    const session = activeSession.value
    if (!session) return
    const next = !session.bypass
    const result = await callApi(() => setSessionBypass(session.id, next))
    if (result === API_FAILED) return
    session.bypass = next
    if (session.bypass) {
      permRequest.value = null
      permNote.value = '已开启 bypass：Hub 自动回复允许，审计照写。'
    } else {
      permNote.value = ''
    }
    toast(session.bypass ? '已开启 bypass：Hub 将自动回复允许，并记审计' : '已关闭 bypass：恢复需要批准')
    await refreshSessionState(session)
  }

  async function decidePermission(action: 'once' | 'session' | 'reject'): Promise<void> {
    const session = activeSession.value
    if (!session) return
    const wire = { once: 'approve_once', session: 'allow_session', reject: 'deny' } as const
    const result = await callApi(() => decidePermissionRequest(session.id, wire[action], permRequest.value?.request_id ?? ''))
    if (result === API_FAILED) return
    permRequest.value = null
    permNote.value = {
      once: '已批准这次：记入审计。',
      session: '本会话都允许此类：记入审计。',
      reject: '已拒绝：记入审计。',
    }[action]
    toast(permNote.value)
    await refreshSessionState(session)
  }

  async function refreshSessionState(session: ChatSession): Promise<void> {
    const rows = await callApi(() => sessionEvents(session.id))
    if (rows !== API_FAILED) events.value = rows
    const list = await callApi(() => listSessions())
    if (list !== API_FAILED) {
      sessions.value = list
      const fresh = list.find((row) => row.id === session.id)
      if (fresh) session.status = fresh.status
    }
    const current = await callApi(() => getPermission(session.id))
    permRequest.value = current === API_FAILED ? null : current
  }

  function stopPolling(): void {
    if (activePoll !== undefined) clearInterval(activePoll)
    activePoll = undefined
  }

  function startPolling(session: ChatSession): void {
    stopPolling()
    activePoll = setInterval(() => {
      if (view.value !== 'conversation' || activeSession.value?.id !== session.id) return stopPolling()
      void refreshSessionState(session)
    }, 1500)
  }

  function sessionResource(tab: 'sql' | 'term'): Resource | null {
    const session = activeSession.value
    if (!session) return null
    const env = environments.value.find((item) => item.name === session.environment)
    return env?.resources.find((item) => (tab === 'term' ? item.fd_kind === 'SSH' : item.mcp)) ?? null
  }

  function dockResourceGranted(): boolean {
    const session = activeSession.value
    const resource = dockResource.value
    if (!session || !resource) return false
    return resource.fd_session_grants.split(',').map((item) => item.trim()).includes(session.id)
  }

  function openDock(tab: 'sql' | 'term' = 'sql'): void {
    dockTab.value = tab
    dockOpen.value = true
    dockResource.value = sessionResource(tab)
  }

  async function grantDockResource(): Promise<void> {
    const session = activeSession.value
    const resource = dockResource.value
    if (!session || !resource) return
    const updated = await callApi(() => grantSessionResource(session.id, resource.id))
    if (updated === API_FAILED) return
    dockResource.value = updated
    environments.value = environments.value.map((env) => ({
      ...env,
      resources: env.resources.map((item) => (item.id === updated.id && env.name === session.environment ? updated : item)),
    }))
    toast(`资源 ${updated.name} 已授权本会话`)
  }

  const steps = computed(() => {
    const tools = events.value.filter((e) => e.kind === 'tool')
    return tools.map((event, index) => {
      const done = index < tools.length - 1 || event.tool_detail === 'completed' || event.tool_detail === 'done'
      const end = done ? (index < tools.length - 1 ? formatClock(tools[index + 1].created_at) : formatClock(event.created_at)) : ''
      return {
        id: event.id,
        title: event.tool_name || event.body || '工具调用',
        state: done ? '完成' : '进行中',
        cls: done ? 'done' : 'run',
        time: `${formatClock(event.created_at)}${end ? ` – ${end}` : ''}`,
      }
    })
  })
  const stepsDone = computed(() => steps.value.filter((s) => s.state === '完成').length)

  function toolLines(event: SessionEvent): string {
    return [event.tool_detail, event.body].filter((part) => part).join('\n') || '（无详细输出）'
  }

  function diffLines(event: SessionEvent): { text: string; cls: string }[] {
    return event.diff
      ? event.diff.split('\n').map((line) => ({ text: line, cls: line.startsWith('-') ? 'del' : 'add' }))
      : []
  }

  const sessionMeta = computed(() => {
    const s = activeSession.value
    if (!s) return ''
    return `${s.id} · ${s.environment} · ${s.agent} · ${s.model_provider} ${s.model} · ${s.node}${s.tag ? ` · 标签 #${s.tag}` : ''}`
  })

  const permVisible = computed(() => permRequest.value !== null || permNote.value !== '')

  const inboxPending = computed(() => sessions.value.filter((s) => s.status === SESSION_PENDING_DECISION))
  const inboxFailed = computed(() => sessions.value.filter((s) => s.status === SESSION_FAILED))
  const inboxDone = computed(() => sessions.value.filter((s) => s.status === SESSION_DONE))
  const inboxCount = computed(() => inboxPending.value.length + inboxFailed.value.length)


  const commandItems = computed(() => {
    const pageCommands = (Object.keys(pageRoutes) as ViewName[]).filter((name) => name !== 'conversation' && name !== 'workbench').map((name) => ({ key: `page-${name}`, label: `页面：${pageRoutes[name]}`, run: () => show(name) }))
    const sessionCommands = sessions.value.map((s) => ({ key: `session-${s.id}`, label: `会话：${s.title}`, run: () => void openSession(s) }))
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

  async function markAllRead(): Promise<void> {
    if (await callApi(() => readAllNotifications()) !== API_FAILED) {
      runtimeNotifications.value = runtimeNotifications.value.map((n) => ({ ...n, read: true }))
      sessions.value = sessions.value.map((s) => (s.status === SESSION_PENDING_DECISION ? { ...s, status: SESSION_DONE } : s))
      toast('全部通知已标为已读')
    }
  }

  async function setDefaultEnvironment(name: string): Promise<void> {
    const updated = await callApi(() => updateSettings(name))
    if (updated !== API_FAILED) {
      settings.value = updated
      toast(`默认环境：${name || '未设置'}`)
    }
  }

  async function saveTagAction(tag: Tag, previous?: string): Promise<boolean> {
    if (await callApi(() => saveTag(tag, previous)) === API_FAILED) return false
    await callApi(refreshObjectOptions)
    toast('标签已保存')
    return true
  }

  async function deleteTagAction(name: string): Promise<void> {
    if (await callApi(() => deleteTag(name)) !== API_FAILED) {
      await callApi(refreshObjectOptions)
      toast('标签已删除')
    }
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

  async function addResourceAction(envName: string, form: { name: string; address: string; fd_kind: string; mcp: boolean; mode: string }): Promise<boolean> {
    const created = await callApi(() => addResource(envName, { ...form, fd_sensitive: false, fd_username: '', fd_credential_ref: '' }))
    if (created === API_FAILED) return false
    await loadRuntime()
    toast(`已登记资源 ${created.name}`)
    return true
  }

  function openWorkbench(environment: string, resource: Resource): void {
    workbenchResource.value = { environment, resource }
    show('workbench')
  }

  async function openResourceInSession(environment: string, resource: Resource): Promise<void> {
    const session = sessions.value.find((item) => item.environment === environment)
    if (!session) {
      toast('这个环境还没有会话；先在「新对话」里开始一个会话', 'error')
      return
    }
    if (!activeSession.value || activeSession.value.id !== session.id) await openSession(session)
    else show('conversation')
    const tab = resource.fd_kind === 'SSH' ? 'term' : 'sql'
    openDock(tab)
    dockResource.value = resource
    const granted = resource.fd_session_grants.split(',').map((item) => item.trim()).includes(session.id)
    if (granted && resource.mcp) toast(`资源 ${resource.name} 已授权本会话`)
    else toast(`资源 ${resource.name} 仅你可见；agent 不可用`, 'error')
  }

  async function removeResourceAction(envName: string, id: number): Promise<void> {
    if ((await callApi(() => removeResource(envName, id))) !== API_FAILED) {
      await loadRuntime()
      toast('已移除资源')
    }
  }

  function guideOpen(index: number): void {
    scene.value = 'app'
    if (index === 0) show('environments')
    else if (index === 1) show('nodes')
    else show('providers')
  }

  function guideDone(): void {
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
    runtimeRegistry,
    runtimeAudit,
    environments,
    environmentTab,
    tokens,
    settings,
    sessionOptions,
    tags,
    providers,
    skills,
    preferences,
    approvalRules,
    sel,
    openSel,
    prompt,
    composeError,
    activeSession,
    events,
    stepsClosed,
    draft,
    dockOpen,
    dockTab,
    dockResource,
    dockResourceGranted,
    grantDockResource,
    railOpen,
    toolOpen,
    permNote,
    permRequest,
    permVisible,
    preview,
    canSend,
    nodePreviewText,
    modelPreviewText,
    steps,
    stepsDone,
    sessionMeta,
    inboxPending,
    inboxFailed,
    inboxDone,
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
    sendFollowUp,
    onPromptKey,
    onDraftKey,
    toggleBypass,
    decidePermission,
    openDock,
    toolLines,
    diffLines,
    selectEnvironmentTab,
    createEnvAction,
    deleteEnvAction,
    addResourceAction,
    removeResourceAction,
    workbenchResource,
    openWorkbench,
    openResourceInSession,
    scanRegistry,
    refreshRegistryAction,
    addBin,
    issueToken,
    revokeTokenAction,
    copyAdmission,
    markAllRead,
    setDefaultEnvironment,
    saveTagAction,
    deleteTagAction,
    saveProviderAction,
    deleteProviderAction,
    saveSkillAction,
    deleteSkillAction,
    savePreferenceAction,
    deletePreferenceAction,
    toggleTheme,
    guideOpen,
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

