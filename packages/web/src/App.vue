<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue'
import { guideOrder, isSupportedView, pageRoutes, railOrder, routeForCommand, shortcutKeys, validatePassword, type ViewName } from './model'

type AuthState = { needs_setup: boolean; authenticated: boolean }
type Scene = 'auth' | 'setup-password' | 'guide' | 'app'

const scene = ref<Scene>('auth')
const authState = reactive<AuthState>({ needs_setup: false, authenticated: false })
const view = ref<ViewName>('workspace')
const password = ref('')
const confirm = ref('')
const setupStep = ref(0)
const message = ref('')
const drawerOpen = ref(false)
const moreOpen = ref(false)
const shortcutsOpen = ref(false)
const renewOpen = ref(false)
const logoutConfirmOpen = ref(false)
const commandOpen = ref(false)
const commandText = ref('')
const renewPassword = ref('')

const currentTitle = computed(() => pageRoutes[view.value])
const commandMatches = computed(() =>
  Object.entries(pageRoutes)
    .filter(([, label]) => label.includes(commandText.value.trim()) || commandText.value.trim() === '')
    .map(([name, label]) => ({ name: name as ViewName, label })),
)

async function loadAuth(): Promise<void> {
  const response = await fetch('/api/auth/state')
  if (!response.ok) {
    scene.value = 'auth'
    return
  }
  const state = (await response.json()) as AuthState
  authState.needs_setup = state.needs_setup
  authState.authenticated = state.authenticated
  if (state.needs_setup) scene.value = 'setup-password'
  else if (!state.authenticated) scene.value = 'auth'
  else scene.value = 'app'
}

async function postAuth(path: string, value: string, confirmValue = ''): Promise<boolean> {
  const response = await fetch(path, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ password: value, confirm: confirmValue }),
  })
  if (!response.ok) {
    message.value = '操作失败，请检查密码'
    return false
  }
  return true
}

async function submitLogin(): Promise<void> {
  message.value = ''
  if (!await postAuth('/api/auth/login', password.value)) return
  authState.authenticated = true
  scene.value = 'app'
}

async function submitSetup(): Promise<void> {
  const error = validatePassword(password.value, confirm.value)
  if (error) {
    message.value = error
    return
  }
  message.value = ''
  if (!await postAuth('/api/auth/setup', password.value, confirm.value)) return
  scene.value = 'guide'
  setupStep.value = 0
}

function completeGuideStep(): void {
  if (setupStep.value < guideOrder.length - 1) {
    setupStep.value += 1
    return
  }
  scene.value = 'app'
}

function show(value: string): void {
  if (!isSupportedView(value)) return
  view.value = value
  drawerOpen.value = false
  moreOpen.value = false
  commandOpen.value = false
}

