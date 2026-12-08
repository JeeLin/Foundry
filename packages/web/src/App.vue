<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, type Ref } from 'vue'
import {
  assignTask,
  cancelSession,
  changePassword,
  createProject,
  createSession,
  createTask,
  createToken,
  EXTERNAL_ACCESS_WARNING,
  fetchAgentSessions,
  fetchAgents,
  fetchBindings,
  fetchDevices,
  fetchExecutions,
  fetchProjects,
  fetchSessionEvents,
  fetchSessions,
  fetchTasks,
  fetchTokens,
  login,
  logout,
  probeInitialized,
  renameDevice,
  rescanAgents,
  retryTask,
  revokeToken,
  SESSION_EXPIRED_MESSAGE,
  sendPrompt,
  setup,
  importSession,
  type AgentView,
  type AgentSessionView,
  type BindingView,
  type ConversationEvent,
  type ExecutionView,
  type ProjectView,
  type SessionView,
  type TaskView,
  type TokenView,
} from './api'
import JoinDevicePage from './components/JoinDevicePage.vue'
import DeviceOverview from './components/DeviceOverview.vue'
import AgentDetail from './components/AgentDetail.vue'
import AgentTable from './components/AgentTable.vue'
import PageShell from './components/PageShell.vue'
import ConversationWorkspace from './components/ConversationWorkspace.vue'
import ProjectPage from './components/ProjectPage.vue'
import SessionImportDialog from './components/SessionImportDialog.vue'
import TaskBoard from './components/TaskBoard.vue'
import TaskDetail from './components/TaskDetail.vue'
import { RESCAN_ERROR_PREFIX, RESCAN_LOADING_TEXT, RESCAN_SUBMITTED_TEXT } from './text'
import type { DeviceView } from './device-status'
import { PAGE_LABELS, PAGE_SHORTCUTS, type PageKey } from './page-key'
import type { Theme } from './theme'
import { applyTheme, loadTheme, resolveTheme, saveTheme } from './theme'
import { initCollapsed, saveCollapsed } from './sidebar-state'
import type { SidebarConversation } from './components/PageShell.vue'
import {
  SHORTCUT_SEQUENCE_TIMEOUT_MS,
  initialShortcutState,
  isTypingTarget,
  nextShortcut,
} from './shortcuts'
import LoginPanel, { type AuthMode } from './components/LoginPanel.vue'
import PasswordForm from './components/PasswordForm.vue'
import HomePage from './components/HomePage.vue'
import SettingsPage from './components/SettingsPage.vue'
import { useAppHome } from './use-app-home'
import { useAppSettings } from './use-app-settings'

const authenticated = ref(false)
const externalAccess = ref(false)
const loginError = ref<string | undefined>(undefined)
const authError = ref<string | undefined>(undefined)
const devices = ref<DeviceView[]>([])
const loading = ref(false)
const deviceError = ref<string | undefined>(undefined)
/**
 * Auth surface picked by the `/api/me` probe; until it settles the login panel
 * opens on the login tab, which is the safe answer for both 401 causes.
 */
const initialMode = ref<AuthMode>('login')
const openPasswordForm = ref(false)
const passwordError = ref<string | undefined>(undefined)

const agents = ref<AgentView[]>([])
const agentsLoading = ref(false)
const agentsError = ref<string | undefined>(undefined)
/** Stage 1 data is scoped to the selected project; task detail adds execution history. */
const projects = ref<ProjectView[]>([])
const bindings = ref<BindingView[]>([])
const projectsLoading = ref(false)
const projectError = ref<string | undefined>(undefined)
const tasks = ref<TaskView[]>([])
const executions = ref<ExecutionView[]>([])
const tasksLoading = ref(false)
const taskError = ref<string | undefined>(undefined)
const selectedProjectId = ref<string | null>(null)
const selectedTaskId = ref<string | null>(null)
const activePage = ref<PageKey>('home')
/** Task board is an internal project view, not a fourth top-level page. */
const projectView = ref<'list' | 'tasks'>('list')
const {
  view: homeView,
  loading: homeLoading,
  error: homeError,
  feedback: homeFeedback,
  loadHome,
  submitDraft,
} = useAppHome()
const {
  section: settingsSection,
  view: settingsView,
  openSection,
  openJoin,
  backToDevices,
} = useAppSettings()
/**
 * Theme is app-wide state, not shell-local: the shell only renders the switch
 * and the choice must survive a logout, which unmounts every page.
 */
const theme = ref<Theme>(resolveTheme(loadTheme(window.localStorage)))
const expandedNodeId = ref<string | null>(null)
const rescanningNodeId = ref<string | null>(null)
const rescanFeedback = ref<string | undefined>(undefined)
const renamingNodeId = ref<string | null>(null)
const renameFeedback = ref<string | undefined>(undefined)
/** Sidebar collapsed state; a browser preference, so it outlives login like theme. */
const sidebarCollapsed = ref(initCollapsed(window.localStorage))
/** null = the device overview; the detail page needs a concrete agent. */
const selectedAgent = ref<AgentView | null>(null)
const agentDetailBin = ref<string | undefined>(undefined)
const agentDetailFeedback = ref<string | undefined>(undefined)
/** Structured rescan result; the feedback copy is display-only, never a state signal. */
const agentDetailOutcome = ref<'success' | 'error' | undefined>(undefined)

