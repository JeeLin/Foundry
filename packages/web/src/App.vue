<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import {
  changePassword,
  createToken,
  EXTERNAL_ACCESS_WARNING,
  fetchAgents,
  fetchDevices,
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
  type TokenView,
} from './api'
import AccessPanel from './components/AccessPanel.vue'
import DeviceTable from './components/DeviceTable.vue'
import AgentTable from './components/AgentTable.vue'
import PageShell from './components/PageShell.vue'
import PagePlaceholder from './components/PagePlaceholder.vue'
import type { DeviceView } from './device-status'
import type { PageKey } from './page-key'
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
const activePage = ref<PageKey>('devices')
const expandedNodeId = ref<string | null>(null)
const rescanningNodeId = ref<string | null>(null)
const rescanFeedback = ref<string | undefined>(undefined)
const renamingNodeId = ref<string | null>(null)
const renameFeedback = ref<string | undefined>(undefined)

const tokens = ref<TokenView[]>([])
const tokensLoading = ref(false)
const tokenError = ref<string | undefined>(undefined)
/** One-time plaintext token; passed to AccessPanel, never persisted. */
const generatedToken = ref<string | undefined>(undefined)
/** Current Hub origin with the WebSocket scheme chosen by the page protocol. */
/* global window */
const hubUrl = computed(() => {
  const scheme = window.location.protocol === 'https:' ? 'wss' : 'ws'
  return `${scheme}://${window.location.host}`
})

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

/** Token state is session-scoped and must never survive a login-surface reset. */
function resetTokenState(): void {
  tokens.value = []
  tokensLoading.value = false
  tokenError.value = undefined
  generatedToken.value = undefined
}

/**
 * Centralised so device, agent, and rescan reads share the same mid-session
 * expiry behaviour instead of each reinventing the login fallback.
 */
function returnToLogin(reason: string): void {
  authenticated.value = false
  devices.value = []
  deviceError.value = undefined
  agents.value = []
  agentsError.value = undefined
  agentsLoading.value = false
  activePage.value = 'devices'
  expandedNodeId.value = null
  rescanningNodeId.value = null
  rescanFeedback.value = undefined
  renamingNodeId.value = null
  renameFeedback.value = undefined
  resetTokenState()
  initialMode.value = 'login'
  loginError.value = reason
  authError.value = undefined
  openPasswordForm.value = false
  passwordError.value = undefined
}

function isSessionExpired(error: unknown): boolean {
  return message(error) === SESSION_EXPIRED_MESSAGE
}

type DeviceLoad = Promise<void> | undefined
let inFlightLoad: DeviceLoad

async function loadDevices(): Promise<void> {
  if (inFlightLoad) {
    await inFlightLoad
    return
  }
  loading.value = true
  deviceError.value = undefined
  const pending = (async () => {
    try {
      devices.value = await fetchDevices()
    } catch (error) {
      if (isSessionExpired(error)) {
        returnToLogin(SESSION_EXPIRED_MESSAGE)
        return
      }
      deviceError.value = message(error)
    } finally {
      loading.value = false
    }
  })()
  inFlightLoad = pending
  await pending
  inFlightLoad = undefined
}

type AgentLoad = Promise<void> | undefined
let inFlightAgentLoad: AgentLoad

/** One Hub-wide request; each expanded device filters locally by node_id. */
async function loadAgents(): Promise<void> {
  if (inFlightAgentLoad) {
    await inFlightAgentLoad
    return
  }
  agentsLoading.value = true
  agentsError.value = undefined
  const pending = (async () => {
    try {
      agents.value = await fetchAgents()
    } catch (error) {
      if (isSessionExpired(error)) {
        returnToLogin(SESSION_EXPIRED_MESSAGE)
        return
      }
      agentsError.value = message(error)
    } finally {
      agentsLoading.value = false
    }
  })()
  inFlightAgentLoad = pending
  await pending
  inFlightAgentLoad = undefined
}

async function loadTokens(): Promise<void> {
  tokensLoading.value = true
  tokenError.value = undefined
  try {
    tokens.value = await fetchTokens()
  } catch (error) {
    if (isSessionExpired(error)) {
      returnToLogin(SESSION_EXPIRED_MESSAGE)
      return
    }
    tokenError.value = `读取令牌失败：${message(error)}`
  } finally {
    tokensLoading.value = false
  }
}

async function createAccessToken(): Promise<void> {
  tokenError.value = undefined
  generatedToken.value = undefined
  try {
    const created = await createToken()
    generatedToken.value = created.token
    await loadTokens()
  } catch (error) {
    if (isSessionExpired(error)) {
      returnToLogin(SESSION_EXPIRED_MESSAGE)
      return
    }
    tokenError.value = `生成令牌失败：${message(error)}`
  }
}

