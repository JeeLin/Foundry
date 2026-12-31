<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import { injectApp } from '../app-context'
import AppDialog from '../components/AppDialog.vue'
import ResourceWorkbenchPanel from '../components/ResourceWorkbenchPanel.vue'
import { NODE_ONLINE, PROBE_READY, SESSION_DONE, SESSION_PENDING_DECISION, SESSION_RUNNING } from '../model'
import type { ChatSession } from '../api'

const {
  stepsFor,
  stepsDoneFor,
  stepClass,
  formatClock,
  toolLines,
  diffLines,
  panes,
  sessionTab,
  resourceTab,
  focusPane,
  addPane,
  closePane,
  selectTab,
  closeActiveTab,
  show,
  sessionForPane,
  tabSessionId,
  tabSession,
  tabResourceGranted,
  openPaneResource,
  onDraftInput,
  onDraftKeyFor,
  onDraftFiles,
  onDraftDrop,
  removeDraftAttachment,
  sendFollowUpFor,
  sending,
  uploading,
  toggleBypassFor,
  decidePermissionFor,
  eventsFor,
  sessionMetaFor,
  permVisibleFor,
  sessionViews,
  toggleStepsFor,
  toggleToolFor,
  toolOpenFor,
  permNoteFor,
  permRequestFor,
  grantDockResourceFor,
  projectForSession,
  openProject,
  branchTooltip,
  nodeOfflineFor,
  mergeChoices,
  mergeStrategyFor,
  mergeStateLabel,
  mergeSessionAction,
  completeSessionAction,
  syncBranchAction,
  cleanupWorktreeAction,
  archiveSessionAction,
  restoreSessionAction,
  askDeleteSession,
  handoffAction,
  switchModelAction,
  switchAgentAction,
  projects,
  environments,
  runtimeNodes,
  providers,
  sessions,
  openSession,
} = injectApp()

const streamEls = ref<Record<number, HTMLElement | null>>({})
const streamAtBottom = ref<Record<number, boolean>>({})

function nodesForEnv(environment?: string): string[] {
  return environments.value.find((env) => env.name === environment)?.nodes ?? []
}
const cleanupTarget = ref('')
const handoffOpen = ref(false)
const handoffSourceId = ref('')
const handoffProjectId = ref('')
const handoffEnvironment = ref('')
const handoffNode = ref('')
const handoffMessage = ref('')
const switchModelOpen = ref(false)
const switchModelSourceId = ref('')
const switchModelProvider = ref('')
const switchModelValue = ref('')
const switchAgentOpen = ref(false)
const switchAgentSourceId = ref('')
const switchAgentValue = ref('')
const switchAgentMessage = ref('')

const switchModelChoices = computed(() => {
  const provider = providers.value.find((item) => item.name === switchModelProvider.value)
  const choices = [...(provider?.models ?? [])]
  if (switchModelValue.value && !choices.includes(switchModelValue.value)) choices.unshift(switchModelValue.value)
  return choices
})

const switchAgentOptions = computed(() => {
  const session = sessions.value.find((item) => item.id === switchAgentSourceId.value)
  const node = runtimeNodes.value.find((item) => item.name === session?.node)
  return (node?.agents ?? []).filter((agent) => agent.status === PROBE_READY).map((agent) => agent.id)
})

const handoffEnvironmentOptions = computed(() => {
  const project = projects.value.find((item) => item.id === handoffProjectId.value)
  return project ? project.environments : environments.value.map((item) => item.name)
})

const handoffNodeOptions = computed(() => runtimeNodes.value.filter((node) => node.status === NODE_ONLINE && node.environment === handoffEnvironment.value))

function hasGitProject(session: ChatSession | null): boolean {
  const project = projectForSession(session)
  return Boolean(project?.git_platform_id && project.git_repo)
}

function actionsBusy(session: ChatSession | null): boolean {
  if (!session) return true
  return session.status === SESSION_RUNNING || session.status === SESSION_PENDING_DECISION || session.fd_merge_state !== '' || Boolean(session.fd_switch_state)
}