/** Sessions and their events come from the Hub's HTTP session endpoints. */
const sessions = ref<SessionView[]>([])
const sessionsLoading = ref(false)
const sessionError = ref<string | undefined>(undefined)
const selectedSessionId = ref<string | undefined>(undefined)
const selectedSessionEvents = ref<ConversationEvent[]>([])
const sessionEventsLoading = ref(false)
const sessionEventsError = ref<string | undefined>(undefined)
/** Draft lives here so a failed prompt leaves the text exactly where it was. */
const sessionDraft = ref('')
const sessionSendError = ref<string | undefined>(undefined)
/** New-session form: the node needs an agent identity, its node, and a working dir. */
const newSessionAgentId = ref('')
const newSessionNodeId = ref('')
const newSessionCwd = ref('')
const newSessionError = ref<string | undefined>(undefined)
const newSessionBusy = ref(false)
/** Import dialog state is session-scoped and resets with the signed-in state. */
const importDialogOpen = ref(false)
const importSessions = ref<AgentSessionView[]>([])
const importLoading = ref(false)
const importError = ref<string | undefined>(undefined)
const importTarget = ref<{ node_id: string, agent_id: string } | undefined>(undefined)
/** Matches the disabled placeholder while empty, and the exact row when picked. */
const newSessionSelection = computed(() =>
  newSessionAgentId.value === '' && newSessionNodeId.value === ''
    ? ''
    : JSON.stringify({ node_id: newSessionNodeId.value, agent_id: newSessionAgentId.value }),
)
/** Increments on every session switch so late poll callbacks can be dropped. */
let sessionEpoch = 0

const tokens = ref<TokenView[]>([])
const tokensLoading = ref(false)
const tokenError = ref<string | undefined>(undefined)
/** Read failures are retryable; create/revoke failures are not. Never derived from copy. */
const tokenErrorRetryable = ref(false)
/** One-time plaintext token; passed to the join page, never persisted. */
const generatedToken = ref<string | undefined>(undefined)
/** Current Hub origin with the WebSocket scheme chosen by the page protocol. */
const hubUrl = computed(() => {
  const scheme = window.location.protocol === 'https:' ? 'wss' : 'ws'
  return `${scheme}://${window.location.host}`
})

const selectedProject = computed(() =>
  projects.value.find((project) => project.project_id === selectedProjectId.value),
)
const selectedTask = computed(() =>
  tasks.value.find((task) => task.task_id === selectedTaskId.value),
)

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

function toggleSidebar(): void {
  sidebarCollapsed.value = !sidebarCollapsed.value
  saveCollapsed(sidebarCollapsed.value, window.localStorage)
}

/** Token state is session-scoped and must never survive a login-surface reset. */
function resetTokenState(): void {
  tokens.value = []
  tokensLoading.value = false
  tokenError.value = undefined
  tokenErrorRetryable.value = false
  generatedToken.value = undefined
}

/**
 * Every piece of signed-in state, cleared in one place. Logout and mid-session
 * expiry must not drift apart: a missed field leaks the previous session's
 * agent detail into the next login (v0.6.0 bug #2). Theme is deliberately not
 * here - it is a device preference, not session state.
 */
function clearSessionState(): void {
  // Any Hub read that resolves after this reset must not rehydrate the old session.
  authenticated.value = false
  devices.value = []
  deviceError.value = undefined
  loading.value = false
  agents.value = []
  agentsError.value = undefined
  agentsLoading.value = false
  expandedNodeId.value = null
  rescanningNodeId.value = null
  rescanFeedback.value = undefined
  renamingNodeId.value = null
  renameFeedback.value = undefined
  selectedAgent.value = null
  agentDetailBin.value = undefined
  agentDetailFeedback.value = undefined
  agentDetailOutcome.value = undefined
  sessions.value = []
  sessionsLoading.value = false
  sessionError.value = undefined
  selectedSessionId.value = undefined
  selectedSessionEvents.value = []
  sessionEventsLoading.value = false
  sessionEventsError.value = undefined
  stopEventPolling()
  sessionDraft.value = ''
  sessionSendError.value = undefined
  newSessionAgentId.value = ''
  newSessionNodeId.value = ''
  newSessionCwd.value = ''
  newSessionError.value = undefined
  newSessionBusy.value = false
  resetImportState()
  sessionEpoch += 1
  resetSlot(deviceLoad)
  resetSlot(agentLoad)
  externalAccess.value = false
  projects.value = []
  bindings.value = []
  projectsLoading.value = false
  projectError.value = undefined
  tasks.value = []
  executions.value = []
  tasksLoading.value = false
  taskError.value = undefined
  selectedProjectId.value = null
  selectedTaskId.value = null
  activePage.value = 'home'
  projectView.value = 'list'
  openSection('device')
  backToDevices()
  homeView.value = { pending: [], running: [], review: [], recent: [] }
  homeLoading.value = false
  homeError.value = undefined
  homeFeedback.value = undefined
  resetTokenState()
}

/**
 * Centralised so device, agent, and rescan reads share the same mid-session
 * expiry behaviour instead of each reinventing the login fallback.
 */
function returnToLogin(reason: string): void {
  clearSessionState()
  initialMode.value = 'login'
  loginError.value = reason
  authError.value = undefined
  openPasswordForm.value = false
  passwordError.value = undefined
}

function isSessionExpired(error: unknown): boolean {
  return message(error) === SESSION_EXPIRED_MESSAGE
}

/** A mutable slot for the in-flight promise, so each loader owns its own guard. */
interface LoadSlot {
  current: Promise<void> | undefined
}

/** Drops the dedupe guard; the pending promise's success callback is epoch-checked. */
function resetSlot(slot: LoadSlot): void {
  slot.current = undefined
}

/**
 * Dedupe wrapper for the Hub reads that share a slot (devices/agents): skip a
 * second request while one is in flight, then hand off to the single shared
 * loader lifecycle. Error copy, expiry routing and loading reset all live in
 * `withLoader` + `runAuthed`, so a fix applies to every loader at once (bug 267).
 */
async function withInFlight<T>(
  slot: LoadSlot,
  loading: Ref<boolean>,
  error: Ref<string | undefined>,
  fetch: () => Promise<T>,
  onSuccess: (value: T) => void,
): Promise<void> {
  if (slot.current) {
    await slot.current
    return
  }
  const pending = withLoader(loading, error, '', fetch, onSuccess)
  slot.current = pending
  await pending
  if (slot.current === pending) {
    slot.current = undefined
  }
}

