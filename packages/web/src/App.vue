<script setup lang="ts">
import { computed, onMounted, onUnmounted, reactive, ref, watch } from 'vue'
import {
  isSupportedView,
  pageRoutes,
  routeForCommand,
  shortcutKeys,
  validatePassword,
  type ViewName,
} from './model'

type AuthState = { needs_setup: boolean; authenticated: boolean }
type Scene = 'auth' | 'setup-password' | 'guide' | 'app'
type AgentSession = { title: string; context: string; agent: string; updated: string; node: string }
type Pane = { id: number; tabs: AgentSession[]; active: number }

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
const contextExpanded = ref(false)
const runtimeLoaded = ref(false)
const runtimeNodes = ref<Array<{ name: string; status: string; agents: Array<{ name: string; status: string }> }>>([])
const runtimeSessions = ref<Array<{ id: string; title: string; cwd: string }>>([])
const runtimeRegistry = ref<Array<{ id: string; name: string; version: string; authMethods: string[] }>>([])
const runtimeNotifications = ref<Array<{ kind: string; title: string; meta: string; read: boolean }>>([])
const runtimeAudit = ref<Array<{ object: string; action: string; source: string; result: string }>>([])
const formData = reactive({ name: '', kind: 'Agent', agent: '自动选择' })
const activeForm = ref('')
const actionTitle = ref('')
const actionNote = ref('')
const actionOpen = ref(false)
const archiveConfirmOpen = ref(false)
const fallbackNotices = ref([
  { kind: '审批', title: '任务 #61 需要审批：使用 staging-mysql', meta: 'Foundry Core · 敏感资源授权 · 8 min ago' },
  { kind: '完成', title: '任务 #42 已完成等待验收', meta: 'Foundry Core · mac-mini · 12 min ago' },
  { kind: '失败', title: '节点 build-runner 更新失败', meta: '家庭实验室 · 系统 · 31 min ago' },
])
const environments = [
  { name: '主环境', resources: ['devbox shell · SSH', 'staging-mysql · SQL'], status: '在线', nodes: 5, agents: 6, resourcesCount: 10, config: 'v12 · 3/6 待同步' },
  { name: '家庭实验室', resources: ['nas-s3 · S3', 'build-runner · SSH'], status: '在线', nodes: 2, agents: 3, resourcesCount: 6, config: 'v11 · 已同步' },
  { name: '实验沙箱', resources: [], status: '离线', nodes: 1, agents: 2, resourcesCount: 3, config: 'v9 · 1/2 待同步' },
]
const projects = [
  { name: 'Foundry Core', badge: '有代码', running: 3 },
  { name: 'Personal 站点', badge: '', running: 1 },
]
const tasks = [
  { id: '#58', title: '接入 REX SQL 协议作为 MCP 工具', status: '待办', meta: '约束 devbox' },
  { id: '#61', title: '任务模板：done_when 骨架', status: '待办', meta: '任意节点' },
  { id: '#60', title: 'v0.12 时间线接入', status: '在跑', meta: 'mac-mini · dsh' },
  { id: '#59', title: '修 session 导入 cwd 回退', status: '在跑', meta: 'devbox · opencode' },
  { id: '#57', title: '前端资源库抽屉', status: '待验收', meta: 'devbox · 等你看 diff' },
  { id: '#42', title: '迁移脚本 schema 冲突', status: '失败', meta: '残留 worktree 导致旧 schema' },
]
const fallbackSessions: AgentSession[] = [
  { title: '修 session 导入的 cwd 回退', context: 'Personal · 主环境', agent: 'opencode（自动选择）', updated: '12:04', node: 'devbox' },
  { title: 'Foundry Core · 任务 #42', context: 'Foundry Core · 主环境', agent: 'opencode（自动选择）', updated: '昨天', node: 'devbox' },
  { title: 'Foundry Core · 任务 #61 使用 staging-mysql', context: 'Foundry Core · 家庭实验室', agent: 'goose · build-runner', updated: '10:52', node: 'build-runner' },
  { title: 'v0.12 时间线接入', context: 'Foundry Core · 实验沙箱', agent: 'dsh · mac-mini', updated: '昨天', node: 'mac-mini' },
]
const sessions = ref<AgentSession[]>([...fallbackSessions])
let paneSeq = 1
const panes = ref<Pane[]>([{
  id: paneSeq,
  tabs: [{ title: '修 session 导入的 cwd 回退', context: 'Personal · 主环境', agent: 'opencode（自动选择）', updated: '12:04', node: 'devbox' }],
  active: 0,
}])
const activePaneId = ref(paneSeq)