function onGlobalKeydown(event: KeyboardEvent): void {
  const commandTarget = routeForCommand(event.key)
  if (commandTarget) show(commandTarget)
  if (event.key === 'Escape') {
    drawerOpen.value = false
    moreOpen.value = false
    shortcutsOpen.value = false
    renewOpen.value = false
    logoutConfirmOpen.value = false
    commandOpen.value = false
    return
  }
  const target = event.target as HTMLElement | null
  const typing = target?.tagName === 'INPUT' || target?.tagName === 'TEXTAREA'
  if (!typing && event.key === '?') shortcutsOpen.value = true
  if (!typing && (event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') commandOpen.value = true
}

async function submitRenew(): Promise<void> {
  if (!await postAuth('/api/auth/renew', renewPassword.value)) return
  renewOpen.value = false
  message.value = '会话已续期'
}

async function confirmLogout(): Promise<void> {
  await fetch('/api/auth/logout', { method: 'POST' })
  authState.authenticated = false
  logoutConfirmOpen.value = false
  scene.value = 'auth'
}

onMounted(() => {
  void loadAuth()
  window.addEventListener('keydown', onGlobalKeydown)
})
</script>

<template>
  <section v-if="scene === 'auth'" class="auth-shell" data-scene="login">
    <h1>FOUNDRY</h1>
    <p>管理密码</p>
    <input v-model="password" type="password" data-test="login-password" placeholder="密码" />
    <button data-test="login-submit" @click="submitLogin">登录</button>
    <p class="message">{{ message }}</p>
  </section>

  <section v-else-if="scene === 'setup-password'" class="auth-shell" data-scene="setup-password">
    <h1>首次启动</h1>
    <p>设置管理密码</p>
    <input v-model="password" type="password" data-test="setup-password" placeholder="至少 8 位" />
    <input v-model="confirm" type="password" data-test="setup-confirm" placeholder="确认密码" />
    <button data-test="setup-submit" @click="submitSetup">设置密码</button>
    <p class="message">{{ message }}</p>
  </section>

  <section v-else-if="scene === 'guide'" class="guide-shell" data-scene="setup-done">
    <h1>完成引导</h1>
    <ol>
      <li v-for="(step, index) in guideOrder" :key="step" :class="{ current: index === setupStep }">{{ step }}</li>
    </ol>
    <button data-test="guide-next" @click="completeGuideStep">下一步</button>
  </section>

  <main v-else class="app-shell" data-scene="app">
    <header class="topbar">
      <button data-test="open-drawer" @click="drawerOpen = true">☰</button>
      <strong>{{ currentTitle }}</strong>
      <button data-test="open-command" @click="commandOpen = true">⌕ 搜索</button>
    </header>

    <aside class="rail" :class="{ open: drawerOpen }" data-test="rail">
      <button data-test="rail-workspace" @click="show('workspace')">FOUNDRY</button>
      <nav>
        <button v-for="item in railOrder" :key="item" :data-test="`rail-${item}`" @click="show(item)">{{ pageRoutes[item] }}</button>
      </nav>
      <footer>
        <button data-test="rail-notifications" @click="show('notifications')">通知</button>
        <button data-test="rail-more" @click="moreOpen = !moreOpen">更多</button>
        <div v-if="moreOpen" class="more-menu">
          <button data-test="more-audit" @click="show('audit')">审计日志</button>
          <button data-test="more-settings" @click="show('settings')">设置</button>
          <button data-test="more-shortcuts" @click="shortcutsOpen = true">快捷键</button>
          <button data-test="more-logout" @click="logoutConfirmOpen = true">退出</button>
        </div>
      </footer>
    </aside>

    <section class="content" :data-test="`view-${view}`">
      <h2>{{ currentTitle }}</h2>
      <p v-if="view === 'environments'"><button data-test="open-registry" @click="show('registry')">Agent 注册表</button></p>
      <p v-if="view === 'sessions'">最近会话是会话列表入口，工作区是打开会话后的操作页面。</p>
      <p v-if="view === 'settings'"><button data-test="simulate-expired" @click="renewOpen = true">模拟 token 过期</button></p>
    </section>

    <div v-if="drawerOpen" class="scrim" data-test="drawer-scrim" @click="drawerOpen = false"></div>
    <div v-if="commandOpen" class="dialog" data-test="command-dialog">
      <input v-model="commandText" data-test="command-input" placeholder="跳页面" />
      <button v-for="item in commandMatches" :key="item.name" :data-test="`command-${item.name}`" @click="show(item.name)">{{ item.label }}</button>
    </div>
    <div v-if="shortcutsOpen" class="dialog" data-test="shortcuts-dialog">
      <p v-for="key in shortcutKeys" :key="key">{{ key }}</p>
    </div>
    <div v-if="renewOpen" class="dialog" data-test="renew-dialog">
      <input v-model="renewPassword" type="password" data-test="renew-password" />
      <button data-test="renew-submit" @click="submitRenew">续期</button>
    </div>
    <div v-if="logoutConfirmOpen" class="dialog" data-test="logout-confirm">
      <p>退出后会回到登录页</p>
      <button data-test="logout-submit" @click="confirmLogout">确认退出</button>
    </div>
    <p v-if="message" class="message">{{ message }}</p>
  </main>
</template>