/**
 * One entry point for signed-in Hub operations: expiry always goes back to the
 * login surface, while each caller owns its error copy and success callback.
 * No optional success branch: a read must say what it does with its result.
 */
async function runAuthed<T>(
  op: () => Promise<T>,
  onError: (caught: unknown) => void,
  onSuccess: (value: T) => void | Promise<void>,
): Promise<void> {
  const epoch = sessionEpoch
  try {
    const value = await op()
    // A reset while the request was in flight must not rehydrate the old session.
    if (epoch === sessionEpoch) {
      await onSuccess(value)
    }
  } catch (caught) {
    if (isSessionExpired(caught)) {
      returnToLogin(SESSION_EXPIRED_MESSAGE)
      return
    }
    // A reset while the request was in flight must not let a stale error
    // land in the next session's error field.
    if (epoch === sessionEpoch) {
      onError(caught)
    }
  }
}

/**
 * The single shared lifecycle for all Hub reads: clear the previous error, own
 * the loading flag while the signed-in operation runs, and prefix the failure
 * copy (`errorPrefix=''` yields the raw message for devices/agents).
 * `onStart`/`onFailure` carry per-loader differences (token retryability)
 * without a second skeleton.
 */
async function withLoader<T>(
  loading: Ref<boolean>,
  error: Ref<string | undefined>,
  errorPrefix: string,
  fetch: () => Promise<T>,
  onSuccess: (value: T) => void,
  options: { onStart?: () => void, onFailure?: () => void } = {},
): Promise<void> {
  options.onStart?.()
  loading.value = true
  error.value = undefined
  await runAuthed(
    fetch,
    (caught) => {
      error.value = `${errorPrefix}${message(caught)}`
      options.onFailure?.()
    },
    onSuccess,
  )
  loading.value = false
}

const deviceLoad: LoadSlot = { current: undefined }
const agentLoad: LoadSlot = { current: undefined }

function loadDevices(): Promise<void> {
  return withInFlight(deviceLoad, loading, deviceError, fetchDevices, (value) => {
    devices.value = value
  })
}

/** One Hub-wide request; each expanded device filters locally by node_id. */
function loadAgents(): Promise<void> {
  return withInFlight(agentLoad, agentsLoading, agentsError, fetchAgents, (value) => {
    agents.value = value
  })
}

/** Stage 1 project list, then bindings for the selected (or first) project. */
async function loadProjects(): Promise<void> {
  await withLoader(
    projectsLoading,
    projectError,
    '',
    fetchProjects,
    (value) => {
      projects.value = value
      if (selectedProjectId.value === null) {
        const first = value.at(0)
        if (first !== undefined) {
          selectedProjectId.value = first.project_id
        }
      }
    },
  )
  const projectId = selectedProjectId.value
  if (projectId === null) {
    bindings.value = []
    return
  }
  await withLoader(
    projectsLoading,
    projectError,
    '',
    () => fetchBindings(projectId),
    (value) => {
      bindings.value = value
    },
  )
}

/** Tasks and their executions are read together; assign/retry refresh both. */
async function loadTasks(): Promise<void> {
  const projectId = selectedProjectId.value
  if (projectId === null) {
    tasks.value = []
    executions.value = []
    selectedTaskId.value = null
    return
  }
  await withLoader(
    tasksLoading,
    taskError,
    '',
    () => fetchTasks(projectId),
    (value) => {
      tasks.value = value
      if (selectedTaskId.value === null) {
        selectedTaskId.value = value[0]?.task_id ?? null
      }
    },
  )
  const taskId = selectedTaskId.value
  if (taskId === null) {
    executions.value = []
    return
  }
  await withLoader(
    tasksLoading,
    taskError,
    '',
    () => fetchExecutions(taskId),
    (value) => {
      executions.value = value
    },
  )
}

async function createNewProject(value: { name: string, shape: string }): Promise<void> {
  await runAuthed(
    () => createProject(value),
    (caught) => {
      projectError.value = message(caught)
    },
    (created) => {
      projects.value = [created, ...projects.value]
      selectedProjectId.value = created.project_id
    },
  )
}

async function createNewTask(value: {
  title: string
  prompt: string
  done_when_description: string
  done_when_criteria: string
}): Promise<void> {
  const projectId = selectedProjectId.value
  if (projectId === null) {
    return
  }
  await runAuthed(
    () => createTask(projectId, {
      title: value.title,
      prompt: value.prompt,
      done_when_description: value.done_when_description,
      done_when_criteria: value.done_when_criteria === '' ? undefined : value.done_when_criteria,
      allowed_node_ids: [],
      allowed_agent_ids: [],
    }),
    (caught) => {
      taskError.value = message(caught)
    },
    (created) => {
      tasks.value = [created, ...tasks.value]
    },
  )
}

async function assign(taskId: string): Promise<void> {
  await runAuthed(
    () => assignTask(taskId),
    (caught) => {
      taskError.value = message(caught)
    },
    () => undefined,
  )
  await loadTasks()
}

async function retry(taskId: string): Promise<void> {
  await runAuthed(
    () => retryTask(taskId),
    (caught) => {
      taskError.value = message(caught)
    },
    () => undefined,
  )
  await loadTasks()
}

/**
 * Sessions are read lazily. A 404 from an older Hub resolves to an empty list
 * inside `fetchSessions`, so the page reports no session instead of guessing.
 */
async function loadSessions(): Promise<void> {
  await withLoader(
    sessionsLoading,
    sessionError,
    '读取会话失败：',
    fetchSessions,
    (value) => {
      sessions.value = value
    },
  )
}

const SESSION_EVENT_POLL_MS = 800
let eventPollTimer: ReturnType<typeof setInterval> | undefined