const noticeList = computed(() => runtimeLoaded.value
  ? runtimeNotifications.value.map((item) => ({ kind: item.kind, title: item.title, meta: item.meta }))
  : fallbackNotices.value.map((item) => ({ ...item })))

const activePane = computed(() => panes.value.find((pane) => pane.id === activePaneId.value) ?? panes.value[0])
const activeTab = computed(() => activePane.value.tabs[activePane.value.active])
const commandMatches = computed(() => {
  const query = commandText.value.trim().toLowerCase()
  const views = Object.entries(pageRoutes)
    .filter(([, label]) => label.includes(query))
    .map(([name, label]) => ({ key: name, main: `跳到 ${label}`, sub: '', keyHint: '' }))
  const taskRows = tasks
    .filter((task) => `${task.id} ${task.title} ${task.status}`.toLowerCase().includes(query))
    .map((task) => ({ key: `task-${task.id.replace('#', '')}`, main: `任务 ${task.id} · ${task.title}`, sub: `Foundry Core · ${task.status}`, keyHint: '打开' }))
  return views.concat(query ? taskRows : [])
})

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

async function loadRuntime(): Promise<void> {
  const paths = [
    '/api/nodes',
    '/api/sessions',
    '/api/registry',
    '/api/notifications',
    '/api/audit',
  ]
  const results = await Promise.all(paths.map(async (url) => {
    try {
      const response = await fetch(url)
      if (!response.ok) return null
      return await response.json()
    } catch {
      return null
    }
  }))
  const [nodes, apiSessions, registry, notifications, audit] = results
  if (!nodes || !apiSessions || !registry || !notifications || !audit) return
  if (Array.isArray(nodes)) runtimeNodes.value = nodes as typeof runtimeNodes.value
  if (Array.isArray(registry)) runtimeRegistry.value = registry as typeof runtimeRegistry.value
  if (Array.isArray(notifications)) runtimeNotifications.value = notifications as typeof runtimeNotifications.value
  if (Array.isArray(audit)) runtimeAudit.value = audit as typeof runtimeAudit.value
  if (Array.isArray(apiSessions)) runtimeSessions.value = apiSessions as typeof runtimeSessions.value
  if (apiSessions.length > 0) {
    sessions.value = (apiSessions as Array<{ title: string; cwd: string; fd_agent?: string; fd_node?: string }>).map((item) => ({
      title: item.title,
      context: item.cwd || 'ACP 会话',
      agent: item.fd_agent || '自动选择',
      updated: '刚刚',
      node: item.fd_node || '未知节点',
    }))
  }
  runtimeLoaded.value = true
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

function openGuideStep(index: number): void {
  setupStep.value = index
  scene.value = 'app'
  const targets: ViewName[] = ['environments', 'projects', 'environments']
  const target = targets[index] ?? 'workspace'
  show(target)
  if (index === 0) openForm('environment')
  else if (index === 1) openForm('project')
}

function completeGuideStep(): void {
  scene.value = 'app'
  show('workspace')
}

function show(value: string): void {
  if (!isSupportedView(value)) return
  view.value = value
  drawerOpen.value = false
  moreOpen.value = false
  commandOpen.value = false
  activeForm.value = ''
  actionOpen.value = false
}

function openForm(name: string): void {
  formData.name = ''
  formData.kind = 'Agent'
  formData.agent = '自动选择'
  activeForm.value = name
  moreOpen.value = false
}

function closeForm(): void {
  activeForm.value = ''
}

function submitForm(): void {
  const name = formData.name.trim()
  if (!name) {
    message.value = '请先填写名称'
    return
  }
  if (activeForm.value === 'session' || activeForm.value === 'tab') {
    const session: AgentSession = {
      title: name,
      context: 'Foundry Core · 主环境',
      agent: formData.kind === 'Agent' ? `${formData.agent}（自动选择）` : formData.kind,
      updated: '刚刚',
      node: 'mac-mini',
    }
    sessions.value.unshift(session)
    activePane.value.tabs.push(session)
    activePane.value.active = activePane.value.tabs.length - 1
  }
  message.value = `已创建：${name}`
  closeForm()
}

function openAction(title: string, note: string): void {
  actionTitle.value = title
  actionNote.value = note
  actionOpen.value = true
}

function closeAction(): void {
  actionOpen.value = false
}

function openSession(session: AgentSession, newPane = false): void {
  if (newPane) addPane()
  const pane = activePane.value
  const index = pane.tabs.findIndex((tab) => tab.title === session.title)
  if (index >= 0) pane.active = index
  else {
    pane.tabs.push({ ...session })
    pane.active = pane.tabs.length - 1
  }
  show('workspace')
}

function addPane(): void {
  paneSeq += 1
  const tab = activeTab.value
  panes.value.push({ id: paneSeq, tabs: tab ? [{ ...tab }] : [], active: 0 })
  activePaneId.value = paneSeq
}

function closePane(id: number): void {
  if (panes.value.length === 1) return
  panes.value = panes.value.filter((pane) => pane.id !== id)
  if (activePaneId.value === id) activePaneId.value = panes.value[0].id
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
    activeForm.value = ''
    actionOpen.value = false
    archiveConfirmOpen.value = false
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

async function markAllRead(): Promise<void> {
  if (runtimeLoaded.value) {
    await fetch('/api/notifications/read-all', { method: 'POST' })
    await loadRuntime()
    return
  }
  fallbackNotices.value.splice(0, fallbackNotices.value.length)
}

function archiveProject(): void {
  archiveConfirmOpen.value = false
  message.value = '项目已归档'
}

watch(() => view.value, (next) => {
  if (next === 'notifications' || next === 'audit' || next === 'environments' || next === 'registry') {
    void loadRuntime()
  }
})

onMounted(() => {
  void loadAuth()
  void loadRuntime()
  window.addEventListener('keydown', onGlobalKeydown)
})
onUnmounted(() => window.removeEventListener('keydown', onGlobalKeydown))
</script>

<template>
  <section v-if="scene === 'auth'" class="auth-shell" data-scene="login">
    <div class="auth-card">
      <div class="brand-line"><span class="mark">F</span> FOUNDRY</div>
      <h1>登录 Foundry</h1>
      <p class="desc">单用户自托管。输入管理密码进入工作区；节点使用独立密钥对，不在这里登录。</p>
      <label>管理密码</label>
      <input v-model="password" type="password" data-test="login-password" placeholder="密码" />
      <button class="primary" data-test="login-submit" @click="submitLogin">登录</button>
      <p class="hint">未设置密码时会自动进入首次启动引导。会话过期不会回到这里。</p>
      <p class="message">{{ message }}</p>
    </div>
  </section>

  <section v-else-if="scene === 'setup-password'" class="auth-shell" data-scene="setup-password">
    <div class="auth-card">
      <div class="brand-line"><span class="mark">F</span> FOUNDRY</div>
      <div class="stepper"><span class="on">1 · 设置密码</span><span>2 · 完成</span></div>
      <h1>首次启动 · 设置密码</h1>
      <p class="desc">这是 Web 管理密码。设置后即可进入工作区；节点准入令牌在环境页生成。</p>
      <label>管理密码</label>
      <input v-model="password" type="password" data-test="setup-password" placeholder="至少 8 位" />
      <label>确认密码</label>
      <input v-model="confirm" type="password" data-test="setup-confirm" placeholder="确认密码" />
      <button class="primary" data-test="setup-submit" @click="submitSetup">设置并继续</button>
      <p class="message">{{ message }}</p>
    </div>
  </section>

  <section v-else-if="scene === 'guide'" class="auth-shell" data-scene="setup-done">
    <div class="auth-card">
      <div class="brand-line"><span class="mark">F</span> FOUNDRY</div>
      <div class="stepper"><span class="on">1 · 设置密码</span><span class="on">2 · 完成</span></div>
      <h1>密码已设置</h1>
      <p class="desc">Web 管理密码已写入；当前会话已登录，不需要再去登录页。</p>
      <div class="guide-list">
        <div class="guide-row" :class="{ current: setupStep === 0, done: setupStep > 0 }"><b>创建第一个环境</b><span>环境是最大管理项，资源放在环境下；当前不支持没有环境的项目</span><button data-test="guide-environment" @click="openGuideStep(0)">去创建</button></div>
        <div class="guide-row" :class="{ current: setupStep === 1, done: setupStep > 1 }"><b>创建第一个项目</b><span>项目选择可用环境；任务和通知都挂在项目下</span><button data-test="guide-project" @click="openGuideStep(1)">去创建</button></div>
        <div class="guide-row" :class="{ current: setupStep === 2, done: setupStep > 2 }"><b>接入节点</b><span>在环境页生成一次性准入令牌，节点主动外联</span><button data-test="guide-node" @click="openGuideStep(2)">看令牌</button></div>
      </div>
      <div class="auth-actions"><button data-test="guide-later" @click="openGuideStep(2)">稍后再说 · 去环境</button><button class="primary" data-test="guide-next" @click="completeGuideStep">进入工作区</button></div>
    </div>
  </section>

  <main v-else class="app-shell" data-scene="app">
    <aside class="rail" :class="{ open: drawerOpen }" data-test="rail">
      <button class="brand" data-test="rail-brand" @click="show('workspace')"><span class="mark">F</span> FOUNDRY</button>
      <button class="rail-search" data-test="open-command-rail" @click="commandOpen = true">⌕ 搜索 / 命令 <span>⌘K</span></button>
      <nav>
        <section class="nav-group">
          <div class="nav-item"><span class="ico">E</span><button data-test="rail-environments" @click="show('environments')">环境</button><span class="badge">3</span><button class="nav-add" data-test="add-environment" @click="openForm('environment')">＋</button></div>
          <div v-for="env in environments" :key="env.name" class="nav-children">
            <button class="nav-child" data-test="rail-environment" @click="show('environments')"><span class="dot" :class="env.status === '在线' ? 'on' : 'off'"></span>{{ env.name }}<span>{{ env.resources.length }} 资源</span></button>
            <div v-for="resource in env.resources" :key="resource" class="nav-resource"><span class="ic">$</span>{{ resource }}</div>
          </div>
        </section>
        <section class="nav-group">
          <div class="nav-item"><span class="ico">P</span><button data-test="rail-projects" @click="show('projects')">项目</button><span class="badge">3 在跑</span><button class="nav-add" data-test="add-project" @click="openForm('project')">＋</button></div>
          <button v-for="project in projects" :key="project.name" class="nav-child" data-test="rail-project" @click="show('projects')">{{ project.name }}<span>{{ project.running }} 在跑</span></button>
        </section>
        <section class="nav-group session-group">
          <div class="nav-item"><span class="ico">W</span><button data-test="rail-sessions" @click="show('sessions')">最近会话</button><span class="badge">{{ sessions.length }}</span><button class="nav-add" data-test="add-session" @click="openForm('session')">＋</button></div>
          <button v-for="session in sessions" :key="session.title" class="nav-child" data-test="rail-session" @click="openSession(session)">{{ session.title }}<span>{{ session.updated }}</span></button>
        </section>
      </nav>
      <footer>
        <button data-test="rail-notifications" @click="show('notifications')">通知 <span class="badge">4</span></button>
        <button data-test="rail-more" @click="moreOpen = !moreOpen">更多</button>
        <div v-if="moreOpen" class="more-menu">
          <button data-test="more-audit" @click="show('audit')">审计日志</button>
          <button data-test="more-settings" @click="show('settings')">设置</button>
          <button data-test="more-shortcuts" @click="shortcutsOpen = true">快捷键</button>
          <div class="divider"></div>
          <button data-test="more-logout" @click="logoutConfirmOpen = true">退出</button>
        </div>
      </footer>
    </aside>

    <section class="content" :data-test="`view-${view}`">
      <template v-if="view === 'workspace'">
        <div class="page-head" data-test="view-workspace"><h2>工作区</h2><span>默认单 pane；按需分栏；会话上下文在顶部展开收起；消息区为单列事件流</span><span class="sp"></span><button data-test="new-session" @click="openForm('session')">＋ 新 Agent 会话</button><button data-test="new-pane" @click="addPane">＋ 新分栏</button></div>
        <div class="ws-panes" :class="panes.length > 1 ? 'multi' : 'single'">
          <article v-for="pane in panes" :key="pane.id" class="pane">
            <div class="pane-tabs">
              <button v-for="(tab, index) in pane.tabs" :key="tab.title" :class="{ active: index === pane.active }" data-test="pane-tab" @click="pane.active = index">{{ tab.title }}</button>
              <button v-if="pane.tabs[pane.active]" data-test="new-connection" @click="openForm('tab')">＋</button>
              <span class="sp"></span>
              <button v-if="panes.length > 1" data-test="close-pane" @click="closePane(pane.id)">×</button>
            </div>
            <template v-if="activeTab">
              <div class="agent-context">
                <span class="dot run"></span><b>#18 · {{ activeTab.title }}</b><span>agent: {{ activeTab.agent }}</span><span>node: {{ activeTab.node }}</span><span class="sp"></span>
                <button data-test="toggle-context" @click="contextExpanded = !contextExpanded">{{ contextExpanded ? '收起上下文' : '展开上下文' }}</button>
                <div v-if="contextExpanded" class="agent-context-details">关联任务 #42 · 资源 MCP repo/docs/staging-mysql · 配置 v12 · 环境 主环境</div>
              </div>
              <div class="events">
                <div class="event"><span class="who">user</span><span>请检查登录过期后的处理。</span></div>
                <div class="event"><span class="who">agent</span><span>已定位到 token 续期分支，正在核对工作区状态。</span></div>
                <div class="event"><span class="who">tool</span><span>ACP · session/list → sessions: 4 · resume_allowed: true</span></div>
                <div class="event"><span class="who">warn</span><span>权限确认必须在节点本机完成，Hub 不中转确认结果。</span></div>
              </div>
              <div class="chat-input">
                <div><button data-test="chat-at">@ 引用</button><button data-test="chat-file">文件</button><button data-test="chat-command">/ 命令</button></div>
                <textarea placeholder="@ 引用上下文，/ 输入命令；Shift+Enter 换行"></textarea>
                <div><span>Enter 发送 · Shift+Enter 换行</span><span class="sp"></span><span>agent: {{ activeTab.agent }}</span></div>
              </div>
            </template>
          </article>
        </div>
      </template>

      <template v-else-if="view === 'sessions'">
        <div class="page-head" data-test="view-sessions"><h2>会话列表</h2><span>最近会话入口；点击会话在工作区当前 pane 打开；支持新分栏打开</span><span class="sp"></span><button data-test="new-session" @click="openForm('session')">＋ 新 Agent 会话</button></div>
        <div class="panel">
          <h3>最近会话</h3>
          <table class="tbl">
            <thead><tr><th>会话</th><th>上下文</th><th>Agent</th><th>更新</th><th>操作</th></tr></thead>
            <tbody>
              <tr v-for="session in sessions" :key="session.title">
                <td>{{ session.title }}</td><td>{{ session.context }}</td><td>{{ session.agent }}</td><td>{{ session.updated }}</td>
                <td><button data-test="session-continue" @click="openSession(session)">继续</button><button data-test="session-new-pane" @click="openSession(session, true)">新分栏打开</button><button @click="openAction('会话操作', session.title)">⋯</button></td>
              </tr>
            </tbody>
          </table>
        </div>
      </template>

      <template v-else-if="view === 'projects'">
        <div class="page-head" data-test="view-projects"><h2>项目</h2><span>Foundry Core · 有代码 · 可用多个环境</span><span class="sp"></span><button data-test="new-project" @click="openForm('project')">＋ 新建项目</button><button data-test="archive-project" @click="archiveConfirmOpen = true">归档项目</button><button data-test="new-task" @click="openForm('task')">＋ 新建任务</button></div>
        <div class="stats"><div><b>3</b><span>在跑</span></div><div><b>1</b><span>等你决定</span></div><div><b>2</b><span>待验收</span></div><div><b>1</b><span>最近失败</span></div></div>
        <div class="panel"><h3>可用环境</h3><p>项目必须选择环境，当前只支持一个环境；任务运行时继承该环境配置和资源 MCP。</p><label><input type="radio" name="project-env" checked> 主环境 · 默认</label><label><input type="radio" name="project-env"> 家庭实验室 · 可用</label></div>
        <div class="board">
          <div v-for="status in ['待办','在跑','待验收','失败']" :key="status" class="board-col">
            <h3>{{ status }} <span>{{ tasks.filter((task) => task.status === status).length }}</span></h3>
            <button v-for="task in tasks.filter((task) => task.status === status)" :key="task.id" class="task-card" data-test="task-card" @click="show('task')"><b>{{ task.title }}</b><span>{{ task.meta }} · {{ task.id }}</span></button>
          </div>
        </div>
      </template>

      <template v-else-if="view === 'task'">
        <div class="page-head"><h2>任务 #42 · 迁移脚本 schema 冲突</h2><span>项目 Foundry Core · 环境 主环境 · 配置 v12</span><span class="sp"></span><button @click="show('projects')">关闭抽屉</button></div>
        <div class="panel"><p>状态：失败</p><p>约束：仅 mac-mini · dsh</p><p>验收：迁移幂等；测试全绿；写回失败原因</p><h3>时间线 / 因果链</h3><p>执行 #1 失败 · schema conflict</p><p>执行 #2 失败 · 同因：残留 worktree</p><p>唯一操作面：换节点重派 / 改任务再跑 / 打开执行现场</p></div>
      </template>

      <template v-else-if="view === 'environments'">
        <div class="page-head" data-test="view-environments"><h2>环境</h2><span>最大管理项：节点 / 资源 MCP / 配置同步 · 接入边界 · 主环境</span><span class="sp"></span><button data-test="open-registry" @click="show('registry')">Agent 注册表</button><button data-test="copy-environment" @click="openAction('复制当前环境', '一次性快照 · 非引用 / 非继承')">复制当前环境</button><button data-test="new-environment" @click="openForm('environment')">＋ 新建环境</button></div>
        <div class="environment-layout">
          <aside><button v-for="env in environments" :key="env.name" class="env-card" @click="openAction('查看环境', env.name)"><b>{{ env.name }}</b><span>{{ env.nodes }} 节点 · {{ env.agents }} Agent · {{ env.resourcesCount }} 资源</span><em>{{ env.config }}</em></button></aside>
          <div>
            <div class="panel"><h3>从这里开始</h3><p>项目必须选择环境；当前不支持没有环境的项目。</p><ol><li>创建环境</li><li>接入节点</li><li>登记资源 / MCP</li><li>同步环境配置</li></ol></div>
            <div class="panel"><h3>当前环境 Agent</h3><p>按节点查看哪些 Agent 能用，以及不能用的原因；没找到的不逐条展示。</p><button data-test="rescan-agents" @click="message = '已重新扫描'">重新扫描</button><table class="tbl"><thead><tr><th>节点</th><th>状态</th><th>Agent</th><th>版本</th></tr></thead><tbody><tr><td>devbox</td><td>在线</td><td>opencode · dsh</td><td>v0.12.0</td></tr></tbody></table></div>
            <div class="panel"><h3>资源 / MCP 候选</h3><table class="tbl"><thead><tr><th>名称</th><th>类型</th><th>作为 MCP</th><th>模式</th><th>授权</th></tr></thead><tbody><tr><td>devbox shell</td><td>SSH</td><td>是</td><td>—</td><td>默认继承</td></tr><tr><td>staging-mysql</td><td>MySQL</td><td>是</td><td>只读</td><td>任务授权</td></tr><tr><td>nas-s3</td><td>S3</td><td>否</td><td>—</td><td>不作为 MCP</td></tr></tbody></table><button data-test="new-resource" @click="openForm('resource')">＋ 新建资源</button></div>
            <div class="panel"><h3>配置同步</h3><p>模型提供商 / 技能 / 规则 / 上下文。配置下发到当前环境所有 Agent，不自动同步。</p><button data-test="sync-config" @click="message = '配置已生成新版本，等待同步'">同步配置</button><button @click="openAction('从其他环境复制配置', '一次性快照 · 非引用 / 非继承')">从其他环境复制配置</button></div>
            <div class="panel"><h3>节点与准入</h3><p>节点主动外联；Hub 不暴露入站端口。</p><button data-test="init-token" @click="message = '已初始化新令牌，旧令牌已失效'">＋ 初始化新令牌</button><p class="mono">fdjoin_9c2… · 有效 · 10 min ago</p></div>
            <div class="panel"><h3>Agent 来源</h3><p>通用 ACP 客户端 + Registry 元数据；不为具体 agent 写适配逻辑。</p><button @click="show('registry')">打开 Agent 注册表</button></div>
          </div>
        </div>
      </template>

      <template v-else-if="view === 'registry'">
        <div class="page-head"><h2>Agent 注册表</h2><span>Agent Client Protocol Registry · 通用 ACP 客户端</span><span class="sp"></span><button @click="show('environments')">返回环境</button><button @click="message = '元数据已刷新'">刷新元数据</button></div>
        <div class="panel"><h3>Registry 元数据</h3><p>Foundry 只消费 id / name / version / license / icon / distribution / authMethods 等通用元数据；实际可用性由 node 启动后的 ACP initialize 握手决定。</p><table class="tbl"><thead><tr><th>Agent</th><th>版本</th><th>许可</th><th>分发</th><th>ACP 状态</th></tr></thead><tbody><tr v-for="row in runtimeRegistry" :key="row.id"><td>{{ row.name }}</td><td>{{ row.version }}</td><td>Apache-2.0</td><td>registry</td><td>{{ Array.isArray(row.authMethods) && row.authMethods.length ? '待握手' : '能用' }}</td></tr><tr v-if="runtimeRegistry.length === 0"><td>Amp</td><td>0.13.0</td><td>Apache-2.0</td><td>binary</td><td>能用</td></tr></tbody></table></div>
      </template>

      <template v-else-if="view === 'notifications'">
        <div class="page-head"><h2>通知</h2><span>审批 / 完成 / 失败 / 系统</span><span class="sp"></span><button data-test="read-all" @click="markAllRead">全部已读</button></div>
        <div class="panel"><h3>待处理</h3><div v-for="notice in noticeList" :key="notice.title" class="notice"><span class="chip">{{ notice.kind }}</span><div><b>{{ notice.title }}</b><span>{{ notice.meta }}</span></div><button data-test="notice-open" @click="show('task')">查看任务</button></div></div>
      </template>

      <template v-else-if="view === 'audit'">
        <div class="page-head"><h2>审计日志</h2><span>跨项目 / 节点 / 资源的统一操作留痕</span></div>
        <table class="tbl"><thead><tr><th>时间</th><th>对象</th><th>动作</th><th>来源</th><th>结果</th></tr></thead><tbody><tr v-for="row in runtimeAudit" :key="`${row.object}-${row.action}-${row.result}`"><td>刚刚</td><td>{{ row.object }}</td><td>{{ row.action }}</td><td>{{ row.source }}</td><td>{{ row.result }}</td></tr><tr v-if="runtimeAudit.length === 0"><td>2m ago</td><td>主环境配置 v12</td><td>同步到 Agent</td><td>环境页</td><td>成功</td></tr></tbody></table>
      </template>

      <template v-else-if="view === 'settings'">
        <div class="page-head"><h2>设置</h2><span>登录状态 / 节点准入 / 主题</span></div>
        <div class="panel"><h3>登录状态</h3><p>Web 会话有效 · token 剩余 14:32</p><button data-test="simulate-expired" @click="renewOpen = true">模拟 token 过期</button></div>
        <div class="panel"><h3>主题</h3><button @click="message = 'dark'">dark</button><button @click="message = 'eye'">eye</button><button @click="message = 'light'">light</button></div>
      </template>
    </section>

    <div v-if="drawerOpen" class="scrim" data-test="drawer-scrim" @click="drawerOpen = false"></div>
    <button v-if="drawerOpen" class="mobile-rail-button" data-test="open-drawer" @click="drawerOpen = false">×</button>
    <button v-else class="mobile-rail-button" data-test="open-drawer" @click="drawerOpen = true">☰</button>
    <div v-if="commandOpen" class="dialog" data-test="command-dialog">
      <input v-model="commandText" data-test="command-input" placeholder="跳项目 / 找任务 / 开资源 / 新建" />
      <button v-for="item in commandMatches" :key="item.key" :data-test="`command-${item.key}`" @click="item.key.startsWith('task-') ? show('task') : show(item.key)">{{ item.main }} <small>{{ item.sub }}</small></button>
    </div>
    <div v-if="activeForm" class="dialog" data-test="form-dialog">
      <h3>{{ activeForm === 'session' ? '新建 Agent 会话' : activeForm === 'resource' ? '新建资源' : activeForm === 'task' ? '新建任务' : '新建' }}</h3>
      <input v-model="formData.name" data-test="form-name" placeholder="名称" />
      <select v-if="activeForm === 'tab'" v-model="formData.kind" data-test="form-kind"><option>Agent</option><option>SSH</option><option>SQL</option><option>Redis</option><option>Files</option><option>S3</option></select>
      <select v-if="activeForm === 'session' || (activeForm === 'tab' && formData.kind === 'Agent')" v-model="formData.agent" data-test="form-agent"><option>自动选择</option><option>opencode</option><option>goose</option><option>dsh</option></select>
      <button data-test="form-cancel" @click="closeForm">取消</button><button class="primary" data-test="form-submit" @click="submitForm">创建</button>
    </div>
    <div v-if="actionOpen" class="dialog" data-test="action-dialog"><h3>{{ actionTitle }}</h3><p>{{ actionNote }}</p><button data-test="action-cancel" @click="closeAction">取消</button><button class="primary" data-test="action-submit" @click="closeAction">确定</button></div>
    <div v-if="archiveConfirmOpen" class="dialog" data-test="archive-confirm"><h3>归档项目</h3><p>归档后项目不再出现在默认列表，历史任务和审计仍保留。</p><button @click="archiveConfirmOpen = false">取消</button><button class="danger" data-test="archive-submit" @click="archiveProject">确认归档</button></div>
    <div v-if="shortcutsOpen" class="dialog" data-test="shortcuts-dialog"><h3>快捷键</h3><p v-for="key in shortcutKeys" :key="key">{{ key }}</p></div>
    <div v-if="renewOpen" class="dialog" data-test="renew-dialog"><h3>登录已过期</h3><input v-model="renewPassword" type="password" data-test="renew-password" /><button data-test="renew-submit" @click="submitRenew">续期</button></div>
    <div v-if="logoutConfirmOpen" class="dialog" data-test="logout-confirm"><p>退出后会回到登录页</p><button data-test="logout-submit" @click="confirmLogout">确认退出</button></div>
    <p v-if="message" class="message">{{ message }}</p>
  </main>
</template>