function switchDisabled(session: ChatSession | null): boolean {
  if (!session) return true
  return session.status === SESSION_RUNNING || Boolean(session.fd_switch_state) || nodeOfflineFor(session)
}

function mergeDisabled(session: ChatSession | null): boolean {
  return !hasGitProject(session) || actionsBusy(session)
}

function completeDisabled(session: ChatSession | null): boolean {
  return !session || session.status === SESSION_DONE || session.status === SESSION_RUNNING || Boolean(session.fd_switch_state)
}

function sendDisabled(session: ChatSession | null): boolean {
  return nodeOfflineFor(session) || Boolean(session?.fd_switch_state)
}

function onMergeStrategyChange(sessionId: string, event: Event): void {
  mergeChoices[sessionId] = (event.target as HTMLSelectElement).value
}

function openCleanup(sessionId: string): void {
  cleanupTarget.value = sessionId
}

function closeCleanup(): void {
  cleanupTarget.value = ''
}

async function confirmCleanup(force: boolean): Promise<void> {
  const target = cleanupTarget.value
  if (!target) return
  cleanupTarget.value = ''
  await cleanupWorktreeAction(target, force)
}

function syncHandoffNodes(): void {
  const options = handoffNodeOptions.value
  handoffNode.value = options.some((node) => node.name === handoffNode.value) ? handoffNode.value : (options[0]?.name ?? '')
}

function syncHandoffEnvironment(): void {
  const options = handoffEnvironmentOptions.value
  if (!options.includes(handoffEnvironment.value)) handoffEnvironment.value = options[0] ?? ''
  syncHandoffNodes()
}

function openHandoff(sessionId: string, session: ChatSession | null): void {
  handoffSourceId.value = sessionId
  const remembered = projects.value.find((item) => item.id === session?.project_id && !item.archived)
  handoffProjectId.value = remembered ? remembered.id : ''
  handoffEnvironment.value = session?.environment ?? ''
  handoffMessage.value = ''
  syncHandoffEnvironment()
  handoffOpen.value = true
}

function closeHandoff(): void {
  handoffOpen.value = false
}

async function submitHandoff(): Promise<void> {
  const source = handoffSourceId.value
  const node = handoffNode.value
  if (!source || !node) return
  const payload = {
    project_id: handoffProjectId.value,
    environment: handoffEnvironment.value,
    node,
    message: handoffMessage.value,
  }
  handoffOpen.value = false
  await handoffAction(source, payload)
}

function openTransfer(targetId: string): void {
  const target = sessions.value.find((item) => item.id === targetId)
  if (target) void openSession(target)
}

function syncSwitchModelChoice(): void {
  const provider = providers.value.find((item) => item.name === switchModelProvider.value)
  if (provider && !provider.models.includes(switchModelValue.value)) {
    switchModelValue.value = provider.default_model || provider.models[0] || ''
  }
}

function openSwitchModel(sessionId: string, session: ChatSession | null): void {
  switchModelSourceId.value = sessionId
  switchModelProvider.value = session?.model_provider || providers.value[0]?.name || ''
  switchModelValue.value = session?.model ?? ''
  switchModelOpen.value = true
  syncSwitchModelChoice()
}

function closeSwitchModel(): void {
  switchModelOpen.value = false
}

async function submitSwitchModel(): Promise<void> {
  const source = switchModelSourceId.value
  if (!source || !switchModelValue.value.trim()) return
  switchModelOpen.value = false
  await switchModelAction(source, { model: switchModelValue.value.trim(), provider: switchModelProvider.value })
}

function openSwitchAgent(sessionId: string, session: ChatSession | null): void {
  switchAgentSourceId.value = sessionId
  switchAgentValue.value = session?.agent ?? ''
  switchAgentMessage.value = ''
  switchAgentOpen.value = true
}

function closeSwitchAgent(): void {
  switchAgentOpen.value = false
}