/** Appending must be monotonic: a late poll must never rewind the stream. */
function appendSessionEvents(fresh: ConversationEvent[]): void {
  const rendered = selectedSessionEvents.value
  const last = rendered[rendered.length - 1]
  const maxSeq = last?.seq ?? 0
  const additions = fresh.filter((event) => event.seq > maxSeq)
  if (additions.length > 0) {
    selectedSessionEvents.value = [...rendered, ...additions]
  }
}

function stopEventPolling(): void {
  if (eventPollTimer !== undefined) {
    clearInterval(eventPollTimer)
    eventPollTimer = undefined
  }
}

/** Polls only while this exact session is selected, and only one request at a time. */
function startEventPolling(sessionId: string): void {
  stopEventPolling()
  eventPollTimer = setInterval(() => {
    if (selectedSessionId.value !== sessionId) {
      return
    }
    if (sessionEventsLoading.value) {
      return
    }
    const rendered = selectedSessionEvents.value
    const last = rendered[rendered.length - 1]
    const after = last?.seq ?? 0
    void runAuthed(
      () => fetchSessionEvents(sessionId, after),
      () => {
        // Incremental errors are transient; keep the history readable and retry.
      },
      (value) => {
        appendSessionEvents(value)
      },
    )
  }, SESSION_EVENT_POLL_MS)
}

/** Events are per-session; `after` is the last rendered seq, so re-entry is incremental. */
async function loadSessionEvents(sessionId: string): Promise<void> {
  await withLoader(
    sessionEventsLoading,
    sessionEventsError,
    '读取会话事件失败：',
    () => fetchSessionEvents(sessionId, 0),
    (value) => {
      if (selectedSessionId.value === sessionId) {
        selectedSessionEvents.value = value
        startEventPolling(sessionId)
      }
    },
  )
}

/** `agent @ device` per session; the sidebar and the conversation header share it. */
const sidebarConversations = computed<SidebarConversation[]>(() =>
  sessions.value.map((session) => ({
    session_id: session.session_id,
    label: `${session.agent_id} @ ${session.node_id}`,
  })),
)

const selectedSessionLabel = computed<string | undefined>(() =>
  sidebarConversations.value.find((row) => row.session_id === selectedSessionId.value)?.label,
)

async function retrySelectedSession(sessionId: string): Promise<void> {
  if (sessionId === selectedSessionId.value) {
    await loadSessionEvents(sessionId)
  }
}

async function openSession(sessionId: string): Promise<void> {
  if (sessionId === selectedSessionId.value) {
    return
  }
  stopEventPolling()
  sessionEpoch += 1
  selectedSessionId.value = sessionId
  activePage.value = 'home'
  projectView.value = 'list'
  selectedSessionEvents.value = []
  sessionEventsError.value = undefined
  sessionDraft.value = ''
  sessionSendError.value = undefined
  await loadSessionEvents(sessionId)
}

/** Session selection carries both ids; matching only agent_id is ambiguous across nodes. */
function onNewSessionAgentChange(event: Event): void {
  const selected = (event.target as HTMLSelectElement).value
  if (selected === '') {
    newSessionNodeId.value = ''
    newSessionAgentId.value = ''
    return
  }
  const parsed = JSON.parse(selected) as { node_id: string, agent_id: string }
  newSessionNodeId.value = parsed.node_id
  newSessionAgentId.value = parsed.agent_id
}

const CAPABILITY_SESSION_LIST = 'session/list'
const CAPABILITY_SESSION_RESUME = 'session/resume'

/** The import entry appears only when the selected agent can list and resume. */
const selectedNewSessionAgent = computed<AgentView | undefined>(() =>
  agents.value.find((agent) =>
    agent.node_id === newSessionNodeId.value && agent.agent_id === newSessionAgentId.value,
  ),
)

const canImportSessions = computed<boolean>(() =>
  selectedNewSessionAgent.value?.capabilities.includes(CAPABILITY_SESSION_LIST) === true
  && selectedNewSessionAgent.value?.capabilities.includes(CAPABILITY_SESSION_RESUME) === true,
)

async function openImportDialog(): Promise<void> {
  const agent = selectedNewSessionAgent.value
  if (agent === undefined) {
    return
  }
  importTarget.value = { node_id: agent.node_id, agent_id: agent.agent_id }
  importDialogOpen.value = true
  await withLoader(
    importLoading,
    importError,
    '读取 agent 会话失败：',
    () => fetchAgentSessions(agent.node_id, agent.agent_id),
    (value) => {
      importSessions.value = value
    },
  )
}

function resetImportState(): void {
  importDialogOpen.value = false
  importSessions.value = []
  importError.value = undefined
  importLoading.value = false
  importTarget.value = undefined
}

function closeImportDialog(): void {
  resetImportState()
}

/** Import uses the ACP row's cwd only; no history is replayed into the new session. */
async function confirmSessionImport(sessionId: string): Promise<void> {
  const target = importTarget.value
  if (target === undefined) {
    return
  }
  const cwd = importSessions.value.find((row) => row.session_id === sessionId)?.cwd
  importError.value = undefined
  await runAuthed(
    () => importSession({
      node_id: target.node_id,
      agent_id: target.agent_id,
      agent_session_id: sessionId,
      cwd,
    }),
    (caught) => {
      importError.value = `导入失败：${message(caught)}`
    },
    async (created) => {
      closeImportDialog()
      await loadSessions()
      await openSession(created.session_id)
    },
  )
}

/** Creates a session, refreshes the sidebar, and opens the new conversation. */
async function createNewSession(): Promise<void> {
  newSessionBusy.value = true
  newSessionError.value = undefined
  await runAuthed(
    () => createSession(newSessionAgentId.value, newSessionNodeId.value, newSessionCwd.value),
    (error) => {
      newSessionError.value = `新建会话失败：${message(error)}`
    },
    async (created) => {
      newSessionAgentId.value = ''
      newSessionNodeId.value = ''
      newSessionCwd.value = ''
      await loadSessions()
      await openSession(created.session_id)
    },
  )
  newSessionBusy.value = false
}

