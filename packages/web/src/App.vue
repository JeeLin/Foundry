<script setup lang="ts">
import { onMounted, ref } from 'vue'
import {
  changePassword,
  fetchAgents,
  fetchDevices,
  login,
  logout,
  probeInitialized,
  renameDevice,
  rescanAgents,
  SESSION_EXPIRED_MESSAGE,
  setup,
  type AgentView,
} from './api'
import DeviceTable from './components/DeviceTable.vue'
import type { DeviceView } from './device-status'
import LoginPanel, { type AuthMode } from './components/LoginPanel.vue'
import PasswordForm from './components/PasswordForm.vue'

const authenticated = ref(false)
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
const expandedNodeId = ref<string | null>(null)
const rescanningNodeId = ref<string | null>(null)
const rescanFeedback = ref<string | undefined>(undefined)
const renamingNodeId = ref<string | null>(null)
const renameFeedback = ref<string | undefined>(undefined)

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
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
  expandedNodeId.value = null
  rescanningNodeId.value = null
  rescanFeedback.value = undefined
  renamingNodeId.value = null
  renameFeedback.value = undefined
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
    await loadDevices()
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
    expandedNodeId.value = null
    rescanningNodeId.value = null
    rescanFeedback.value = undefined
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
    if (state === 'authenticated') {
      authenticated.value = true
      await loadDevices()
      return
    }
    // `authenticated` returned above, so only 'uninitialized' opens the
    // first-run form; 'unauthenticated' means a configured hub without a
    // session and must land on the login tab.
    initialMode.value = state === 'uninitialized' ? 'setup' : 'login'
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
    <h1 class="fd-page-title">
      Foundry
    </h1>
    <LoginPanel
      v-if="!authenticated"
      :error="loginError ?? authError"
      :initial-mode="initialMode"
      @submit="onLogin"
      @setup="onSetup"
    />
    <template v-else>
      <!-- Actions sit above the table so 表格 → 操作区 never interleaves;
           the refresh button shares this header with 改密 / 登出. -->
      <header class="fd-actions">
        <button
          id="fd-refresh"
          class="fd-button fd-button--quiet"
          type="button"
          :disabled="loading"
          :aria-busy="loading"
          @click="loadDevices"
        >
          刷新
        </button>
        <button
          id="fd-change-password"
          class="fd-button fd-button--quiet"
          type="button"
          @click="openPasswordForm = true"
        >
          改密
        </button>
        <button
          id="fd-logout"
          class="fd-button fd-button--quiet"
          type="button"
          @click="onLogout"
        >
          登出
        </button>
      </header>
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
  </main>
</template>