async function submitSwitchAgent(): Promise<void> {
  const source = switchAgentSourceId.value
  if (!source || !switchAgentValue.value) return
  switchAgentOpen.value = false
  await switchAgentAction(source, { agent: switchAgentValue.value, message: switchAgentMessage.value })
}

function setStreamEl(paneId: number, el: unknown): void {
  if (!(el instanceof HTMLElement)) return
  streamEls.value[paneId] = el
  if (streamAtBottom.value[paneId] === undefined) streamAtBottom.value[paneId] = true
}

function onStreamScroll(paneId: number): void {
  const el = streamEls.value[paneId]
  if (!el) return
  const gap = el.scrollHeight - el.scrollTop - el.clientHeight
  streamAtBottom.value[paneId] = gap <= 24
}

function scrollPane(paneId: number): void {
  const el = streamEls.value[paneId]
  if (!el) return
  el.scrollTop = el.scrollHeight
  streamAtBottom.value[paneId] = true
}

function scrollToEvent(paneId: number, eventId: number): void {
  const root = streamEls.value[paneId]
  if (!root) return
  const target = Array.from(root.querySelectorAll<HTMLElement>('[data-event-id]')).find((node) => Number(node.dataset.eventId) === eventId)
  if (!target) return
  target.scrollIntoView({ block: 'center' })
}

watch(() => panes.value.map((pane) => {
  const tab = sessionTab(pane)
  return tab ? eventsFor(tab.sessionId).length : 0
}), async () => {
  await nextTick()
  for (const pane of panes.value) {
    if (streamAtBottom.value[pane.id] !== false) scrollPane(pane.id)
  }
})
</script>