/** Successful sends keep the draft empty; failures keep it for one-click retry. */
async function sendSessionPrompt(text: string): Promise<void> {
  const sessionId = selectedSessionId.value
  if (sessionId === undefined) {
    return
  }
  sessionSendError.value = undefined
  await runAuthed(
    () => sendPrompt(sessionId, text),
    (error) => {
      sessionSendError.value = `发送失败：${message(error)}`
    },
    () => {
      sessionDraft.value = ''
      void loadSessionEvents(sessionId)
    },
  )
}

async function cancelSessionPrompt(): Promise<void> {
  const sessionId = selectedSessionId.value
  if (sessionId === undefined) {
    return
  }
  sessionSendError.value = undefined
  await runAuthed(
    () => cancelSession(sessionId),
    (error) => {
      sessionSendError.value = `停止失败：${message(error)}`
    },
    () => {
      void loadSessionEvents(sessionId)
    },
  )
}

async function loadTokens(): Promise<void> {
  await withLoader(
    tokensLoading,
    tokenError,
    '读取令牌失败：',
    fetchTokens,
    (value) => {
      tokens.value = value
    },
    {
      onStart: () => {
        tokenErrorRetryable.value = false
      },
      onFailure: () => {
        tokenErrorRetryable.value = true
      },
    },
  )
}

async function createAccessToken(): Promise<void> {
  tokenError.value = undefined
  tokenErrorRetryable.value = false
  generatedToken.value = undefined
  await runAuthed(
    createToken,
    (error) => {
      tokenError.value = `生成令牌失败：${message(error)}`
    },
    async (created) => {
      generatedToken.value = created.token
      await loadTokens()
    },
  )
}

/** Dismissing a non-retryable token error must not silently re-read and re-fail. */
function dismissTokenError(): void {
  tokenError.value = undefined
  tokenErrorRetryable.value = false
}

async function revokeAccessToken(tokenId: string): Promise<void> {
  tokenError.value = undefined
  tokenErrorRetryable.value = false
  await runAuthed(
    () => revokeToken(tokenId),
    (error) => {
      tokenError.value = `撤销令牌失败：${message(error)}`
    },
    async () => {
      generatedToken.value = undefined
      await loadTokens()
    },
  )
}

async function rename(nodeId: string, displayName: string): Promise<void> {
  if (renamingNodeId.value !== null) {
    return
  }
  renamingNodeId.value = nodeId
  renameFeedback.value = undefined
  await runAuthed(
    () => renameDevice(nodeId, displayName),
    (error) => {
      renameFeedback.value = `改名失败：${message(error)}`
    },
    async () => {
      await loadDevices()
      renameFeedback.value = '设备改名成功'
    },
  )
  renamingNodeId.value = null
}

async function toggleAgents(nodeId: string): Promise<void> {
  rescanFeedback.value = undefined
  if (expandedNodeId.value === nodeId) {
    expandedNodeId.value = null
    return
  }
  expandedNodeId.value = nodeId
  await loadAgents()
}

async function refreshWorkspace(): Promise<void> {
  await loadDevices()
  if (activePage.value === 'home' && selectedSessionId.value === undefined) {
    await loadHome()
  }
  if (activePage.value === 'project') {
    await loadProjects()
    if (projectView.value === 'tasks') {
      await loadTasks()
    }
  }
}

async function navigate(page: PageKey): Promise<void> {
  activePage.value = page
  if (page === 'home') {
    selectedSessionId.value = undefined
    projectView.value = 'list'
    await loadHome()
    return
  }
  if (page === 'project') {
    projectView.value = 'list'
    await loadProjects()
    return
  }
  // Settings owns device, agent, join and library; read what its panels show.
  openSection('device')
  backToDevices()
  await loadDevices()
  await loadAgents()
  await loadTokens()
}

async function openProjectTasks(projectId: string): Promise<void> {
  selectedProjectId.value = projectId
  projectView.value = 'tasks'
  activePage.value = 'project'
  await loadTasks()
}

async function openSettingsDevice(): Promise<void> {
  openSection('device')
  backToDevices()
  await navigate('settings')
}

async function openSettingsAgent(): Promise<void> {
  openSection('agent')
  await navigate('settings')
}

async function openSettingsJoin(): Promise<void> {
  openJoin()
  await navigate('settings')
}

async function openNewConversation(): Promise<void> {
  selectedSessionId.value = ''
  activePage.value = 'home'
  await loadSessions()
  await loadAgents()
}

async function openHomeDraft(payload: { prompt: string, projectId: string }): Promise<void> {
  submitDraft(payload)
  selectedSessionId.value = ''
  newSessionCwd.value = payload.prompt
  activePage.value = 'home'
  await loadSessions()
  await loadAgents()
}

/** Persists the pick, applies it and keeps the ref in sync (storage may fail). */
function setTheme(next: Theme): void {
  theme.value = next
  applyTheme(next, document.documentElement)
  saveTheme(next, window.localStorage)
}

async function rescan(nodeId: string, bin?: string, target: 'device' | 'agent' = 'device'): Promise<void> {
  if (rescanningNodeId.value !== null) {
    return
  }
  rescanningNodeId.value = nodeId

  // One dispatch point for the feedback refs: the two targets differ only in
  // which refs they write, not in when (start/error/success) they write them.
  const setRescanFeedback = (text: string | undefined, outcome?: 'error' | 'success'): void => {
    if (target === 'agent') {
      agentDetailFeedback.value = text
      agentDetailOutcome.value = outcome
    } else {
      rescanFeedback.value = text
    }
  }

  if (target === 'agent') {
    agentDetailBin.value = bin
  }
  setRescanFeedback(target === 'agent' ? undefined : RESCAN_LOADING_TEXT)
  await runAuthed(
    () => rescanAgents(nodeId, bin),
    (error) => {
      // The bin stays in the input so the same retry can be resubmitted verbatim.
      setRescanFeedback(`${RESCAN_ERROR_PREFIX}${message(error)}`, 'error')
    },
    async () => {
      setRescanFeedback(RESCAN_SUBMITTED_TEXT, 'success')
      await loadAgents()
      if (selectedAgent.value !== null) {
        refreshSelectedAgent(selectedAgent.value)
      }
    },
  )
  rescanningNodeId.value = null
}