async function revokeAccessToken(tokenId: string): Promise<void> {
  tokenError.value = undefined
  try {
    await revokeToken(tokenId)
    generatedToken.value = undefined
    await loadTokens()
  } catch (error) {
    if (isSessionExpired(error)) {
      returnToLogin(SESSION_EXPIRED_MESSAGE)
      return
    }
    tokenError.value = `撤销令牌失败：${message(error)}`
  }
}

async function rename(nodeId: string, displayName: string): Promise<void> {
  if (renamingNodeId.value !== null) {
    return
  }
  renamingNodeId.value = nodeId
  renameFeedback.value = undefined
  try {
    await renameDevice(nodeId, displayName)
    await loadDevices()
    renameFeedback.value = '设备改名成功'
  } catch (error) {
    if (isSessionExpired(error)) {
      returnToLogin(SESSION_EXPIRED_MESSAGE)
      return
    }
    renameFeedback.value = `改名失败：${message(error)}`
  } finally {
    renamingNodeId.value = null
  }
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
  if (page === 'agents') {
    await loadAgents()
  }
  if (page === 'devices') {
    await loadTokens()
  }
}

async function rescan(nodeId: string, bin?: string): Promise<void> {
  if (rescanningNodeId.value !== null) {
    return
  }
  rescanningNodeId.value = nodeId
  rescanFeedback.value = '重扫提交中…'
  try {
    await rescanAgents(nodeId, bin)
    rescanFeedback.value = '已提交重扫'
    await loadAgents()
  } catch (error) {
    if (isSessionExpired(error)) {
      returnToLogin(SESSION_EXPIRED_MESSAGE)
      return
    }
    rescanFeedback.value = `重扫失败：${message(error)}`
  } finally {
    rescanningNodeId.value = null
  }
}

/** Shared auth flow: clear previous error, submit, adopt the session, load devices. */
async function authenticate(submit: () => Promise<void>) {
  loginError.value = undefined
  authError.value = undefined
  try {
    await submit()
    authenticated.value = true
    activePage.value = 'devices'
    await loadDevices()
    await loadTokens()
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
    authenticated.value = false
    devices.value = []
    deviceError.value = undefined
    agents.value = []
    agentsError.value = undefined
    activePage.value = 'devices'
    expandedNodeId.value = null
    rescanningNodeId.value = null
    rescanFeedback.value = undefined
    resetTokenState()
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

onMounted(async () => {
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
      :authenticated="authenticated"
      :active="activePage"
      :refresh-disabled="loading"
      :refresh-busy="loading"
      @navigate="navigate($event)"
      @refresh="loadDevices"
      @change-password="openPasswordForm = true"
      @logout="onLogout"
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
          v-if="activePage === 'devices'"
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
          <AccessPanel
            :tokens="tokens"
            :loading="tokensLoading"
            :error="tokenError"
            :retryable="tokenError?.startsWith('读取令牌失败')"
            :feedback="generatedToken"
            :hub-url="hubUrl"
            @create="createAccessToken"
            @revoke="revokeAccessToken"
            @retry="loadTokens"
          />
          <DeviceTable
            :devices="devices"
            :loading="loading"
            :error="deviceError"
            :agents="agents"
            :agents-loading="agentsLoading"
            :agents-error="agentsError"
            :expanded-node-id="expandedNodeId"
            :rescanning-node-id="rescanningNodeId"
            :rescan-feedback="rescanFeedback"
            :renaming-node-id="renamingNodeId"
            :rename-feedback="renameFeedback"
            @retry="loadDevices"
            @toggle-agents="toggleAgents"
            @refresh-agents="loadAgents"
            @rescan="rescan($event.nodeId, $event.bin)"
            @rename="rename($event.nodeId, $event.displayName)"
          />
        </div>
        <div
          v-else-if="activePage === 'agents'"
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
          />
        </div>
        <PagePlaceholder
          v-else-if="activePage === 'sessions'"
          title="会话"
          description="连续工作：从这里继续 Foundry 发起的会话，或导入 agent 原生会话。"
          state-line="阶段 0 · 会话页骨架"
          test-id="sessions-placeholder"
        />
        <PagePlaceholder
          v-else
          title="轨迹"
          description="查看事件流、工具调用卡片与失败原因。"
          state-line="阶段 0 · 轨迹页骨架"
          test-id="trace-placeholder"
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
  </main>
</template>

<style scoped>
.external-access-warning {
  border: var(--fd-border-width) solid var(--fd-danger);
  background: var(--fd-surface-raised);
  color: var(--fd-danger);
  padding: var(--fd-space-3) var(--fd-space-4);
  font-weight: 600;
  text-align: center;
}
</style>
