<script setup lang="ts">
import { ref } from 'vue'
import { fetchDevices, login } from './api'
import DeviceTable, { type DeviceView } from './components/DeviceTable.vue'
import LoginPanel from './components/LoginPanel.vue'

const authenticated = ref(false)
const loginError = ref<string | undefined>(undefined)
const devices = ref<DeviceView[]>([])
const loading = ref(false)
const deviceError = ref<string | undefined>(undefined)

async function loadDevices() {
  loading.value = true
  deviceError.value = undefined
  try {
    devices.value = await fetchDevices()
  } catch (error) {
    deviceError.value = error instanceof Error ? error.message : String(error)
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
    loginError.value = error instanceof Error ? error.message : String(error)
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