<template>
  <div class="view-inner" data-test="view-conversation">
    <div class="page-head">
      <h1>工作区</h1>
      <span class="sub">默认单 pane；按需分栏；会话与资源标签可并存</span>
      <span class="sp"></span>
      <button type="button" class="btn btn-sm" data-test="new-pane" @click="addPane">＋ 新分栏</button>
      <button type="button" class="btn btn-sm" data-test="workspace-new-chat" @click="show('chat')">新对话</button>
    </div>
    <div class="ws-panes" :class="panes.length > 1 ? 'multi' : 'single'">
      <article v-for="pane in panes" :key="pane.id" class="pane" data-test="pane" @click.self="focusPane(pane.id)">
        <div class="pane-tabs">
          <button v-for="(tab, index) in pane.tabs" :key="tab.key" type="button" :class="{ active: pane.active === index }" :data-test="`pane-tab-${tab.kind}`" @click.stop="selectTab(pane.id, index)">{{ tab.title }}</button>
          <button v-if="pane.tabs.length" type="button" data-test="pane-tab-close" title="关闭标签" @click.stop="closeActiveTab(pane.id)">×</button>
          <span class="sp"></span>
          <button v-if="panes.length > 1" type="button" class="btn btn-ghost btn-sm" data-test="close-pane" @click.stop="closePane(pane.id)">关闭分栏</button>
        </div>
        <template v-if="sessionTab(pane)">
          <div v-if="sessionForPane(pane)" class="conv-body" data-test="session-tab">
            <div class="conv-main">
              <div class="conv-head">
                <span class="title">{{ sessionForPane(pane)?.title }}</span>
                <span class="meta">{{ sessionMetaFor(sessionForPane(pane)) }}</span>
                <button v-if="projectForSession(sessionForPane(pane))" type="button" class="chip accent" data-test="conv-project-chip" @click.stop="openProject(projectForSession(sessionForPane(pane))?.id ?? '')">项目 {{ projectForSession(sessionForPane(pane))?.name }}</button>
                <a v-if="sessionForPane(pane)?.fd_issue_url" :href="sessionForPane(pane)?.fd_issue_url" target="_blank" rel="noreferrer" class="chip" :title="sessionForPane(pane)?.fd_issue_title" data-test="conv-issue-chip">#{{ sessionForPane(pane)?.fd_issue_number }}</a>
                <span v-if="sessionForPane(pane)?.fd_work_branch || sessionForPane(pane)?.work_dir" class="chip mono" :title="branchTooltip(sessionForPane(pane))" data-test="conv-branch-chip">{{ sessionForPane(pane)?.fd_work_branch || '工作目录' }}</span>
                <span class="chip" data-test="conv-node-chip">{{ sessionForPane(pane)?.node }}</span>
                <span v-if="sessionForPane(pane)?.fd_switch_state" class="chip warn" data-test="conv-switch-chip">{{ sessionForPane(pane)?.fd_switch_state }}中…</span>
                <span class="sp"></span>
                <span class="chip" :class="{ warn: sessionForPane(pane)?.bypass }" data-test="perm-chip">{{ sessionForPane(pane)?.bypass ? '权限：自动放行' : '权限：需要批准' }}</span>
                <button type="button" class="switch" :class="{ on: sessionForPane(pane)?.bypass }" data-test="bypass-toggle" title="打开后 Hub 自动回复允许并记审计" @click.stop="toggleBypassFor(pane.id)"><span class="knob"></span>bypass</button>
              </div>
              <div class="conv-actions" data-test="conv-actions">
                <button v-if="projectForSession(sessionForPane(pane))?.git_repo" type="button" class="btn btn-sm" data-test="sync-branch" :disabled="actionsBusy(sessionForPane(pane))" @click.stop="syncBranchAction(tabSessionId(pane))">同步主分支</button>
                <template v-if="projectForSession(sessionForPane(pane))">
                  <div class="merge-controls" data-test="merge-controls">
                    <select data-test="merge-strategy-select" :value="mergeStrategyFor(sessionForPane(pane))" :disabled="mergeDisabled(sessionForPane(pane))" @change="onMergeStrategyChange(tabSessionId(pane), $event)">
                      <option value="pr_manual">PR / MR 手动合并</option>
                      <option value="pr_auto">PR / MR 自动合并</option>
                      <option value="local_merge">本地合并</option>
                    </select>
                    <button type="button" class="btn btn-sm" data-test="merge-btn" :disabled="mergeDisabled(sessionForPane(pane))" @click.stop="mergeSessionAction(tabSessionId(pane), mergeStrategyFor(sessionForPane(pane)))">合入</button>
                  </div>
                  <span v-if="!hasGitProject(sessionForPane(pane))" class="hint" data-test="merge-hint">该项目未绑定 Git 平台仓库</span>
                  <a v-if="sessionForPane(pane)?.fd_pr_url" :href="sessionForPane(pane)?.fd_pr_url" target="_blank" rel="noreferrer" class="chip" data-test="pr-link">PR / MR</a>
                  <span v-if="sessionForPane(pane)?.fd_merge_state" class="chip" data-test="merge-state">{{ mergeStateLabel(sessionForPane(pane)?.fd_merge_state) }}</span>
                  <button v-if="projectForSession(sessionForPane(pane))?.git_repo && sessionForPane(pane)?.work_dir" type="button" class="btn btn-ghost btn-sm" data-test="cleanup-btn" :disabled="actionsBusy(sessionForPane(pane))" @click.stop="openCleanup(tabSessionId(pane))">清理工作目录</button>
                </template>
                <span v-else class="hint" data-test="merge-hint">未绑定 Git 仓库，可标记完成</span>
                <button type="button" class="btn btn-sm" data-test="switch-model-btn" :disabled="switchDisabled(sessionForPane(pane))" @click.stop="openSwitchModel(tabSessionId(pane), sessionForPane(pane))">换模型</button>
                <button type="button" class="btn btn-sm" data-test="switch-agent-btn" :disabled="switchDisabled(sessionForPane(pane))" @click.stop="openSwitchAgent(tabSessionId(pane), sessionForPane(pane))">换 Agent</button>
                <button type="button" class="btn btn-sm" data-test="complete-session" :disabled="completeDisabled(sessionForPane(pane))" @click.stop="completeSessionAction(tabSessionId(pane))">标记完成</button>
                <button v-if="!sessionForPane(pane)?.archived" type="button" class="btn btn-sm" data-test="conv-archive" :disabled="actionsBusy(sessionForPane(pane))" @click.stop="archiveSessionAction(tabSessionId(pane))">归档会话</button>
                <template v-else>
                  <button type="button" class="btn btn-sm" data-test="conv-restore" @click.stop="restoreSessionAction(tabSessionId(pane))">恢复会话</button>
                  <button type="button" class="btn btn-sm" data-test="conv-delete" @click.stop="askDeleteSession(sessionForPane(pane)!)">删除会话</button>
                </template>
                <button v-if="sessionForPane(pane)?.fd_transfer_to" type="button" class="chip accent" data-test="transfer-chip" @click.stop="openTransfer(sessionForPane(pane)?.fd_transfer_to ?? '')">已转交 →</button>
                <span class="sp"></span>
                <button type="button" class="btn btn-ghost btn-sm" data-test="handoff-btn" @click.stop="openHandoff(tabSessionId(pane), sessionForPane(pane))">换项目 / 换节点 → 新建会话</button>
              </div>
              <div v-if="nodeOfflineFor(sessionForPane(pane))" class="notice-bar conv-notice" data-test="node-offline-bar">
                <span class="dot dot-warn"></span>
                <span>节点 {{ sessionForPane(pane)?.node }} 当前离线，无法继续发送；可换节点新建会话。</span>
              </div>
              <div v-if="stepsFor(tabSessionId(pane)).length > 0" class="steps" :class="{ closed: sessionViews[tabSessionId(pane)]?.stepsClosed }" data-test="steps">
                <div class="steps-head" data-test="steps-toggle" @click.stop="toggleStepsFor(tabSessionId(pane))">
                  <span class="dot" :class="stepsDoneFor(tabSessionId(pane)) === stepsFor(tabSessionId(pane)).length ? 'dot-on' : 'dot-run'"></span><b>步骤清单</b><span class="mono steps-count">{{ stepsDoneFor(tabSessionId(pane)) }} / {{ stepsFor(tabSessionId(pane)).length }} 步</span><span class="sp"></span><span class="hint">ACP plan 上报 · Hub DB</span>
                </div>
                <div class="steps-list">
                  <div v-for="step in stepsFor(tabSessionId(pane))" :key="step.seq" class="step" data-test="step-item"><span class="st" :class="stepClass(step.status)">{{ step.status }}<template v-if="step.attempt > 1"> ×{{ step.attempt }}</template></span><span class="t">{{ step.title }}</span><span class="tm">{{ step.started_at ? formatClock(step.started_at) : '—' }} – {{ step.finished_at ? formatClock(step.finished_at) : '—' }}</span></div>
                </div>
              </div>
              <div :ref="(el) => setStreamEl(pane.id, el)" class="events" data-test="events" @scroll="onStreamScroll(pane.id)">
                <div v-for="event in eventsFor(tabSessionId(pane))" :key="event.id" class="ev" :class="event.kind" :data-event-id="event.id" data-test="event-item">
                  <span class="who">{{ event.kind }}</span>
                  <div class="body">
                    <div v-if="event.kind === 'tool'" class="toolcard" :class="{ open: toolOpenFor(tabSessionId(pane), event.id) }" data-test="toolcard">
                      <div class="th" @click.stop="toggleToolFor(tabSessionId(pane), event.id)">{{ event.tool_name || 'tool' }}<template v-if="event.tool_detail"> · {{ event.tool_detail }}</template><span class="th-toggle">{{ toolOpenFor(tabSessionId(pane), event.id) ? '收起 ▴' : '展开 ▾' }}</span></div>
                      <div class="tb">{{ toolLines(event) }}</div>
                    </div>
                    <template v-else>{{ event.body }}</template>
                    <div v-if="event.kind === 'user' && event.tool_name === 'fd.attachments'" class="attachment-summary" data-test="event-attachments">附件：{{ event.tool_detail }}</div>
                    <div v-if="event.kind !== 'tool' && diffLines(event).length" class="diff">
                      <div v-for="(line, index) in diffLines(event)" :key="index" :class="line.cls">{{ line.text }}</div>
                    </div>
                    <div v-if="event.kind === 'user'" class="sub">项目 {{ projectForSession(sessionForPane(pane))?.name || '无项目' }} · 环境 {{ sessionForPane(pane)?.environment }} · 节点 {{ sessionForPane(pane)?.node }}</div>
                  </div>
                </div>
                <p v-if="eventsFor(tabSessionId(pane)).length === 0" class="hint" data-test="events-empty">还没有事件；Agent 的回复与工具调用会出现在这里。</p>
              </div>
              <button v-if="streamAtBottom[pane.id] === false" type="button" class="btn btn-sm jump-bottom" data-test="jump-bottom" title="滚动到最新消息" @click.stop="scrollPane(pane.id)">↓ 回到最底部</button>
              <div v-if="permVisibleFor(tabSessionId(pane))" class="perm" :class="{ bypassed: sessionForPane(pane)?.bypass || permNoteFor(tabSessionId(pane)) !== '' }" data-test="perm-card">
                <div class="ph"><span class="dot dot-warn"></span><b>权限请求</b><span class="sp"></span><span class="hint">来自 {{ sessionForPane(pane)?.agent }} · {{ sessionForPane(pane)?.node }}</span></div>
                <div class="pm">{{ permRequestFor(tabSessionId(pane))?.title || sessionForPane(pane)?.message }}</div>
                <div class="pa">
                  <button type="button" class="btn btn-primary btn-sm" data-test="perm-approve" @click.stop="decidePermissionFor(pane.id, 'once')">批准这次</button>
                  <button type="button" class="btn btn-sm" data-test="perm-session" @click.stop="decidePermissionFor(pane.id, 'session')">本会话都允许此类</button>
                  <button type="button" class="btn btn-sm" data-test="perm-reject" @click.stop="decidePermissionFor(pane.id, 'reject')">拒绝</button>
                  <button type="button" class="btn btn-ghost btn-sm" data-test="perm-open-res" @click.stop="openPaneResource(pane.id, 'sql')">查看资源</button>
                </div>
                <div class="auto">{{ permNoteFor(tabSessionId(pane)) || '已开启 bypass：Hub 自动回复允许，事件流记「自动放行」，审计照写。' }}</div>
              </div>
              <div class="compose-foot" @dragover.prevent @drop="onDraftDrop(tabSessionId(pane), $event)">
                <textarea :value="sessionViews[tabSessionId(pane)]?.draft ?? ''" placeholder="继续输入…" data-test="draft-input" @input="onDraftInput(pane.id, $event)" @keydown="onDraftKeyFor(pane.id, $event)"></textarea>
                <div v-if="sessionViews[tabSessionId(pane)]?.attachments?.length" class="attachment-row" data-test="draft-attachments">
                  <span v-for="(attachment, index) in sessionViews[tabSessionId(pane)]?.attachments ?? []" :key="`${attachment.name}-${index}`" class="attachment-chip" data-test="draft-attachment">
                    {{ attachment.name }} <small>{{ Math.max(1, Math.ceil(attachment.size / 1024)) }} KB</small>
                    <button type="button" data-test="remove-draft-attachment" title="移除附件" @click.stop="removeDraftAttachment(tabSessionId(pane), index)">×</button>
                  </span>
                </div>
                <p v-if="uploading" class="hint" data-test="draft-uploading">附件上传中…</p>
                <div class="sel-row">
                  <label class="btn btn-ghost btn-sm attach-label" data-test="draft-attach-file">＋ 附件<input data-test="draft-file-input" type="file" multiple accept="image/*,text/plain,text/markdown,text/csv,application/json,application/pdf" @change="onDraftFiles(tabSessionId(pane), $event)" /></label>
                  <span class="chip">@ 引用资源</span><span class="chip">/ 命令</span><span class="sp"></span>
                  <span class="hint">换项目或换节点 → 新建会话，带上旧记录</span>
                </div>
                <div class="sel-row">
                  <span class="hint shortcut-hint">Enter 发送 · Shift+Enter 换行</span><span class="sp"></span>
                  <button type="button" class="btn btn-primary btn-sm" data-test="send-draft" :disabled="sendDisabled(sessionForPane(pane)) || sending" @click.stop="sendFollowUpFor(pane.id)">发送</button>
                </div>
              </div>
            </div>
            <aside v-if="panes.length === 1" class="conv-outline" data-test="conv-outline" aria-label="已输入内容">
              <div class="conv-outline-title">已输入</div>
              <button
                v-for="event in eventsFor(tabSessionId(pane)).filter((item) => item.kind === 'user')"
                :key="event.id"
                type="button"
                class="conv-outline-item"
                data-test="conv-outline-item"
                :title="event.body"
                @click.stop="scrollToEvent(pane.id, event.id)"
              >
                {{ event.body }}
              </button>
              <p v-if="!eventsFor(tabSessionId(pane)).some((item) => item.kind === 'user')" class="hint" data-test="conv-outline-empty">还没有已输入内容</p>
            </aside>
          </div>
          <div v-else class="pane-empty" data-test="session-loading"><p>正在打开会话…</p></div>
        </template>
        <template v-else-if="resourceTab(pane)">
          <div class="dock-body" data-test="dock">
            <div v-if="resourceTab(pane)?.resource" class="dock-head" data-test="dock-head">
              {{ resourceTab(pane)?.resource?.name }}<span class="chip bad">{{ resourceTab(pane)?.resource?.mode }}</span><span class="chip">仅你可见</span>
              <span v-if="resourceTab(pane)?.resource?.mcp && tabSession(pane)" class="chip" :class="{ bad: !tabResourceGranted(pane) }" data-test="dock-grant-chip">MCP：{{ resourceTab(pane)?.resource?.mode }} · {{ tabResourceGranted(pane) ? '已授权本会话' : '未授权' }}</span>
              <button v-if="resourceTab(pane)?.resource?.mcp && tabSession(pane) && !tabResourceGranted(pane)" type="button" class="btn btn-sm" data-test="dock-grant" @click.stop="grantDockResourceFor(pane.id)">授权本会话</button>
            </div>
            <ResourceWorkbenchPanel
              v-if="resourceTab(pane)?.resource"
              :key="resourceTab(pane)?.key"
              :environment="resourceTab(pane)?.resource ? resourceTab(pane)!.environment : (tabSession(pane)?.environment || '')"
              :resource="resourceTab(pane)!.resource!"
              :session-id="tabSession(pane)?.id || ''"
              :nodes="nodesForEnv(resourceTab(pane)?.resource ? resourceTab(pane)!.environment : tabSession(pane)?.environment)"
              embedded
            />
            <div v-else class="term" data-test="dock-term-placeholder">{{ tabSession(pane)?.node || resourceTab(pane)?.environment }} · 会话 {{ tabSession(pane)?.id || '无' }}</div>
          </div>
        </template>
        <div v-else class="pane-empty" data-test="pane-empty">
          <p>还没有打开的会话</p>
          <button type="button" class="btn btn-sm" @click.stop="show('chat')">新建 Agent 会话</button>
        </div>
      </article>
    </div>
    <AppDialog :open="cleanupTarget !== ''" title="清理工作目录" note="仅在已合并或无未推送重要改动时使用；丢弃本地改动会强制删除该会话的工作目录。" test="cleanup-dialog" close-test="cleanup-cancel" @close="closeCleanup">
      <template #actions>
        <button type="button" class="btn btn-sm" data-test="cleanup-clean-btn" @click.stop="confirmCleanup(false)">保留并仅清理干净目录</button>
        <button type="button" class="btn btn-primary btn-sm" data-test="cleanup-force-btn" @click.stop="confirmCleanup(true)">丢弃本地改动并强制清理</button>
      </template>
    </AppDialog>
    <AppDialog :open="handoffOpen" title="换项目 / 换节点新建会话" note="将携带旧会话摘要与最近几轮新建会话，并标明『续自 #N』；旧节点未提交改动不会自动带过去。" test="handoff-dialog" close-test="handoff-cancel" @close="closeHandoff">
      <div class="field">
        <label>目标项目</label>
        <select v-model="handoffProjectId" data-test="handoff-project-select" @change="syncHandoffEnvironment">
          <option value="">无项目</option>
          <option v-for="project in projects" :key="project.id" :value="project.id">{{ project.name }}</option>
        </select>
      </div>
      <div class="field">
        <label>目标环境</label>
        <select v-model="handoffEnvironment" data-test="handoff-env-select" @change="syncHandoffNodes">
          <option v-for="env in handoffEnvironmentOptions" :key="env" :value="env">{{ env }}</option>
        </select>
      </div>
      <div class="field">
        <label>目标节点</label>
        <select v-model="handoffNode" data-test="handoff-node-select">
          <option v-for="node in handoffNodeOptions" :key="node.name" :value="node.name">{{ node.name }}</option>
        </select>
      </div>
      <p v-if="handoffNodeOptions.length === 0" class="hint" data-test="handoff-no-node">该环境没有在线节点，无法创建交接会话。</p>
      <div class="field">
        <label>补充说明</label>
        <textarea v-model="handoffMessage" data-test="handoff-message" rows="3" placeholder="告诉新会话接下来要做什么（可选）"></textarea>
      </div>
      <template #actions>
        <button type="button" class="btn btn-primary btn-sm" data-test="handoff-submit" :disabled="!handoffNode" @click.stop="submitHandoff">创建交接会话</button>
      </template>
    </AppDialog>
    <AppDialog :open="switchModelOpen" title="切换模型" note="当前状态非在跑时可用；优先 ACP 热切换并保留上下文，不支持时重启进程恢复原 agent 会话。" test="switch-model-dialog" close-test="switch-model-cancel" @close="closeSwitchModel">
      <div class="field">
        <label>模型提供商</label>
        <select v-model="switchModelProvider" data-test="switch-model-provider" @change="syncSwitchModelChoice">
          <option v-for="provider in providers" :key="provider.name" :value="provider.name">{{ provider.name }}</option>
        </select>
      </div>
      <div class="field">
        <label>模型</label>
        <select v-if="switchModelChoices.length" v-model="switchModelValue" data-test="switch-model-select">
          <option v-for="model in switchModelChoices" :key="model" :value="model">{{ model }}</option>
        </select>
        <input v-else v-model="switchModelValue" data-test="switch-model-input" placeholder="输入模型名" />
      </div>
      <template #actions>
        <button type="button" class="btn btn-primary btn-sm" data-test="switch-model-submit" :disabled="!switchModelValue.trim()" @click.stop="submitSwitchModel">切换模型</button>
      </template>
    </AppDialog>
    <AppDialog :open="switchAgentOpen" title="切换 agent" note="将在同一节点与固定工作目录启动新 agent，并以摘要与最近几轮上下文续接；旧 agent 进程会结束。" test="switch-agent-dialog" close-test="switch-agent-cancel" @close="closeSwitchAgent">
      <div class="field">
        <label>目标 agent</label>
        <select v-model="switchAgentValue" data-test="switch-agent-select">
          <option v-for="agent in switchAgentOptions" :key="agent" :value="agent">{{ agent }}</option>
        </select>
      </div>
      <p v-if="switchAgentOptions.length === 0" class="hint" data-test="switch-agent-no-agent">该节点没有可用 agent。</p>
      <div class="field">
        <label>补充说明</label>
        <textarea v-model="switchAgentMessage" data-test="switch-agent-message" rows="3" placeholder="告诉新 agent 接下来要做什么（可选）"></textarea>
      </div>
      <template #actions>
        <button type="button" class="btn btn-primary btn-sm" data-test="switch-agent-submit" :disabled="!switchAgentValue" @click.stop="submitSwitchAgent">切换 agent</button>
      </template>
    </AppDialog>
  </div>
</template>
