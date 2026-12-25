<script setup lang="ts">
import { nextTick, ref, watch } from 'vue'
import { injectApp } from '../app-context'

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
  sendFollowUpFor,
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
} = injectApp()

const streamEls = ref<Record<number, HTMLElement | null>>({})

function setStreamEl(paneId: number, el: unknown): void {
  if (el instanceof HTMLElement) streamEls.value[paneId] = el
}

function scrollPane(paneId: number): void {
  const el = streamEls.value[paneId]
  if (el) el.scrollTop = el.scrollHeight
}

watch(() => panes.value.map((pane) => {
  const tab = sessionTab(pane)
  return tab ? eventsFor(tab.sessionId).length : 0
}), async () => {
  await nextTick()
  for (const pane of panes.value) scrollPane(pane.id)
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
                <span class="sp"></span>
                <span class="chip" :class="{ warn: sessionForPane(pane)?.bypass }" data-test="perm-chip">{{ sessionForPane(pane)?.bypass ? '权限：自动放行' : '权限：需要批准' }}</span>
                <button type="button" class="switch" :class="{ on: sessionForPane(pane)?.bypass }" data-test="bypass-toggle" title="打开后 Hub 自动回复允许并记审计" @click.stop="toggleBypassFor(pane.id)"><span class="knob"></span>bypass</button>
              </div>
              <div v-if="stepsFor(tabSessionId(pane)).length > 0" class="steps" :class="{ closed: sessionViews[tabSessionId(pane)]?.stepsClosed }" data-test="steps">
                <div class="steps-head" data-test="steps-toggle" @click.stop="toggleStepsFor(tabSessionId(pane))">
                  <span class="dot" :class="stepsDoneFor(tabSessionId(pane)) === stepsFor(tabSessionId(pane)).length ? 'dot-on' : 'dot-run'"></span><b>步骤清单</b><span class="mono steps-count">{{ stepsDoneFor(tabSessionId(pane)) }} / {{ stepsFor(tabSessionId(pane)).length }} 步</span><span class="sp"></span><span class="hint">agent 自行维护 · 点开</span>
                </div>
                <div class="steps-list">
                  <div v-for="step in stepsFor(tabSessionId(pane))" :key="step.seq" class="step" data-test="step-item"><span class="st" :class="stepClass(step.status)">{{ step.status }}<template v-if="step.attempt > 1"> ×{{ step.attempt }}</template></span><span class="t">{{ step.title }}</span><span class="tm">{{ step.started_at ? formatClock(step.started_at) : '—' }} – {{ step.finished_at ? formatClock(step.finished_at) : '—' }}</span></div>
                </div>
              </div>
              <div :ref="(el) => setStreamEl(pane.id, el)" class="events" data-test="events">
                <div v-for="event in eventsFor(tabSessionId(pane))" :key="event.id" class="ev" :class="event.kind" data-test="event-item">
                  <span class="who">{{ event.kind }}</span>
                  <div class="body">
                    <div v-if="event.kind === 'tool'" class="toolcard" :class="{ open: toolOpenFor(tabSessionId(pane), event.id) }" data-test="toolcard">
                      <div class="th" @click.stop="toggleToolFor(tabSessionId(pane), event.id)">{{ event.tool_name || 'tool' }}<template v-if="event.tool_detail"> · {{ event.tool_detail }}</template><span class="th-toggle">{{ toolOpenFor(tabSessionId(pane), event.id) ? '收起 ▴' : '展开 ▾' }}</span></div>
                      <div class="tb">{{ toolLines(event) }}</div>
                    </div>
                    <template v-else>{{ event.body }}</template>
                    <div v-if="event.kind !== 'tool' && diffLines(event).length" class="diff">
                      <div v-for="(line, index) in diffLines(event)" :key="index" :class="line.cls">{{ line.text }}</div>
                    </div>
                    <div v-if="event.kind === 'user'" class="sub">{{ sessionForPane(pane)?.project_id ? '项目会话' : '无项目' }} · 环境 {{ sessionForPane(pane)?.environment }} · 节点 {{ sessionForPane(pane)?.node }}</div>
                  </div>
                </div>
                <p v-if="eventsFor(tabSessionId(pane)).length === 0" class="hint" data-test="events-empty">还没有事件；Agent 的回复与工具调用会出现在这里。</p>
              </div>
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
              <div class="compose-foot">
                <textarea :value="sessionViews[tabSessionId(pane)]?.draft ?? ''" placeholder="继续输入… Enter 发送 · Shift+Enter 换行" data-test="draft-input" @input="onDraftInput(pane.id, $event)" @keydown="onDraftKeyFor(pane.id, $event)"></textarea>
                <div class="sel-row">
                  <span class="chip">@ 引用资源</span><span class="chip">/ 命令</span><span class="sp"></span>
                  <span class="hint">换标签或换节点 → 新会话，带上旧记录</span>
                </div>
                <div class="sel-row">
                  <span class="sp"></span>
                  <button type="button" class="btn btn-primary btn-sm" data-test="send-draft" @click.stop="sendFollowUpFor(pane.id)">发送</button>
                </div>
              </div>
            </div>
          </div>
          <div v-else class="pane-empty" data-test="session-loading"><p>正在打开会话…</p></div>
        </template>
        <template v-else-if="resourceTab(pane)">
          <div v-if="tabSession(pane)" class="dock-body" data-test="dock">
            <div class="dock-tabs">
              <button type="button" class="dock-tab" :class="{ on: resourceTab(pane)?.tabKind === 'sql' }" data-test="dock-tab-sql" @click.stop="openPaneResource(pane.id, 'sql')"><span class="dot dot-on"></span>sql: {{ resourceTab(pane)?.resource?.name || tabSession(pane)?.environment }} ×</button>
              <button type="button" class="dock-tab" :class="{ on: resourceTab(pane)?.tabKind === 'term' }" data-test="dock-tab-term" @click.stop="openPaneResource(pane.id, 'term')"><span class="dot dot-on"></span>ssh: {{ tabSession(pane)?.node }} ×</button>
              <span class="sp"></span>
              <button type="button" class="btn btn-ghost btn-sm" data-test="dock-close" title="收起" @click.stop="panes.length > 1 ? closePane(pane.id) : closeActiveTab(pane.id)">✕</button>
            </div>
            <div v-if="resourceTab(pane)?.resource" class="dock-head">
              {{ resourceTab(pane)?.resource?.name }}<span class="chip bad">{{ resourceTab(pane)?.resource?.mode }}</span><span class="chip">仅你可见</span>
              <span v-if="resourceTab(pane)?.resource?.mcp" class="chip" :class="{ bad: !tabResourceGranted(pane) }" data-test="dock-grant-chip">MCP：{{ resourceTab(pane)?.resource?.mode }} · {{ tabResourceGranted(pane) ? '已授权本会话' : '未授权' }}</span>
              <button v-if="resourceTab(pane)?.resource?.mcp && !tabResourceGranted(pane)" type="button" class="btn btn-sm" data-test="dock-grant" @click.stop="grantDockResourceFor(pane.id)">授权本会话</button>
            </div>
            <div v-if="resourceTab(pane)?.tabKind === 'sql'">
              <div class="sql-editor">SELECT id, user_id, created_at FROM orders WHERE user_id = 1041 ORDER BY created_at DESC LIMIT 20;</div>
              <p class="hint hint-block">只读模式：执行层拒绝写 SQL 与多语句；敏感资源仍需会话授权。</p>
            </div>
            <div v-else>
              <div class="term">{{ tabSession(pane)?.node }} · 会话 {{ tabSession(pane)?.id }}</div>
            </div>
          </div>
          <div v-else class="pane-empty" data-test="session-loading"><p>正在打开会话…</p></div>
        </template>
        <div v-else class="pane-empty" data-test="pane-empty">
          <p>还没有打开的会话</p>
          <button type="button" class="btn btn-sm" @click.stop="show('chat')">新建 Agent 会话</button>
        </div>
      </article>
    </div>
  </div>
</template>
