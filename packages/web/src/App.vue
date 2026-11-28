<script setup lang="ts">
import { onMounted, ref } from 'vue'
import {
  changePassword,
  fetchDevices,
  login,
  logout,
  probeInitialized,
  SESSION_EXPIRED_MESSAGE,
  setup,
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

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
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
      // A 401 from /api/devices means the session expired mid-session. Do not
      // leave the user staring at a "read failed" error on a logged-in shell:
      // fall back to the login panel so re-authentication is possible.
      if (message(error) === SESSION_EXPIRED_MESSAGE) {
        authenticated.value = false
        devices.value = []
        deviceError.value = undefined
        initialMode.value = 'login'
        loginError.value = SESSION_EXPIRED_MESSAGE
        authError.value = undefined
        openPasswordForm.value = false
        passwordError.value = undefined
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
    class="af-shell"
    :class="authenticated ? '' : 'af-shell--login'"
  >
    <h1 class="af-page-title">
      AgentFleet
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
      <header class="af-actions">
        <button
          id="af-refresh"
          class="af-button af-button--quiet"
          type="button"
          :disabled="loading"
          :aria-busy="loading"
          @click="loadDevices"
        >
          刷新
        </button>
        <button
          id="af-change-password"
          class="af-button af-button--quiet"
          type="button"
          @click="openPasswordForm = true"
        >
          改密
        </button>
        <button
          id="af-logout"
          class="af-button af-button--quiet"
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
        @retry="loadDevices"
      />
      <p
        v-if="authError"
        class="af-error"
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