/**
 * The rescan replaces rows, so the detail page re-reads its agent from the
 * fresh list instead of keeping a stale snapshot on screen.
 */
function refreshSelectedAgent(current: AgentView): void {
  // A rescan issues new scan ids, so the identity fields are the stable link.
  const fresh = agents.value.find(
    (agent) => agent.node_id === current.node_id && agent.agent_id === current.agent_id,
  )
  if (fresh !== undefined) {
    selectedAgent.value = fresh
  }
}

function openAgent(agent: AgentView): void {
  selectedAgent.value = agent
  agentDetailBin.value = agent.detected_bin ?? undefined
  agentDetailFeedback.value = undefined
  agentDetailOutcome.value = undefined
}

function backToOverview(): void {
  selectedAgent.value = null
  agentDetailBin.value = undefined
  agentDetailFeedback.value = undefined
  agentDetailOutcome.value = undefined
}

/** Shared auth flow: clear previous error, submit, adopt the session, load devices. */
async function authenticate(submit: () => Promise<void>) {
  loginError.value = undefined
  authError.value = undefined
  try {
    await submit()
    authenticated.value = true
    activePage.value = 'home'
    await loadDevices()
    await loadTokens()
    // The sidebar session list follows the authenticated Hub state.
    await loadSessions()
    await loadHome()
  } catch (error) {
    loginError.value = message(error)
  }
}

async function onLogin(password: string) {
  if (password === '') {
    loginError.value = '密码不能为空'
    return
  }
  await authenticate(() => login(password))
}

async function onSetup(token: string, password: string) {
  if (token === '' || password === '') {
    loginError.value = '设置令牌和密码不能为空'
    return
  }
  await authenticate(() => setup(token, password))
}

async function onLogout() {
  try {
    await logout()
    clearSessionState()
    authError.value = undefined
    openPasswordForm.value = false
    passwordError.value = undefined
    loginError.value = undefined
  } catch (error) {
    authError.value = message(error)
  }
}

async function onChangePassword(currentPassword: string, newPassword: string) {
  if (currentPassword === '' || newPassword === '') {
    passwordError.value = '当前密码和新密码不能为空'
    return
  }
  passwordError.value = undefined
  try {
    await changePassword(currentPassword, newPassword)
    openPasswordForm.value = false
    passwordError.value = undefined
  } catch (error) {
    passwordError.value = message(error)
  }
}

const shortcutState = ref(initialShortcutState())
const helpOpen = ref(false)
const helpDialog = ref<HTMLElement | null>(null)
let shortcutTimer: ReturnType<typeof setTimeout> | undefined
/** The element to refocus when the help dialog closes; a DOM ref, not view state. */
let helpTrigger: HTMLElement = document.body

const helpShortcuts = Object.entries(PAGE_SHORTCUTS).map(([key, page]) => ({
  keys: `g ${key}`,
  label: PAGE_LABELS[page],
}))

/** Keeps Tab inside the modal; the only destination is its own close button. */
function onHelpKeydown(event: KeyboardEvent): void {
  if (event.key !== 'Tab' || helpDialog.value === null) {
    return
  }
  const focusable = helpDialog.value.querySelectorAll<HTMLElement>(
    'button, [href], input, select, textarea, [tabindex]:not([tabindex="-1"])',
  )
  const first = focusable[0]
  const last = focusable[focusable.length - 1]
  if (first === undefined || last === undefined) {
    return
  }
  const active = document.activeElement
  if (event.shiftKey && active === first) {
    event.preventDefault()
    last.focus()
  } else if (!event.shiftKey && active === last) {
    event.preventDefault()
    first.focus()
  }
}

function openHelp(): void {
  helpTrigger = document.activeElement as HTMLElement
  helpOpen.value = true
  void nextTick(() => {
    document.getElementById('fd-help-close')?.focus()
  })
}

function closeHelp(): void {
  helpOpen.value = false
  // The workspace is inert while the dialog is open; restore focus only after
  // Vue has removed that attribute, otherwise the browser refuses the focus.
  void nextTick(() => {
    helpTrigger.focus()
  })
}

function clearShortcutTimer(): void {
  if (shortcutTimer !== undefined) {
    clearTimeout(shortcutTimer)
    shortcutTimer = undefined
  }
}

/** Drops a half-typed sequence so `g` cannot linger past its window. */
function resetShortcutSequence(): void {
  clearShortcutTimer()
  shortcutState.value = initialShortcutState()
}

function onKeydown(event: KeyboardEvent): void {
  if (event.key === 'Escape' && helpOpen.value) {
    closeHelp()
    return
  }
  // Typing must always reach the field: the shortcuts never steal keystrokes
  // from an input, a textarea or a contenteditable surface.
  if (event.ctrlKey || event.metaKey || event.altKey || isTypingTarget(event.target)) {
    return
  }
  const step = nextShortcut(shortcutState.value, event.key, Date.now(), authenticated.value)
  shortcutState.value = step.state
  clearShortcutTimer()
  if (step.state.pending) {
    shortcutTimer = setTimeout(resetShortcutSequence, SHORTCUT_SEQUENCE_TIMEOUT_MS)
  }
  if (step.action.kind === 'navigate') {
    event.preventDefault()
    void navigate(step.action.page)
    return
  }
  if (step.action.kind === 'help') {
    event.preventDefault()
    openHelp()
  }
}

