<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, type Ref } from 'vue'
import {
  changePassword,
  createToken,
  EXTERNAL_ACCESS_WARNING,
  fetchAgents,
  fetchDevices,
  fetchSessionEvents,
  fetchSessions,
  fetchTokens,
  login,
  logout,
  probeInitialized,
  renameDevice,
  rescanAgents,
  revokeToken,
  SESSION_EXPIRED_MESSAGE,
  setup,
  type AgentView,
  type ConversationEvent,
  type SessionView,
  type TokenView,
} from './api'
import JoinDevicePage from './components/JoinDevicePage.vue'
import DeviceOverview from './components/DeviceOverview.vue'
import AgentDetail from './components/AgentDetail.vue'
import AgentTable from './components/AgentTable.vue'
import PageShell from './components/PageShell.vue'
import ConversationWorkspace from './components/ConversationWorkspace.vue'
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
const activePage = ref<PageKey>('device')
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

/**
 * Sessions come from `GET /api/sessions`. The Hub does not serve that route yet,
 * so the read resolves to an empty list (api.ts) and the workspace legitimately
 * shows its guide — the state is reported, not hardcoded in the template.
 */
const sessions = ref<SessionView[]>([])
const sessionsLoading = ref(false)
const sessionError = ref<string | undefined>(undefined)
const selectedSessionId = ref<string | undefined>(undefined)
const selectedSessionEvents = ref<ConversationEvent[]>([])
const sessionEventsLoading = ref(false)
const sessionEventsError = ref<string | undefined>(undefined)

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

/** Incremented on every session reset so stale in-flight reads cannot write back. */
let sessionEpoch = 0

/**
 * Every piece of signed-in state, cleared in one place. Logout and mid-session
 * expiry must not drift apart: a missed field leaks the previous session's
 * agent detail into the next login (v0.6.0 bug #2). Theme is deliberately not
 * here - it is a device preference, not session state.
 */
function clearSessionState(): void {
  // Any Hub read that resolves after this reset must not rehydrate the old session.
  sessionEpoch += 1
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
  resetSlot(deviceLoad)
  resetSlot(agentLoad)
  externalAccess.value = false
  activePage.value = 'device'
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
 * One skeleton for the Hub reads that dedupe overlapping calls: skip a second
 * request while one is in flight, own the loading flag, write failures to that
 * loader's error field, and route session expiry through the single central
 * handler. Both the finally reset and the expiry branch reset `loading` — a fix
 * to the expiry path now applies to devices and agents at once (bug 267).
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
  loading.value = true
  error.value = undefined
  const pending = (async () => {
    await runAuthed(
      fetch,
      (caught) => {
        error.value = message(caught)
      },
      onSuccess,
    )
    loading.value = false
  })()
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
 * Shared lifecycle for the three standalone reads (sessions, events, tokens):
 * clear the previous error, own the loading flag while the signed-in operation
 * runs, and prefix the failure copy. `onStart`/`onFailure` carry the token
 * retryability flag without a separate skeleton for that one loader.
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

/**
 * Sessions are read lazily: the Hub has no session store yet, so this is the
 * one call that tells us whether a conversation exists at all. A 404 resolves
 * to an empty list inside `fetchSessions`, which is how the page can honestly
 * say "还没有会话" instead of shipping a hardcoded empty state.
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

/** Events are per-session; `after` is the last rendered seq, so re-entry is incremental. */
async function loadSessionEvents(sessionId: string): Promise<void> {
  await withLoader(
    sessionEventsLoading,
    sessionEventsError,
    '读取会话事件失败：',
    () => fetchSessionEvents(sessionId, 0),
    (value) => {
      selectedSessionEvents.value = value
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
  await loadSessionEvents(sessionId)
}

async function openSession(sessionId: string): Promise<void> {
  selectedSessionId.value = sessionId
  activePage.value = 'conversation'
  selectedSessionEvents.value = []
  await loadSessionEvents(sessionId)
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

async function navigate(page: PageKey): Promise<void> {
  activePage.value = page
  if (page === 'conversation') {
    await loadSessions()
  }
  if (page === 'agent') {
    await loadAgents()
  }
  // Tokens are only read where they are shown; the join page re-reads on entry.
  if (page === 'join') {
    await loadTokens()
  }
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
  if (target === 'agent') {
    agentDetailBin.value = bin
    agentDetailFeedback.value = undefined
    agentDetailOutcome.value = undefined
  } else {
    rescanFeedback.value = RESCAN_LOADING_TEXT
  }
  await runAuthed(
    () => rescanAgents(nodeId, bin),
    (error) => {
      // The bin stays in the input so the same retry can be resubmitted verbatim.
      const text = `${RESCAN_ERROR_PREFIX}${message(error)}`
      if (target === 'agent') {
        agentDetailFeedback.value = text
        agentDetailOutcome.value = 'error'
      } else {
        rescanFeedback.value = text
      }
    },
    async () => {
      if (target === 'agent') {
        agentDetailFeedback.value = RESCAN_SUBMITTED_TEXT
        agentDetailOutcome.value = 'success'
      } else {
        rescanFeedback.value = RESCAN_SUBMITTED_TEXT
      }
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
    activePage.value = 'device'
    await loadDevices()
    await loadTokens()
    // 侧栏的会话列表要跟上登录态；Hub 暂不提供时这里是空列表。
    await loadSessions()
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
      @toggle-sidebar="toggleSidebar"
      @open-session="openSession($event)"
      @navigate="navigate($event)"
      @refresh="loadDevices"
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
        <div
          v-if="activePage === 'device'"
          class="fd-page fd-page--devices"
        >
          <header class="fd-page__header">
            <h2 class="fd-page__title">
              设备
            </h2>
            <p class="fd-page__description">
              现场清单：确认设备在线状态，再进入 agent 或会话。
            </p>
          </header>
          <AgentDetail
            v-if="selectedAgent !== null"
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
            @open-join="void navigate('join')"
          />
        </div>
        <div
          v-else-if="activePage === 'agent'"
          class="fd-page fd-page--agents"
        >
          <header class="fd-page__header">
            <h2 class="fd-page__title">
              agent
            </h2>
            <p class="fd-state-line">
              诊断与能力：先看三态，再用可用 agent 进入会话。
            </p>
          </header>
          <AgentTable
            id="fd-all-agents-panel"
            :agents="agents"
            :loading="agentsLoading"
            :error="agentsError"
            node-id="所有设备"
            @retry="loadAgents"
            @rescan="rescan($event.nodeId, $event.bin)"
          />
        </div>
        <JoinDevicePage
          v-else-if="activePage === 'join'"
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
        <ConversationWorkspace
          v-else
          :session-id="selectedSessionId"
          :session-label="selectedSessionLabel"
          :events="selectedSessionEvents"
          :loading="sessionEventsLoading"
          :error="sessionEventsError"
          @retry="retrySelectedSession($event)"
          @browse-agents="void navigate('device')"
        />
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
