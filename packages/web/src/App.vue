<script setup lang="ts">
import { ref } from 'vue'
import { fetchDevices, login, setup } from './api'
import DeviceTable, { type DeviceView } from './components/DeviceTable.vue'
import LoginPanel from './components/LoginPanel.vue'

const authenticated = ref(false)
const loginError = ref<string | undefined>(undefined)
const devices = ref<DeviceView[]>([])
const loading = ref(false)
const deviceError = ref<string | undefined>(undefined)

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

async function onLogin(password: string) {
  if (password === '') {
    loginError.value = '密码不能为空'
    return
  }
  loginError.value = undefined
  try {
    await login(password)
    authenticated.value = true
    await loadDevices()
  } catch (error) {
    loginError.value = message(error)
  }
}

async function onSetup(token: string, password: string) {
  if (token === '' || password === '') {
    loginError.value = '设置令牌和密码不能为空'
    return
  }
  loginError.value = undefined
  try {
    await setup(token, password)
    authenticated.value = true
    await loadDevices()
  } catch (error) {
    loginError.value = message(error)
  }
}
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
        @click="loadDevices"
      >
        刷新
      </button>
    </template>
  </main>
</template>