onMounted(async () => {
  window.addEventListener('keydown', onKeydown)
  try {
    const state = await probeInitialized()
    externalAccess.value = state.external_access
    if (state.kind === 'authenticated') {
      authenticated.value = true
      await loadDevices()
      await loadTokens()
      return
    }
    initialMode.value = state.kind === 'uninitialized' ? 'setup' : 'login'
  } catch (error) {
    loginError.value = message(error)
  }
})

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKeydown)
  clearShortcutTimer()
  stopEventPolling()
})
</script>

<template>
  <main
    id="app-shell"
    class="fd-shell"
    :class="authenticated ? '' : 'fd-shell--login'"
  >
    <div
      v-if="externalAccess"
      role="alert"
      data-testid="external-access-warning"
      class="external-access-warning"
    >
      {{ EXTERNAL_ACCESS_WARNING }}
    </div>
    <PageShell
      :inert="helpOpen ? '' : undefined"
      :aria-hidden="helpOpen ? 'true' : undefined"
      :authenticated="authenticated"
      :active="activePage"
      :theme="theme"
      :refresh-disabled="loading"
      :refresh-busy="loading"
      :collapsed="sidebarCollapsed"
      :conversations="sidebarConversations"
      :permission-events="selectedSessionEvents"
      @toggle-sidebar="toggleSidebar"
      @open-session="openSession($event)"
      @navigate="navigate($event)"
      @refresh="refreshWorkspace"
      @change-password="openPasswordForm = true"
      @logout="onLogout"
      @set-theme="setTheme"
    >
      <LoginPanel
        v-if="!authenticated"
        :error="loginError ?? authError"
        :initial-mode="initialMode"
        @submit="onLogin"
        @setup="onSetup"
      />
      <template v-else>
        <HomePage
          v-if="activePage === 'home' && selectedSessionId === undefined"
          :projects="projects"
          :view="homeView"
          :loading="homeLoading"
          :error="homeError"
          :feedback="homeFeedback"
          @submit="openHomeDraft"
          @open-session="openSession($event)"
          @open-new-session="openNewConversation"
        />
        <ProjectPage
          v-else-if="activePage === 'project' && projectView === 'list'"
          :projects="projects"
          :bindings="bindings"
          :loading="projectsLoading"
          :error="projectError"
          @create-project="createNewProject"
          @open-task="(projectId) => void openProjectTasks(projectId)"
        />
        <div
          v-else-if="activePage === 'project' && projectView === 'tasks'"
          class="fd-page fd-page--tasks-layout"
        >
          <div class="fd-task__toolbar">
            <label
              class="fd-field"
              for="fd-task-project"
            >
              <span class="fd-label">项目</span>
              <select
                id="fd-task-project"
                v-model="selectedProjectId"
                class="fd-input"
                @change="void loadTasks()"
              >
                <option
                  v-for="project in projects"
                  :key="project.project_id"
                  :value="project.project_id"
                >
                  {{ project.name }}
                </option>
              </select>
            </label>
            <button
              class="fd-button fd-button--quiet"
              type="button"
              @click="projectView = 'list'"
            >
              项目列表
            </button>
          </div>
          <TaskBoard
            :tasks="tasks"
            :executions="executions"
            :project-name="selectedProject?.name ?? ''"
            :loading="tasksLoading"
            :error="taskError"
            @create-task="createNewTask"
            @assign="assign"
            @retry="retry"
            @open-task="(taskId) => { selectedTaskId = taskId; void loadTasks() }"
          />
          <TaskDetail
            v-if="selectedTask !== undefined"
            :task="selectedTask"
            :executions="executions"
            :loading="tasksLoading"
            :error="taskError"
          />
        </div>
        <SettingsPage
          v-else-if="activePage === 'settings'"
          :section="settingsSection"
          @change-section="(section) => { openSection(section); if (section === 'device') void loadDevices(); if (section === 'agent') void loadAgents(); if (section === 'library') void loadTokens() }"
        >
          <template #device>
            <button
              v-if="settingsView === 'join'"
              class="fd-button fd-button--quiet"
              type="button"
              @click="backToDevices"
            >
              返回设备列表
            </button>
            <JoinDevicePage
              v-if="settingsView === 'join'"
              :tokens="tokens"
              :loading="tokensLoading"
              :error="tokenError"
              :retryable="tokenErrorRetryable"
              :feedback="generatedToken"
              :hub-url="hubUrl"
              :external-access="externalAccess"
              @create="createAccessToken"
              @revoke="revokeAccessToken"
              @retry="loadTokens"
              @dismiss="dismissTokenError"
            />
            <AgentDetail
              v-else-if="selectedAgent !== null"
              :agent="selectedAgent"
              :bin-input="agentDetailBin"
              :rescan-loading="rescanningNodeId === selectedAgent.node_id"
              :rescan-feedback="agentDetailOutcome === 'success' ? agentDetailFeedback : undefined"
              :rescan-error="agentDetailOutcome === 'error' ? agentDetailFeedback : undefined"
              @rescan="rescan(selectedAgent.node_id, $event, 'agent')"
              @rescan-input="agentDetailBin = $event"
              @back="backToOverview"
            />
            <DeviceOverview
              v-else
              id="fd-devices-panel"
              :devices="devices"
              :loading="loading"
              :error="deviceError"
              :agents="agents"
              :agents-loading="agentsLoading"
              :agents-error="agentsError"
              :expanded-node-id="expandedNodeId ?? undefined"
              :rescanning-node-id="rescanningNodeId"
              :rescan-feedback="rescanFeedback"
              :renaming-node-id="renamingNodeId"
              :rename-feedback="renameFeedback"
              @retry="loadDevices"
              @toggle-agents="toggleAgents"
              @refresh-agents="loadAgents"
              @rescan="rescan($event.nodeId, $event.bin)"
              @rename="rename($event.nodeId, $event.displayName)"
              @open-agent="openAgent"
              @open-join="openSettingsJoin"
            />
          </template>
          <template #agent>
            <AgentTable
              id="fd-all-agents-panel"
              :agents="agents"
              :loading="agentsLoading"
              :error="agentsError"
              node-id="所有设备"
              @retry="loadAgents"
              @rescan="rescan($event.nodeId, $event.bin)"
            />
          </template>
        </SettingsPage>
        <div
          v-else-if="activePage === 'home' && selectedSessionId !== undefined"
          class="fd-conversation-page"
        >
          <form
            v-if="agents.length > 0"
            class="fd-card fd-conversation__new"
            data-field="new-session"
            @submit.prevent="createNewSession"
          >
            <label
              class="fd-label"
              for="fd-new-session-agent"
            >
              新建会话
            </label>
            <select
              id="fd-new-session-agent"
              :value="newSessionSelection"
              class="fd-input"
              :disabled="newSessionBusy"
              required
              @change="onNewSessionAgentChange"
            >
              <option
                value=""
                disabled
              >
                选择 agent
              </option>
              <option
                v-for="agent in agents"
                :key="`${agent.node_id}:${agent.agent_id}`"
                :value="JSON.stringify({ node_id: agent.node_id, agent_id: agent.agent_id })"
              >
                {{ agent.agent_id }} @ {{ agent.node_id }}
              </option>
            </select>
            <label
              class="fd-visually-hidden"
              for="fd-new-session-cwd"
            >
              工作目录
            </label>
            <input
              id="fd-new-session-cwd"
              v-model="newSessionCwd"
              class="fd-input"
              type="text"
              placeholder="工作目录，例如 /work"
              :disabled="newSessionBusy"
              required
            >
            <button
              class="fd-button fd-button--primary"
              type="submit"
              :disabled="
                newSessionBusy || newSessionAgentId === '' || newSessionNodeId === '' || newSessionCwd === ''
              "
            >
              新建
            </button>
            <button
              v-if="canImportSessions"
              class="fd-button fd-button--quiet"
              type="button"
              data-action="import-session"
              :disabled="newSessionBusy"
              @click="openImportDialog"
            >
              导入会话
            </button>
            <p
              v-if="newSessionError"
              class="fd-error"
              role="alert"
              data-field="new-session-error"
            >
              {{ newSessionError }}
            </p>
          </form>
          <div
            v-else
            class="fd-card fd-conversation__new"
            data-field="new-session-empty"
          >
            <p class="fd-state-line">
              设备上还没有 agent，请先到设备概览确认接入
            </p>
            <button
              class="fd-button fd-button--primary"
              type="button"
              data-action="browse-devices"
              @click="openSettingsDevice"
            >
              去设备概览
            </button>
          </div>
          <ConversationWorkspace
            :session-id="selectedSessionId"
            :session-label="selectedSessionLabel"
            :events="selectedSessionEvents"
            :loading="sessionEventsLoading"
            :error="sessionEventsError"
            :sendable="selectedSessionId !== undefined"
            :draft="sessionDraft"
            :send-error="sessionSendError"
            @retry="retrySelectedSession($event)"
            @browse-agents="openSettingsAgent"
            @send="sendSessionPrompt"
            @cancel="cancelSessionPrompt"
            @update:draft="sessionDraft = $event"
          />
        </div>
        <p
          v-if="authError"
          class="fd-error"
          role="alert"
        >
          {{ authError }}
        </p>
        <PasswordForm
          v-if="openPasswordForm"
          :error="passwordError"
          @submit="onChangePassword"
          @cancel="openPasswordForm = false"
        />
      </template>
    </PageShell>
    <SessionImportDialog
      :open="importDialogOpen"
      :sessions="importSessions"
      :loading="importLoading"
      :error="importError"
      @close="closeImportDialog"
      @import="confirmSessionImport($event)"
    />
    <section
      v-if="helpOpen"
      ref="helpDialog"
      class="fd-help"
      data-testid="shortcut-help"
      role="dialog"
      aria-modal="true"
      aria-labelledby="fd-help-title"
      @keydown="onHelpKeydown"
    >
      <header class="fd-help__header">
        <h2 id="fd-help-title">
          键盘快捷键
        </h2>
        <button
          id="fd-help-close"
          class="fd-button fd-button--quiet"
          type="button"
          @click="closeHelp()"
        >
          关闭
        </button>
      </header>
      <dl class="fd-help__list">
        <template
          v-for="shortcut in helpShortcuts"
          :key="shortcut.keys"
        >
          <dt>{{ shortcut.keys }}</dt>
          <dd>{{ shortcut.label }}</dd>
        </template>
        <dt>?</dt>
        <dd>打开本面板</dd>
        <dt>Esc</dt>
        <dd>关闭本面板</dd>
      </dl>
    </section>
  </main>
