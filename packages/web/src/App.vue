<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, type Ref } from 'vue'
import {
  archiveProject,
  assignTask,
  cancelSession,
  changePassword,
  createCredential,
  deleteCredential,
  createProject,
  createProjectRepo,
  createRemote,
  createSession,
  createTask,
  createToken,
  closeSession,
  demoteSession,
  EXTERNAL_ACCESS_WARNING,
  fetchAgentSessions,
  fetchAgents,
  fetchBindings,
  fetchCredentials,
  fetchDevices,
  fetchExecutions,
  fetchOutbox,
  fetchProjectRepo,
  fetchProjects,
  fetchRemotes,
  fetchSessionEvents,
  fetchSessions,
  fetchTasks,
  fetchTokens,
  login,
  logout,
  fetchTaskDiff,
  probeInitialized,
  promoteSession,
  REPO_NOT_CREATED_MESSAGE,
  renameDevice,
  rescanAgents,
  restoreProject,
  retryTask,
  revokeToken,
  SESSION_EXPIRED_MESSAGE,
  pushRemote,
  requeueOutbox,
  sendPrompt,
  setup,
  importSession,
  TASK_STATE_INVALID_MESSAGE,
  HTTP_CONFLICT,
  type AgentView,
  type AgentSessionView,
  type BindingView,
  type ConversationEvent,
  type CreateCredentialRequest,
  type CreateRemoteRequest,
  type DiffView,
  type ExecutionView,
  type OutboxEntryView,
  type ProjectRepoView,
  type ProjectView,
  type RemoteView,
  type RepoCredentialView,
  type SessionView,
  type TaskDraft,
  type TaskView,
  type TokenView,
  type UpdateTaskAllowListsRequest,
  updateTaskAllowLists,
} from './api'
import JoinDevicePage from './components/JoinDevicePage.vue'
import DeviceOverview from './components/DeviceOverview.vue'
import AgentDetail from './components/AgentDetail.vue'
import BrandMark from './components/BrandMark.vue'
import PageShell from './components/PageShell.vue'
import ConversationWorkspace from './components/ConversationWorkspace.vue'
import PermissionPanel from './components/PermissionPanel.vue'
import ProjectPage from './components/ProjectPage.vue'
import SessionImportDialog from './components/SessionImportDialog.vue'
import TaskDetail from './components/TaskDetail.vue'
import { RESCAN_ERROR_PREFIX, RESCAN_LOADING_TEXT, RESCAN_SUBMITTED_TEXT } from './text'
import type { DeviceView } from './device-status'
import { PAGE_LABELS, PAGE_SHORTCUTS, chatHash, pageFromHash, pageHash, projectHash, projectIdFromHash, sessionIdFromHash, type PageKey } from './page-key'
import type { Theme } from './theme'
import { applyTheme, loadTheme, resolveTheme, saveTheme } from './theme'
import {
  SHORTCUT_SEQUENCE_TIMEOUT_MS,
  initialShortcutState,
  isTypingTarget,
  nextShortcut,
} from './shortcuts'
import LoginPanel, { type AuthMode } from './components/LoginPanel.vue'
import PasswordForm from './components/PasswordForm.vue'
import SettingsPage from './components/SettingsPage.vue'
import { useAppSettings } from './use-app-settings'
import { syncFeedback } from './code-area'
import { AGENT_STATE_PRESENTATION, hasUsableAgent, isAgentUsable, NO_USABLE_AGENT_MESSAGE } from './agent-state'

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
/** Assign/retry failures survive the post-action `loadTasks()` refresh (FD-02). */
const taskActionError = ref<string | undefined>(undefined)
/** Detail-drawer allow-list edit: in-flight flag plus its own error slot so a
 *  failed save (409 included) stays visible in the drawer that raised it. */
const taskAllowListSaving = ref(false)
const taskAllowListError = ref<string | undefined>(undefined)
/** Code area is project-scoped like tasks; diff additionally scopes to the open task. */
const repo = ref<ProjectRepoView | null>(null)
const remotes = ref<RemoteView[]>([])
const credentials = ref<RepoCredentialView[]>([])
const outbox = ref<OutboxEntryView[]>([])
const codeAreaLoading = ref(false)
const codeAreaError = ref<string | undefined>(undefined)
const codeAreaFeedback = ref<string | undefined>(undefined)
const taskDiff = ref<DiffView | null>(null)
const taskDiffLoading = ref(false)
const taskDiffError = ref<string | undefined>(undefined)
const selectedProjectId = ref<string | null>(null)
const selectedTaskId = ref<string | null>(null)
const activePage = ref<PageKey>(pageFromHash(window.location.hash))
/** Legacy conversation overlay flag; kept false by the chat page (URL owns deep links). */
const conversationOpen = ref(false)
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
/** null = the device overview; the detail page needs a concrete agent. */
const selectedAgent = ref<AgentView | null>(null)
const agentDetailBin = ref<string | undefined>(undefined)
const agentDetailFeedback = ref<string | undefined>(undefined)
/** Structured rescan result; the feedback copy is display-only, never a state signal. */
const agentDetailOutcome = ref<'success' | 'error' | undefined>(undefined)
/** No agent-note API exists yet: this reuses the device rename entry with the agent's node id. */
const agentNoteEditingNodeId = ref<string | null>(null)
const agentNoteDraft = ref('')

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
/**
 * New-session creation lives in a collapsible panel in the session-list head
 * (L181): it stays folded until the user asks for it, and folds again once a
 * session is selected so the message stream owns the main column.
 */
const newSessionPanelOpen = ref(false)
/**
 * True only while the selected session carries a permission request event.
 * The right rail renders only then (L179): without a request the chat shell
 * drops its 240px column and the main column takes the full width.
 */
const hasPermissionRequest = computed(() =>
  selectedSessionEvents.value.some((event) => event.kind.toLowerCase().includes('permission')),
)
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
/**
 * No usable (`ready`) agent anywhere: every row is `missing`/`unavailable`/
 * `unknown`, so the new-session form must not offer a creation. An empty
 * list (nothing loaded yet) is not this state; the form stays hidden then.
 */
const noUsableAgent = computed(() => agents.value.length > 0 && !hasUsableAgent(agents.value))
const firstUnavailableNodeId = computed(() =>
  agents.value.find((agent) => !isAgentUsable(agent.state))?.node_id,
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
  return `${scheme}://${window.location.host}/ws`
})

