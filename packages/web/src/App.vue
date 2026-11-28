<script setup lang="ts">
import { onMounted, ref } from 'vue'
import {
  changePassword,
  fetchDevices,
  login,
  logout,
  probeInitialized,
  setup,
} from './api'
import DeviceTable, { type DeviceView } from './components/DeviceTable.vue'
import LoginPanel from './components/LoginPanel.vue'
import PasswordForm from './components/PasswordForm.vue'

const authenticated = ref(false)
const loginError = ref<string | undefined>(undefined)
const devices = ref<DeviceView[]>([])
const loading = ref(false)
const deviceError = ref<string | undefined>(undefined)
/** Hub cannot distinguish "never set up" from "logged out" in `/api/me`. */
const firstMount = ref(true)
const openPasswordForm = ref(false)
const passwordError = ref<string | undefined>(undefined)

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

async function loadDevices() {
  loading.value = true
  deviceError.value = undefined
  try {
    devices.value = await fetchDevices()
  } catch (error) {
    deviceError.value = message(error)
  } finally {
    loading.value = false
  }
}

/** Shared auth flow: clear previous error, submit, adopt the session, load devices. */
async function authenticate(submit: () => Promise<void>) {
  loginError.value = undefined
  try {
    await submit()
    authenticated.value = true
    firstMount.value = false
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
    openPasswordForm.value = false
    passwordError.value = undefined
    loginError.value = undefined
  } catch (error) {
    deviceError.value = message(error)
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
      firstMount.value = false
      await loadDevices()
    }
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
      :error="loginError"
      :initial-mode="firstMount ? 'setup' : 'login'"
      @submit="onLogin"
      @setup="onSetup"
    />
    <template v-else>
      <DeviceTable
        :devices="devices"
        :loading="loading"
        :error="deviceError"
      />
      <button
        class="af-button af-button--quiet"
        type="button"
        :disabled="loading"
        @click="loadDevices"
      >
        刷新
      </button>
      <header class="af-actions">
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
      <PasswordForm
        v-if="openPasswordForm"
        :error="passwordError"
        @submit="onChangePassword"
        @cancel="openPasswordForm = false"
      />
    </template>
  </main>
</template>