</template>

<style scoped>
.fd-help {
  position: fixed;
  right: var(--fd-space-5);
  bottom: var(--fd-space-5);
  z-index: 10;
  min-width: 20rem;
  padding: var(--fd-space-4);
  border: var(--fd-border-width) solid var(--fd-border-strong);
  border-radius: var(--fd-radius);
  background: var(--fd-surface-raised);
  box-shadow: var(--fd-shadow-raised);
  color: var(--fd-text);
}

.fd-help__header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--fd-space-4);
  margin-bottom: var(--fd-space-3);
}

.fd-help__header h2 {
  margin: 0;
  font-size: var(--fd-font-lg);
  line-height: var(--fd-line-lg);
}

.fd-help__list {
  display: grid;
  grid-template-columns: auto 1fr;
  gap: var(--fd-space-2) var(--fd-space-4);
  margin: 0;
}

.fd-help__list dt {
  font-family: var(--fd-font-mono);
  color: var(--fd-accent);
}

.fd-help__list dd {
  margin: 0;
  color: var(--fd-text-muted);
}

.external-access-warning {
  border: var(--fd-border-width) solid var(--fd-danger);
  background: var(--fd-surface-raised);
  color: var(--fd-danger);
  padding: var(--fd-space-3) var(--fd-space-4);
  font-weight: 600;
  text-align: center;
}
</style>