const projectPageSelectedId = computed(() => selectedProjectId.value ?? undefined)
const selectedTask = computed(() =>
  tasks.value.find((task) => task.task_id === selectedTaskId.value),
)

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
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
  agentNoteEditingNodeId.value = null
  agentNoteDraft.value = ''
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
  newSessionPanelOpen.value = false
  resetImportState()
  sessionEpoch += 1
  resetSlot(deviceLoad)
  resetSlot(agentLoad)
  resetSlot(sessionLoad)
  externalAccess.value = false
  projects.value = []
  bindings.value = []
  projectsLoading.value = false
  projectError.value = undefined
  tasks.value = []
  executions.value = []
  tasksLoading.value = false
  taskError.value = undefined
  repo.value = null
  remotes.value = []
  credentials.value = []
  outbox.value = []
  codeAreaLoading.value = false
  codeAreaError.value = undefined
  codeAreaFeedback.value = undefined
  taskDiff.value = null
  taskDiffLoading.value = false
  taskDiffError.value = undefined
  selectedProjectId.value = null
  selectedTaskId.value = null
  taskActionError.value = undefined
  activePage.value = 'chat'
  conversationOpen.value = false
  backToDevices()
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
  errorPrefix = '',
): Promise<void> {
  if (slot.current) {
    await slot.current
    return
  }
  const pending = withLoader(loading, error, errorPrefix, fetch, onSuccess)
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
const sessionLoad: LoadSlot = { current: undefined }

function loadDevices(): Promise<void> {
  return withInFlight(deviceLoad, loading, deviceError, fetchDevices, (value) => {
    devices.value = value
  })
}

/**
 * One Hub-wide request; each expanded device filters locally by node_id.
 * Cached reads skip the fetch while a list is held; explicit refresh paths
 * (rescan success, retry after a failed read) pass `force` to bypass it.
 */
function loadAgents(force = false): Promise<void> {
  if (!force && agents.value.length > 0) {
    return Promise.resolve()
  }
  return withInFlight(agentLoad, agentsLoading, agentsError, fetchAgents, (value) => {
    agents.value = value
  })
}

/** Bindings belong to the selected project's board/list. */
async function loadBindings(projectId: string): Promise<void> {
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

/** Stage 1 project list for the project page; bindings remain project-page only. */
async function loadProjects(): Promise<void> {
  await withLoader(
    projectsLoading,
    projectError,
    '',
    fetchProjects,
    (value) => {
      projects.value = value
    },
  )
}

/** Repository rows are read together with tasks so the code area never lags. */
async function loadCodeArea(): Promise<void> {
  const projectId = selectedProjectId.value
  const project = projects.value.find((item) => item.project_id === projectId)
  // Code-area endpoints are provisioned only for has_code projects; a plain
  // project must show a clean board instead of a 404 from those endpoints.
  if (projectId === null || project?.has_code !== true) {
    repo.value = null
    remotes.value = []
    credentials.value = []
    outbox.value = []
    codeAreaError.value = undefined
    return
  }
  await withLoader(
    codeAreaLoading,
    codeAreaError,
    '',
    async () => {
      let repoRow: ProjectRepoView | null = null
      try {
        repoRow = await fetchProjectRepo(projectId)
      } catch (caught) {
        if (!(caught instanceof Error && caught.message === REPO_NOT_CREATED_MESSAGE)) {
          throw caught
        }
      }
      const [credentialRows, remoteRows, outboxRows] = await Promise.all([
        fetchCredentials(projectId),
        fetchRemotes(projectId),
        fetchOutbox(projectId),
      ])
      return { repoRow, credentialRows, remoteRows, outboxRows }
    },
    (value) => {
      repo.value = value.repoRow
      credentials.value = value.credentialRows
      remotes.value = value.remoteRows
      outbox.value = value.outboxRows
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
  // A fresh read supersedes a stale action failure; assign/retry set it
  // again after this refresh when their own request failed.
  taskActionError.value = undefined
  await withLoader(
    tasksLoading,
    taskError,
    '',
    () => fetchTasks(projectId),
    (value) => {
      // Opening a board shows every task; details stay closed until clicked.
      tasks.value = value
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

/** The drawer diff is read alongside executions; no branch means no diff. */
async function loadTaskDiff(projectId: string, taskId: string): Promise<void> {
  await withLoader(
    taskDiffLoading,
    taskDiffError,
    '',
    () => fetchTaskDiff(projectId, taskId),
    (value) => {
      taskDiff.value = value
    },
    {
      onFailure: () => {
        taskDiff.value = null
      },
    },
  )
}

/** Create the project's repo, then reload the code area to show it. */
async function createRepo(): Promise<void> {
  const projectId = selectedProjectId.value
  if (projectId === null) {
    return
  }
  await runAuthed(
    () => createProjectRepo(projectId),
    (caught) => {
      codeAreaError.value = message(caught)
    },
    async () => {
      codeAreaError.value = undefined
      await loadCodeArea()
    },
  )
}

/** Record a credential; the response row only ever carries its fingerprint. */
async function createCredentialAndReload(request: CreateCredentialRequest): Promise<void> {
  const projectId = selectedProjectId.value
  if (projectId === null) {
    return
  }
  await runAuthed(
    () => createCredential(projectId, request),
    (caught) => {
      codeAreaError.value = message(caught)
    },
    async () => {
      codeAreaError.value = undefined
      await loadCodeArea()
    },
  )
}

/** Bind a remote to the repository and its credentials, then reload. */
async function createRemoteAndReload(request: CreateRemoteRequest): Promise<void> {
  const projectId = selectedProjectId.value
  if (projectId === null) {
    return
  }
  await runAuthed(
    () => createRemote(projectId, request),
    (caught) => {
      codeAreaError.value = message(caught)
    },
    async () => {
      codeAreaError.value = undefined
      await loadCodeArea()
    },
  )
}

/** Delete one pooled credential, then reload the code area. */
async function deleteCredentialAndReload(credentialId: string): Promise<void> {
  const projectId = selectedProjectId.value
  if (projectId === null) {
    return
  }
  await runAuthed(
    () => deleteCredential(projectId, credentialId),
    (caught) => {
      codeAreaError.value = message(caught)
    },
    async () => {
      codeAreaError.value = undefined
      await loadCodeArea()
    },
  )
}

/** Re-queue one failed outbox row, then reload the code area. */
async function retryOutboxAndReload(outboxId: string): Promise<void> {
  const projectId = selectedProjectId.value
  if (projectId === null) {
    return
  }
  await runAuthed(
    () => requeueOutbox(projectId, outboxId),
    (caught) => {
      codeAreaError.value = message(caught)
    },
    async () => {
      codeAreaError.value = undefined
      await loadCodeArea()
    },
  )
}

/** Enqueue one push of the open task's branch; the outbox row is the ack. */
async function pushSelectedTaskBranch(remoteId: string): Promise<void> {
  const projectId = selectedProjectId.value
  const diff = taskDiff.value
  if (projectId === null || diff === null || diff.branch_name === null) {
    return
  }
  await runAuthed(
    () => pushRemote(remoteId, diff.branch_name as string, diff.head_sha),
    (caught) => {
      codeAreaError.value = message(caught)
    },
    async (result) => {
      codeAreaFeedback.value = syncFeedback(result)
      codeAreaError.value = undefined
      await loadCodeArea()
    },
  )
}

async function createNewProject(value: { name: string, has_code: boolean }): Promise<void> {
  await runAuthed(
    () => createProject(value),
    (caught) => {
      projectError.value = message(caught)
    },
    async (created) => {
      projects.value = [created, ...projects.value]
      selectedProjectId.value = created.project_id
      // A new project owns a fresh board: drop the previous project's rows
      // before loading its bindings/tasks so stale tasks never flash (FD-06).
      tasks.value = []
      executions.value = []
      selectedTaskId.value = null
      taskActionError.value = undefined
      await loadBindings(created.project_id)
      await loadTasks()
    },
  )
}

async function createNewTask(value: TaskDraft): Promise<void> {
  const projectId = selectedProjectId.value
  if (projectId === null) {
    return
  }
  // The hub's TaskRequest already accepts both allow-lists, so they ride
  // along with createTask; an empty selection omits the key entirely and
  // dispatch later refuses with the hub's explicit empty-list reason.
  const request: Parameters<typeof createTask>[1] = {
    title: value.title,
    prompt: value.prompt,
    done_when_description: value.done_when_description,
  }
  if (value.allowed_node_ids !== undefined && value.allowed_node_ids.length > 0) {
    request.allowed_node_ids = value.allowed_node_ids
  }
  if (value.allowed_agent_ids !== undefined && value.allowed_agent_ids.length > 0) {
    request.allowed_agent_ids = value.allowed_agent_ids
  }
  await runAuthed(
    () => createTask(projectId, request),
    (caught) => {
      taskError.value = message(caught)
    },
    (created) => {
      tasks.value = [created, ...tasks.value]
      selectedTaskId.value = created.task_id
      void loadTasks()
    },
  )
}

async function archiveSelectedProject(projectId: string): Promise<void> {
  await runAuthed(
    () => archiveProject(projectId),
    (caught) => {
      projectError.value = `归档项目失败：${message(caught)}`
    },
    async () => {
      selectedProjectId.value = null
      selectedTaskId.value = null
      await refreshWorkspace()
    },
  )
}

async function restoreSelectedProject(projectId: string): Promise<void> {
  await runAuthed(
    () => restoreProject(projectId),
    (caught) => {
      projectError.value = `还原项目失败：${message(caught)}`
    },
    async (restored) => {
      selectedProjectId.value = restored.project_id
      selectedTaskId.value = null
      tasks.value = []
      executions.value = []
      await loadProjects()
      await loadBindings(restored.project_id)
      await loadTasks()
      await loadCodeArea()
    },
  )
}

async function openTaskDetail(taskId: string): Promise<void> {
  selectedTaskId.value = taskId
  const projectId = selectedProjectId.value
  await loadTasks()
  if (projectId !== null) {
    await loadTaskDiff(projectId, taskId)
  }
}

function closeTaskDetail(): void {
  selectedTaskId.value = null
  taskDiff.value = null
  taskDiffLoading.value = false
  taskDiffError.value = undefined
  taskAllowListSaving.value = false
  taskAllowListError.value = undefined
}

/** The hub 409s a non-pending task (`非法任务状态迁移`); when its error body
 *  is absent the bare `HTTP 409` fallback still needs the conflict wording. */
function allowListConflictText(caught: unknown): string {
  const text = message(caught)
  return text === TASK_STATE_INVALID_MESSAGE || text === `HTTP ${HTTP_CONFLICT}`
    ? '任务已不是待派发状态，无法修改白名单，请刷新后重试'
    : `保存白名单失败：${text}`
}

async function updateSelectedTaskAllowLists(
  value: UpdateTaskAllowListsRequest,
): Promise<void> {
  const taskId = selectedTaskId.value
  if (taskId === null) {
    return
  }
  taskAllowListSaving.value = true
  taskAllowListError.value = undefined
  let actionError: string | undefined
  await runAuthed(
    () => updateTaskAllowLists(taskId, value),
    (caught) => {
      actionError = allowListConflictText(caught)
      taskAllowListError.value = actionError
    },
    async (updated) => {
      // The PATCH answer is the server row: write it back at once, then
      // refresh so the board and the open drawer agree with the hub.
      const index = tasks.value.findIndex((task) => task.task_id === updated.task_id)
      if (index !== -1) {
        const next = tasks.value.slice()
        next[index] = updated
        tasks.value = next
      }
      await loadTasks()
    },
  )
  taskAllowListSaving.value = false
  // `loadTasks` above cleared the action error at refresh start; surface the
  // save failure again so a 409 is not silently swallowed (see `assign`).
  if (actionError !== undefined) {
    taskAllowListError.value = actionError
  }
}

async function assign(taskId: string): Promise<void> {
  taskActionError.value = undefined
  let actionError: string | undefined
  await runAuthed(
    () => assignTask(taskId),
    (caught) => {
      actionError = message(caught)
      taskActionError.value = actionError
    },
    () => undefined,
  )
  await loadTasks()
  // `loadTasks` clears the action error at refresh start; restore the
  // failure captured above so a 409 is not silently swallowed.
  if (actionError !== undefined) {
    taskActionError.value = actionError
  }
}

async function retry(taskId: string): Promise<void> {
  taskActionError.value = undefined
  let actionError: string | undefined
  await runAuthed(
    () => retryTask(taskId),
    (caught) => {
      actionError = message(caught)
      taskActionError.value = actionError
    },
    () => undefined,
  )
  await loadTasks()
  if (actionError !== undefined) {
    taskActionError.value = actionError
  }
}

/**
 * Sessions are read lazily. A 404 from an older Hub resolves to an empty list
 * inside `fetchSessions`, so the page reports no session instead of guessing.
 */
async function loadSessions(): Promise<void> {
  await withInFlight(sessionLoad, sessionsLoading, sessionError, fetchSessions, (value) => {
    sessions.value = value
  }, '读取会话失败：')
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

/**
 * `agent @ node` per session; the conversation list and header share it.
 * `label` is the short form shown inline (agent + 8-char node prefix, L180);
 * `fullLabel` keeps the whole `agent @ node_id` for the `title` tooltip so
 * the full fingerprint stays reachable without crowding the narrow column.
 */
const sessionRows = computed(() =>
  sessions.value.map((session) => ({
    session_id: session.session_id,
    label: `${session.agent_id} @ ${session.node_id.slice(0, 8)}`,
    fullLabel: `${session.agent_id} @ ${session.node_id}`,
    agentId: session.agent_id,
    nodeId: session.node_id,
    createdAt: session.created_at,
    updatedAt: session.updated_at,
  })),
)

const selectedSession = computed(() =>
  sessions.value.find((session) => session.session_id === selectedSessionId.value),
)

const selectedSessionLabel = computed<string | undefined>(() =>
  sessionRows.value.find((row) => row.session_id === selectedSessionId.value)?.label,
)

const selectedSessionFullLabel = computed<string | undefined>(() =>
  sessionRows.value.find((row) => row.session_id === selectedSessionId.value)?.fullLabel,
)

/**
 * Header metadata that survives a reload. The Hub's `SessionView` carries no
 * live status/mode/model field, so nothing is invented here: duration is the
 * span between creation and the newest event (or now while open), and the
 * running state is read from the last rendered event kind.
 */
const selectedSessionMeta = computed(() => {
  const session = selectedSession.value
  if (session === undefined) {
    return undefined
  }
  const last = selectedSessionEvents.value[selectedSessionEvents.value.length - 1]
  const endMs = Math.max(session.created_at, last?.fd_finished_at ?? session.updated_at)
  return {
    sessionId: session.session_id,
    agentId: session.agent_id,
    nodeId: session.node_id,
    createdAt: session.created_at,
    updatedAt: session.updated_at,
    durationLabel: sessionDurationLabel(session.created_at, endMs),
    stateLabel: last === undefined ? '已打开' : last.kind.toLowerCase().includes('error') ? '有错误' : '进行中',
  }
})

/** Sessions not yet promoted are the rail's draft bucket; promotion moves them out. */
const draftSessions = computed(() =>
  sessionRows.value.map((session) => ({
    sessionId: session.session_id,
    label: session.label,
    title: session.fullLabel,
  })),
)

const railSessions = computed(() => draftSessions.value.slice(0, 3))

function openDraftProject(): void {
  closeConversation()
  selectedProjectId.value = null
  selectedTaskId.value = null
  activatePage('projects')
}

/** cwd is not on SessionView; the creation-time value is remembered per session. */
const sessionCwdById = ref<Record<string, string>>({})
const selectedSessionCwd = computed(() => {
  const id = selectedSessionId.value
  return id === undefined ? undefined : sessionCwdById.value[id]
})

const sessionModelById = ref<Record<string, string>>({})
const selectedSessionModel = computed(() => {
  const id = selectedSessionId.value
  return id === undefined ? undefined : sessionModelById.value[id]
})

const selectedSessionImageCapable = computed(() => {
  const meta = selectedSessionMeta.value
  if (meta === undefined) {
    return false
  }
  const agent = agents.value.find((item) => item.node_id === meta.nodeId && item.agent_id === meta.agentId)
  return agent !== undefined && agent.capabilities.includes('prompt/image')
})

const selectedSessionChangedFiles = computed(() => {
  // Tool calls carry title/input text only (ToolCallView), so changed files
  // are the paths named in edit-like calls. Nothing is invented: a call
  // without a path-like token contributes no file.
  const files = new Set<string>()
  for (const event of selectedSessionEvents.value) {
    const call = event.tool_call
    if (call === null) {
      continue
    }
    const haystack = `${call.title} ${call.input}`.toLowerCase()
    if (!haystack.includes('edit') && !haystack.includes('write') && !haystack.includes('patch')) {
      continue
    }
    for (const token of `${call.title} ${call.input}`.split(/[\s"']+/)) {
      const trimmed = token.trim().replace(/[,;:]+$/, '')
      if (trimmed.startsWith('/') || (trimmed.includes('/') && trimmed.includes('.'))) {
        files.add(trimmed)
      }
    }
  }
  return [...files]
})

function sessionDurationLabel(startMs: number, endMs: number): string {
  const seconds = Math.max(0, Math.floor((endMs - startMs) / 1000))
  if (seconds < 60) {
    return `${seconds} 秒`
  }
  const minutes = Math.floor(seconds / 60)
  if (minutes < 60) {
    return `${minutes} 分钟`
  }
  const hours = Math.floor(minutes / 60)
  return `${hours} 小时 ${minutes % 60} 分钟`
}

async function retrySelectedSession(sessionId: string): Promise<void> {
  if (sessionId === selectedSessionId.value) {
    await loadSessionEvents(sessionId)
  }
}

async function openSession(sessionId: string): Promise<void> {
  if (sessionId === selectedSessionId.value) {
    // Deep-link entry with the same id still needs the URL folded to the
    // canonical `#/chat/<id>` form below.
    if (window.location.hash !== chatHash(sessionId)) {
      window.location.hash = chatHash(sessionId)
    }
    return
  }
  stopEventPolling()
  sessionEpoch += 1
  selectedSessionId.value = sessionId
  rememberedSessionId = sessionId
  conversationOpen.value = true
  if (window.location.hash !== chatHash(sessionId)) {
    window.location.hash = chatHash(sessionId)
  }
  selectedSessionEvents.value = []
  sessionEventsError.value = undefined
  sessionDraft.value = ''
  sessionSendError.value = undefined
  // A selected session owns the main column: fold the new-session panel (L181).
  newSessionPanelOpen.value = false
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

/** Creates a session, refreshes the session list, and opens the conversation. */
async function createNewSession(): Promise<void> {
  if (noUsableAgent.value) {
    newSessionError.value = NO_USABLE_AGENT_MESSAGE
    return
  }
  newSessionBusy.value = true
  newSessionError.value = undefined
  await runAuthed(
    () => createSession(newSessionAgentId.value, newSessionNodeId.value, newSessionCwd.value),
    (error) => {
      newSessionError.value = `新建会话失败：${message(error)}`
    },
    async (created) => {
      const nodeId = newSessionNodeId.value
      sessionCwdById.value = { ...sessionCwdById.value, [created.session_id]: newSessionCwd.value }
      if (nodeId !== '') {
        rememberCwd(nodeId, newSessionCwd.value)
      }
      newSessionAgentId.value = ''
      newSessionNodeId.value = ''
      newSessionCwd.value = ''
      // openSession folds the panel; keep it folded even if that returns early.
      newSessionPanelOpen.value = false
      await loadSessions()
      await openSession(created.session_id)
    },
  )
  newSessionBusy.value = false
}

/** Detail-page entry: preselect the current agent, then open the existing import dialog. */
async function importSessionsFromAgent(): Promise<void> {
  const agent = selectedAgent.value
  if (agent === null) {
    return
  }
  newSessionNodeId.value = agent.node_id
  newSessionAgentId.value = agent.agent_id
  await openNewConversation()
  await openImportDialog()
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

async function closeSelectedSession(): Promise<void> {
  const sessionId = selectedSessionId.value
  if (sessionId === undefined || sessionId === '') {
    return
  }
  sessionSendError.value = undefined
  await runAuthed(
    () => closeSession(sessionId),
    (error) => {
      sessionSendError.value = `释放失败：${message(error)}`
    },
    async () => {
      await loadSessions()
      selectedSessionId.value = undefined
      selectedSessionEvents.value = []
      sessionDraft.value = ''
      stopEventPolling()
      activatePage('chat')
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

/** The detail page has no note field/API; expose the closest existing rename entry. */
function editAgentNote(): void {
  const agent = selectedAgent.value
  if (agent === null) {
    return
  }
  agentNoteEditingNodeId.value = agent.node_id
  agentNoteDraft.value = devices.value.find((device) => device.node_id === agent.node_id)?.display_name ?? ''
  renameFeedback.value = undefined
}

function closeAgentNoteEditor(): void {
  agentNoteEditingNodeId.value = null
  agentNoteDraft.value = ''
  renameFeedback.value = undefined
}

async function submitAgentNote(): Promise<void> {
  const nodeId = agentNoteEditingNodeId.value
  if (nodeId === null) {
    return
  }
  await rename(nodeId, agentNoteDraft.value)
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
  if (activePage.value === 'chat') {
    await loadSessions()
    await loadAgents()
    const sessionId = selectedSessionId.value
    if (sessionId !== undefined && sessionId !== '') {
      await loadSessionEvents(sessionId)
    }
  }
  if (activePage.value === 'projects') {
    await loadProjects()
    if (selectedProjectId.value !== null) {
      await loadTasks()
      await loadCodeArea()
      const projectId = selectedProjectId.value
      const taskId = selectedTaskId.value
      if (projectId !== null && taskId !== null) {
        await loadTaskDiff(projectId, taskId)
      }
    }
  }
  if (activePage.value === 'devices') {
    await loadAgents()
    if (settingsSection.value === 'library') {
      await loadTokens()
    }
  }
}

/** Keeps the URL in step with the visible page without a router dependency. */
function setPageHash(page: PageKey): void {
  const next = pageHash(page)
  if (window.location.hash !== next) {
    window.location.hash = next
  }
}

/** Sets both the reactive page and its URL; hashchange then sees the same page. */
function activatePage(page: PageKey): void {
  activePage.value = page
  setPageHash(page)
}

/** Leaves the independent conversation view and clears any selected session. */
function closeConversation(): void {
  conversationOpen.value = false
  selectedSessionId.value = undefined
  stopEventPolling()
  selectedSessionEvents.value = []
  sessionEventsError.value = undefined
  sessionDraft.value = ''
  sessionSendError.value = undefined
}

/** Last opened session, remembered across page switches so returning to chat restores it. */
let rememberedSessionId: string | undefined

/** Page-specific reads shared by explicit navigation and URL/history changes. */
async function loadPageData(page: PageKey): Promise<void> {
  if (selectedSessionId.value !== undefined && selectedSessionId.value !== '') {
    rememberedSessionId = selectedSessionId.value
  }
  closeConversation()
  if (page === 'chat') {
    await loadSessions()
    await loadAgents()
    await syncSessionFromHash()
    const named = sessionIdFromHash(window.location.hash)
    if (named === undefined && rememberedSessionId !== undefined && selectedSessionId.value !== rememberedSessionId) {
      if (sessions.value.some((session) => session.session_id === rememberedSessionId)) {
        await openSession(rememberedSessionId)
      }
    }
    return
  }
  if (page === 'projects') {
    await loadProjects()
    await syncProjectFromHash()
    return
  }
  // Devices owns the device list, inline agents, the join flow and the
  // library slot; read what its sections show.
  const section = settingsSection.value
  const keepJoin = section === 'device' && settingsView.value === 'join'
  if (keepJoin) {
    openJoin()
  } else {
    openSection(section)
  }
  await loadDevices()
  await loadAgents()
  await loadTokens()
}

/** `#/chat/<id>` deep link: land on the named session once the list is known. */
async function syncSessionFromHash(): Promise<void> {
  const sessionId = sessionIdFromHash(window.location.hash)
  if (sessionId === undefined) {
    return
  }
  if (!sessions.value.some((session) => session.session_id === sessionId)) {
    return
  }
  await openSession(sessionId)
}

/** `#/projects/<id>` deep link: select the named project without a second click. */
async function syncProjectFromHash(): Promise<void> {
  const projectId = projectIdFromHash(window.location.hash)
  if (projectId === undefined) {
    return
  }
  if (!projects.value.some((project) => project.project_id === projectId)) {
    return
  }
  await openProjectTasks(projectId)
}

async function navigate(page: PageKey): Promise<void> {
  activatePage(page)
  await loadPageData(page)
}

/** Applies the current hash after login or an authenticated cold start. */
async function syncPageFromHash(): Promise<void> {
  const page = pageFromHash(window.location.hash)
  activePage.value = page
  await loadPageData(page)
}

function onHashChange(): void {
  const page = pageFromHash(window.location.hash)
  if (page === activePage.value) {
    void syncDeepLink()
    return
  }
  activePage.value = page
  void loadPageData(page)
}

/** Same-page deep links (`#/chat/<id>` while already on chat) still switch context. */
async function syncDeepLink(): Promise<void> {
  if (activePage.value === 'chat') {
    await syncSessionFromHash()
  }
  if (activePage.value === 'projects') {
    await syncProjectFromHash()
  }
}

async function openProjectTasks(projectId: string): Promise<void> {
  closeConversation()
  selectedProjectId.value = projectId
  selectedTaskId.value = null
  closeTaskDetail()
  // Deep links own the hash here. `activatePage('projects')` would first
  // rewrite `#/projects/<id>` to `#/projects`, whose hashchange calls back
  // into this function and ping-pongs until the test runner times out.
  activePage.value = 'projects'
  if (window.location.hash !== projectHash(projectId)) {
    window.location.hash = projectHash(projectId)
  }
  // The rail can select a project before the project list has been read on
  // this page; the board's code area is derived from that list, so load it
  // here instead of relying on a hashchange round trip.
  if (projects.value.length === 0) {
    await loadProjects()
  }
  await loadBindings(projectId)
  await loadTasks()
  await loadCodeArea()
}

async function openDevicesAgent(): Promise<void> {
  openSection('device')
  await navigate('devices')
}

async function openSettingsJoin(): Promise<void> {
  openJoin()
  await navigate('devices')
}

/**
 * Rail search / Cmd+K target: the chat page owns the composer, so land
 * there and keep the URL canonical; the composer textarea takes focus.
 */
async function focusChatComposer(): Promise<void> {
  // Preserve the open session: `navigate('chat')` -> `loadPageData` ->
  // `closeConversation()` would clear it and unmount the composer before
  // focus. Land on chat without tearing the conversation down.
  const sessionId = selectedSessionId.value
  const wasChat = activePage.value === 'chat'
  if (!wasChat) {
    await navigate('chat')
  }
  if (sessionId !== undefined && sessionId !== '' && selectedSessionId.value !== sessionId) {
    await openSession(sessionId)
  }
  await nextTick()
  document.getElementById('fd-conversation-input')?.focus()
}

async function openLibrary(): Promise<void> {
  openSection('library')
  await navigate('devices')
}

async function openNewConversation(): Promise<void> {
  // The chat page owns the conversation shell since v0.11.2; land there so
  // the creation panel is actually mounted regardless of the current page.
  activePage.value = 'chat'
  setPageHash('chat')
  selectedSessionId.value = ''
  conversationOpen.value = true
  // Explicit "new session" entries land on the creation panel.
  newSessionPanelOpen.value = true
  await loadSessions()
  await loadAgents()
  await nextTick()
}

async function openAgentChat(agent: AgentView | null): Promise<void> {
  if (agent === null) {
    return
  }
  newSessionNodeId.value = agent.node_id
  newSessionAgentId.value = agent.agent_id
  newSessionError.value = undefined
  newSessionCwd.value = lastCwdForNode(agent.node_id) ?? newSessionCwd.value
  await openNewConversation()
  newSessionPanelOpen.value = true
}

function lastCwdForNode(nodeId: string): string | undefined {
  // The Hub's SessionView carries no cwd, so the last working directory is a
  // per-device browser preference; a failed read simply leaves the field as-is.
  try {
    const value = window.localStorage.getItem(`fd-last-cwd:${nodeId}`)
    return value === null || value === '' ? undefined : value
  } catch {
    return undefined
  }
}

function rememberCwd(nodeId: string, cwd: string): void {
  try {
    window.localStorage.setItem(`fd-last-cwd:${nodeId}`, cwd)
  } catch {
    // Private mode blocks storage; the field value still works for this run.
  }
}

const promoteOpen = ref(false)
const promotePrompt = ref('')
const promoteDoneWhen = ref('')
const promoteNeedsHuman = ref(true)
const promoteError = ref<string | undefined>(undefined)
const promoteFeedback = ref<string | undefined>(undefined)

async function submitPromote(): Promise<void> {
  const sessionId = selectedSessionId.value
  if (sessionId === undefined || sessionId === '') {
    return
  }
  promoteError.value = undefined
  const doneWhen = promoteDoneWhen.value.trim()
  if (doneWhen === '') {
    promoteError.value = '请填写验收说明'
    return
  }
  await runAuthed(
    () => promoteSession(sessionId, { done_when_description: doneWhen, needs_human_acceptance: promoteNeedsHuman.value, ...(promotePrompt.value.trim() === '' ? {} : { prompt: promotePrompt.value.trim() }) }),
    (error) => {
      promoteError.value = `转为任务失败：${message(error)}`
    },
    async () => {
      promoteOpen.value = false
      promoteFeedback.value = '已转为任务'
      await loadProjects()
    },
  )
}

async function demoteTask(taskId: string): Promise<void> {
  taskError.value = undefined
  await runAuthed(
    () => demoteSession(taskId),
    (error) => {
      taskError.value = `退回对话失败：${message(error)}`
    },
    async () => {
      if (selectedProjectId.value !== null) {
        await loadTasks()
      }
    },
  )
}

/** Persists the pick, applies it and keeps the ref in sync (storage may fail). */
function setTheme(next: Theme): void {
  theme.value = next
  applyTheme(next, document.documentElement)
  saveTheme(next, window.localStorage)
}

async function rescanAll(): Promise<void> {
  await Promise.all(devices.value.map((device) => rescan(device.node_id)))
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
      // The cache guard would swallow this read: a rescan replaces rows,
      // so force a fresh list before re-reading the selected row.
      await loadAgents(true)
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
  agentNoteEditingNodeId.value = null
  agentNoteDraft.value = ''
}

function backToOverview(): void {
  selectedAgent.value = null
  agentDetailBin.value = undefined
  agentDetailFeedback.value = undefined
  agentDetailOutcome.value = undefined
  agentNoteEditingNodeId.value = null
  agentNoteDraft.value = ''
}

/** Shared auth flow: clear previous error, submit, adopt the session, load devices. */
async function authenticate(submit: () => Promise<void>) {
  loginError.value = undefined
  authError.value = undefined
  try {
    await submit()
    authenticated.value = true
    await loadDevices()
    await loadTokens()
    await syncPageFromHash()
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
  if (event.key === 'Escape' && selectedTaskId.value !== null) {
    closeTaskDetail()
    return
  }
  if ((event.metaKey || event.ctrlKey) && !event.altKey && event.key.toLowerCase() === 'k') {
    if (!authenticated.value) {
      return
    }
    event.preventDefault()
    void focusChatComposer()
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
  window.addEventListener('hashchange', onHashChange)
  window.addEventListener('keydown', onKeydown)
  try {
    const state = await probeInitialized()
    externalAccess.value = state.external_access
    if (state.kind === 'authenticated') {
      authenticated.value = true
      await loadDevices()
      await loadTokens()
      await syncPageFromHash()
      return
    }
    initialMode.value = state.kind === 'uninitialized' ? 'setup' : 'login'
  } catch (error) {
    loginError.value = message(error)
  }
})

onBeforeUnmount(() => {
  window.removeEventListener('hashchange', onHashChange)
  window.removeEventListener('keydown', onKeydown)
  clearShortcutTimer()
  stopEventPolling()
})
</script>

<template>
  <main
    id="app-shell"
    data-testid="app-shell"
    class="fd-shell"
    :class="authenticated ? '' : 'fd-shell--login'"
  >
    <template v-if="!authenticated">
      <div
        v-if="externalAccess"
        role="alert"
        data-testid="external-access-warning"
        class="external-access-warning"
      >
        {{ EXTERNAL_ACCESS_WARNING }}
      </div>
      <div
        class="fd-auth-brand"
        data-testid="login-brand"
      >
        <BrandMark :size="36" />FOUNDRY
      </div>
      <LoginPanel
        :initial-mode="initialMode"
        :error="loginError ?? authError"
        @submit="onLogin"
        @setup="onSetup"
      />
    </template>
    <template v-else>
      <PageShell
        :inert="helpOpen ? '' : undefined"
        :aria-hidden="helpOpen ? 'true' : undefined"
        :authenticated="authenticated"
        :active="activePage"
        :theme="theme"
        :refresh-disabled="loading"
        :refresh-busy="loading"
        :projects="projects"
        :selected-project-id="selectedProjectId"
        :draft-sessions="draftSessions"
        :rail-sessions="railSessions"
        :selected-session-id="selectedSessionId ?? ''"
        @open-new-session="openNewConversation"
        @focus-search="focusChatComposer"
        @open-library="openLibrary"
        @open-help="openHelp"
        @navigate="navigate($event)"
        @refresh="refreshWorkspace"
        @change-password="openPasswordForm = true"
        @logout="onLogout"
        @set-theme="setTheme"
        @select-project="openProjectTasks"
        @open-draft-project="openDraftProject"
        @open-session="openSession"
      >
        <template v-if="activePage === 'projects'">
          <ProjectPage
            :projects="projects"
            :bindings="bindings"
            :devices="devices"
            :agents="agents"
            :selected-project-id="projectPageSelectedId"
            :tasks="tasks"
            :executions="executions"
            :selected-task-id="selectedTaskId ?? undefined"
            :loading="selectedProjectId === null ? projectsLoading : tasksLoading || projectsLoading || codeAreaLoading"
            :error="taskActionError ?? projectError ?? taskError ?? codeAreaError"
            :repo="repo"
            :remotes="remotes"
            :credentials="credentials"
            :outbox="outbox"
            :code-area-error="codeAreaError"
            :code-area-feedback="codeAreaFeedback"
            @create-project="createNewProject"
            @open-task="(projectId) => void openProjectTasks(projectId)"
            @select-project="(projectId) => void openProjectTasks(projectId)"
            @archive-project="(projectId) => void archiveSelectedProject(projectId)"
            @restore-project="(projectId) => void restoreSelectedProject(projectId)"
            @new-task="() => undefined"
            @create-task="createNewTask"
            @assign="assign"
            @retry="retry"
            @open-task-detail="openTaskDetail"
            @close-task-detail="closeTaskDetail"
            @demote-task="demoteTask"
            @create-repo="createRepo"
            @create-credential="createCredentialAndReload"
            @create-remote="createRemoteAndReload"
            @delete-credential="deleteCredentialAndReload"
            @retry-outbox="retryOutboxAndReload"
          >
            <template
              v-if="selectedTask !== undefined"
              #detail
            >
              <TaskDetail
                :task="selectedTask"
                :executions="executions"
                :loading="tasksLoading"
                :error="taskAllowListError ?? taskActionError ?? taskError"
                :devices="devices"
                :bindings="bindings"
                :agents="agents"
                :allow-list-saving="taskAllowListSaving"
                :remotes="remotes"
                :credentials="credentials"
                :diff="taskDiff"
                :diff-loading="taskDiffLoading"
                :diff-error="taskDiffError"
                :feedback="codeAreaFeedback"
                @push="(remoteId) => void pushSelectedTaskBranch(remoteId)"
                @update-allow-lists="(value) => void updateSelectedTaskAllowLists(value)"
              />
            </template>
          </ProjectPage>
        </template>
        <template v-else-if="activePage === 'devices'">
          <SettingsPage
            :section="settingsSection"
            :hide-section-nav="true"
            @change-section="(section) => { openSection(section); if (section === 'device') void loadDevices(); if (section === 'agent') void loadAgents(); if (section === 'library') void loadTokens() }"
          >
            <template #device>
              <button
                v-if="settingsView === 'join'"
                class="fd-button fd-button--quiet"
                type="button"
                data-action="back-to-devices"
                @click="backToDevices(); void loadDevices(); void loadAgents()"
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
                @import-session="importSessionsFromAgent"
                @new-session="openAgentChat(selectedAgent)"
                @edit-note="editAgentNote"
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
                @refresh-agents="() => loadAgents(true)"
                @rescan="rescan($event.nodeId, $event.bin)"
                @rename="rename($event.nodeId, $event.displayName)"
                @open-agent="openAgent"
                @open-agent-chat="openAgentChat"
                @rescan-all="rescanAll"
                @open-join="openSettingsJoin"
              />
              <section
                v-if="agentNoteEditingNodeId !== null"
                class="fd-card fd-agent-note-editor"
                data-field="agent-note-editor"
              >
                <h2>备注 / 设备显示名</h2>
                <form @submit.prevent="submitAgentNote">
                  <label
                    class="fd-label"
                    for="fd-agent-note-draft"
                  >
                    设备显示名
                  </label>
                  <input
                    id="fd-agent-note-draft"
                    v-model="agentNoteDraft"
                    class="fd-input"
                    type="text"
                    required
                    :disabled="renamingNodeId !== null"
                  >
                  <button
                    class="fd-button fd-button--primary"
                    type="submit"
                    :disabled="renamingNodeId !== null"
                  >
                    保存
                  </button>
                  <button
                    class="fd-button fd-button--quiet"
                    type="button"
                    data-action="close-agent-note"
                    @click="closeAgentNoteEditor"
                  >
                    取消
                  </button>
                  <p
                    v-if="renameFeedback"
                    class="fd-hint"
                    role="status"
                  >
                    {{ renameFeedback }}
                  </p>
                </form>
              </section>
            </template>
          </SettingsPage>
        </template>
        <div
          v-else-if="activePage === 'chat'"
          class="fd-conversation-page fd-chat-shell"
          :class="{ 'fd-chat-shell--with-permissions': hasPermissionRequest }"
        >
          <aside
            class="fd-chat-shell__sessions"
            data-field="session-list"
          >
            <div class="fd-chat-shell__sessions-head">
              <span>会话</span>
              <button
                class="fd-button fd-button--quiet"
                type="button"
                data-action="toggle-new-session"
                :aria-expanded="newSessionPanelOpen ? 'true' : 'false'"
                :disabled="newSessionBusy"
                @click="newSessionPanelOpen = !newSessionPanelOpen"
              >
                ＋新建
              </button>
              <button
                v-if="canImportSessions"
                class="fd-button fd-button--quiet"
                type="button"
                data-action="import-session"
                :disabled="newSessionBusy"
                @click="openImportDialog"
              >
                导入
              </button>
            </div>
            <form
              v-if="agents.length > 0 && newSessionPanelOpen"
              class="fd-conversation__new-panel fd-conversation__new"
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
                  :disabled="!isAgentUsable(agent.state)"
                  :data-agent-state="agent.state"
                >
                  {{ isAgentUsable(agent.state) ? '●' : '○' }} {{ agent.agent_id }} @ {{ agent.node_id }}（{{ AGENT_STATE_PRESENTATION[agent.state].label }}）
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
              <p
                v-if="noUsableAgent"
                class="fd-error"
                role="alert"
                data-field="no-usable-agent"
              >
                {{ NO_USABLE_AGENT_MESSAGE }}
              </p>
              <button
                v-if="noUsableAgent && firstUnavailableNodeId"
                class="fd-button fd-button--quiet"
                type="button"
                data-action="rescan-agent"
                :disabled="rescanningNodeId === firstUnavailableNodeId"
                @click="rescan(firstUnavailableNodeId)"
              >
                重新扫描
              </button>
              <button
                class="fd-button fd-button--primary"
                type="submit"
                :disabled="
                  newSessionBusy || noUsableAgent || newSessionAgentId === '' || newSessionNodeId === '' || newSessionCwd === ''
                "
              >
                新建
              </button>
              <button
                class="fd-button fd-button--quiet"
                type="button"
                data-action="close-new-session"
                @click="newSessionPanelOpen = false"
              >
                收起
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
            <p
              v-if="sessionsLoading"
              class="fd-state-line"
              data-state="session-list-loading"
            >
              读取会话中…
            </p>
            <p
              v-else-if="sessionError"
              class="fd-error"
              role="alert"
              data-state="session-list-error"
            >
              {{ sessionError }}
            </p>
            <p
              v-else-if="sessionRows.length === 0"
              class="fd-state-line"
              data-state="session-list-empty"
            >
              还没有会话
            </p>
            <ul
              v-else
              class="fd-chat-shell__session-list"
            >
              <li
                v-for="row in sessionRows"
                :key="row.session_id"
              >
                <a
                  href="#"
                  :title="row.fullLabel"
                  :data-session-id="row.session_id"
                  :aria-current="row.session_id === selectedSessionId ? 'page' : undefined"
                  @click.prevent="openSession(row.session_id)"
                >{{ row.label }}</a>
              </li>
            </ul>
          </aside>
          <section class="fd-chat-shell__main">
            <ConversationWorkspace
              :session-id="selectedSessionId"
              :session-label="selectedSessionLabel"
              :session-full-label="selectedSessionFullLabel"
              :session-meta="selectedSessionMeta"
              :session-cwd="selectedSessionCwd"
              :session-model="selectedSessionModel"
              :image-capable="selectedSessionImageCapable"
              :changed-files="selectedSessionChangedFiles"
              :events="selectedSessionEvents"
              :loading="sessionEventsLoading"
              :error="sessionEventsError"
              :sendable="selectedSessionId !== undefined"
              :draft="sessionDraft"
              :send-error="sessionSendError"
              :no-usable-agent="noUsableAgent"
              :rescan-node-id="firstUnavailableNodeId"
              @retry="retrySelectedSession($event)"
              @browse-agents="openDevicesAgent"
              @rescan-agent="rescan($event)"
              @send="sendSessionPrompt"
              @cancel="cancelSessionPrompt"
              @close="closeSelectedSession"
              @update:draft="sessionDraft = $event"
              @promote="promoteOpen = true"
              @new-session="newSessionPanelOpen = true"
            />
            <div
              v-if="promoteOpen"
              class="fd-promote-form"
              data-field="promote-form"
            >
              <label
                class="fd-label"
                for="fd-promote-prompt"
              >任务提示词（留空则用对话标题）</label>
              <input
                id="fd-promote-prompt"
                v-model="promotePrompt"
                class="fd-input"
                type="text"
                data-field="promote-prompt"
                placeholder="留空则用对话标题"
              >
              <label
                class="fd-label"
                for="fd-promote-done-when"
              >验收说明</label>
              <input
                id="fd-promote-done-when"
                v-model="promoteDoneWhen"
                class="fd-input"
                type="text"
                data-field="promote-done-when"
                placeholder="例如：交付物齐备且可验收"
              >
              <label class="fd-label">
                <input
                  v-model="promoteNeedsHuman"
                  type="checkbox"
                  data-field="promote-needs-human"
                >
                需要人工验收
              </label>
              <button
                class="fd-button fd-button--primary"
                type="button"
                data-action="submit-promote"
                @click="submitPromote"
              >
                确认转为任务
              </button>
              <button
                class="fd-button fd-button--quiet"
                type="button"
                data-action="cancel-promote"
                @click="promoteOpen = false"
              >
                取消
              </button>
              <p
                v-if="promoteError !== undefined"
                class="fd-error"
                role="alert"
                data-field="promote-error"
              >
                {{ promoteError }}
              </p>
            </div>
            <p
              v-if="promoteFeedback !== undefined"
              class="fd-state-line"
              data-state="promote-feedback"
            >
              {{ promoteFeedback }}
            </p>
          </section>
          <aside
            class="fd-chat-shell__info"
            data-field="session-info-rail"
          >
            <section class="fd-chat-shell__info-block">
              <h3>会话信息</h3>
              <dl v-if="selectedSessionMeta">
                <dt>agent @ 设备</dt>
                <dd>{{ selectedSessionMeta.agentId }} @ {{ selectedSessionMeta.nodeId }}</dd>
                <dt>状态</dt>
                <dd>{{ selectedSessionMeta.stateLabel }}</dd>
                <dt>时长</dt>
                <dd>{{ selectedSessionMeta.durationLabel }}</dd>
              </dl>
              <p v-else>还没有选择会话。</p>
            </section>
            <section class="fd-chat-shell__info-block">
              <h3>改动文件 <span>{{ selectedSessionChangedFiles.length }} 个文件</span></h3>
              <ul v-if="selectedSessionChangedFiles.length > 0">
                <li
                  v-for="file in selectedSessionChangedFiles"
                  :key="file"
                >
                  {{ file }}
                </li>
              </ul>
              <p v-else>
                暂无改动记录
              </p>
            </section>
            <section class="fd-chat-shell__permissions">
              <h3>权限请求 <span>本机应答</span></h3>
              <p>写类操作需在设备上确认；权限只在运行 agent 的那台设备上应答，Hub 只显示「挂起中」，不会远程批准。</p>
              <PermissionPanel
                v-if="hasPermissionRequest"
                :events="selectedSessionEvents"
              />
              <p
                v-else
                class="fd-hint"
              >暂无权限请求记录</p>
            </section>
            <section class="fd-chat-shell__info-block">
              <h3>聊完之后</h3>
              <p v-if="selectedSessionMeta === undefined">选中会话后，可把对话连同验收说明存成项目任务。</p>
              <p v-else>把这次对话连同验收说明存成项目任务，之后按任务复盘。</p>
            </section>
            <section class="fd-chat-shell__info-block">
              <h3>转为任务</h3>
              <button
                class="fd-button fd-button--quiet"
                type="button"
                data-action="promote-from-rail"
                @click="promoteOpen = true"
              >
                转为任务
              </button>
            </section>
          </aside>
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
      </PageShell>
    </template>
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
        <dt>⌘K</dt>
        <dd>跳到对话输入框</dd>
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
  font-weight: var(--fd-font-weight-strong);
  text-align: center;
}

.fd-auth-brand {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: var(--fd-space-3, 12px);
  text-align: center;
  font-weight: var(--fd-font-weight-strong);
  letter-spacing: .12em;
}
</style>
