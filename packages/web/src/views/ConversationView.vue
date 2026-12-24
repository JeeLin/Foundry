<script setup lang="ts">
import { nextTick, ref, watch } from 'vue'
import { injectApp } from '../app-context'

const {
  activeSession,
  events,
  steps,
  stepsDone,
  stepsClosed,
  sessionMeta,
  permVisible,
  permNote,
  permRequest,
  draft,
  dockOpen,
  dockTab,
  toolOpen,
  toolLines,
  diffLines,
  toggleBypass,
  decidePermission,
  openDock,
  onDraftKey,
  sendFollowUp,
} = injectApp()

const streamEl = ref<HTMLElement | null>(null)

watch(() => events.value.length, async () => {
  await nextTick()
  if (streamEl.value) streamEl.value.scrollTop = streamEl.value.scrollHeight
})
</script>

<template>
  <div class="view-inner" data-test="view-conversation">
    <div v-if="activeSession" class="conv-body">
      <div class="conv-main">
        <div class="conv-head">
          <span class="title">{{ activeSession.title }}</span>
          <span class="meta">{{ sessionMeta }}</span>
          <span class="sp"></span>
          <span class="chip" :class="{ warn: activeSession.bypass }" data-test="perm-chip">{{ activeSession.bypass ? '权限：自动放行' : '权限：需要批准' }}</span>
          <button type="button" class="switch" :class="{ on: activeSession.bypass }" data-test="bypass-toggle" title="打开后 Hub 自动回复允许并记审计" @click="toggleBypass"><span class="knob"></span>bypass</button>
        </div>
        <div v-if="steps.length > 0" class="steps" :class="{ closed: stepsClosed }" data-test="steps">
          <div class="steps-head" data-test="steps-toggle" @click="stepsClosed = !stepsClosed">
            <span class="dot" :class="stepsDone === steps.length ? 'dot-on' : 'dot-run'"></span><b>步骤清单</b><span class="mono steps-count">{{ stepsDone }} / {{ steps.length }} 步</span><span class="sp"></span><span class="hint">agent 自行维护 · 点开</span>
          </div>
          <div class="steps-list">
            <div v-for="step in steps" :key="step.id" class="step" data-test="step-item"><span class="st" :class="step.cls">{{ step.state }}</span><span class="t">{{ step.title }}</span><span class="tm">{{ step.time }}</span></div>
          </div>
        </div>
        <div ref="streamEl" class="events" data-test="events">
          <div v-for="event in events" :key="event.id" class="ev" :class="event.kind" data-test="event-item">
            <span class="who">{{ event.kind }}</span>
            <div class="body">
              <div v-if="event.kind === 'tool'" class="toolcard" :class="{ open: toolOpen[event.id] }" data-test="toolcard">
                <div class="th" @click="toolOpen[event.id] = !toolOpen[event.id]">{{ event.tool_name || 'tool' }}<template v-if="event.tool_detail"> · {{ event.tool_detail }}</template><span class="th-toggle">{{ toolOpen[event.id] ? '收起 ▴' : '展开 ▾' }}</span></div>
                <div class="tb">{{ toolLines(event) }}</div>
              </div>
              <template v-else>{{ event.body }}</template>
              <div v-if="event.kind !== 'tool' && diffLines(event).length" class="diff">
                <div v-for="(line, index) in diffLines(event)" :key="index" :class="line.cls">{{ line.text }}</div>
              </div>
              <div v-if="event.kind === 'user'" class="sub">{{ activeSession.tag ? `标签 #${activeSession.tag}` : '无标签' }} · 环境 {{ activeSession.environment }} · 节点 {{ activeSession.node }}</div>
            </div>
          </div>
          <p v-if="events.length === 0" class="hint" data-test="events-empty">还没有事件；Agent 的回复与工具调用会出现在这里。</p>
        </div>
        <div v-if="permVisible" class="perm" :class="{ bypassed: activeSession.bypass || permNote !== '' }" data-test="perm-card">
          <div class="ph"><span class="dot dot-warn"></span><b>权限请求</b><span class="sp"></span><span class="hint">来自 {{ activeSession.agent }} · {{ activeSession.node }}</span></div>
          <div class="pm">{{ permRequest ? permRequest.title : activeSession.message }}</div>
          <div class="pa">
            <button type="button" class="btn btn-primary btn-sm" data-test="perm-approve" @click="decidePermission('once')">批准这次</button>
            <button type="button" class="btn btn-sm" data-test="perm-session" @click="decidePermission('session')">本会话都允许此类</button>
            <button type="button" class="btn btn-sm" data-test="perm-reject" @click="decidePermission('reject')">拒绝</button>
            <button type="button" class="btn btn-ghost btn-sm" data-test="perm-open-res" @click="openDock('sql')">查看资源</button>
          </div>
          <div class="auto">{{ permNote || '已开启 bypass：Hub 自动回复允许，事件流记「自动放行」，审计照写。' }}</div>
        </div>
        <div class="compose-foot">
          <textarea v-model="draft" placeholder="继续输入… Enter 发送 · Shift+Enter 换行" data-test="draft-input" @keydown="onDraftKey"></textarea>
          <div class="sel-row">
            <span class="chip">@ 引用资源</span><span class="chip">/ 命令</span><span class="sp"></span>
            <span class="hint">换标签或换节点 → 新会话，带上旧记录</span>
          </div>
          <div class="sel-row">
            <button type="button" class="btn btn-sm" data-test="open-dock" @click="openDock('sql')">打开资源面板</button><span class="sp"></span>
            <button type="button" class="btn btn-primary btn-sm" data-test="send-draft" @click="sendFollowUp">发送</button>
          </div>
        </div>
      </div>
      <aside v-if="dockOpen" class="dock" data-test="dock">
        <div class="dock-tabs">
          <button type="button" class="dock-tab" :class="{ on: dockTab === 'sql' }" data-test="dock-tab-sql" @click="dockTab = 'sql'"><span class="dot dot-on"></span>sql</button>
          <button type="button" class="dock-tab" :class="{ on: dockTab === 'term' }" data-test="dock-tab-term" @click="dockTab = 'term'"><span class="dot dot-on"></span>ssh</button>
          <span class="sp"></span>
          <button type="button" class="btn btn-ghost btn-sm" data-test="dock-close" title="收起" @click="dockOpen = false">✕</button>
        </div>
        <div class="dock-body">
          <div v-if="dockTab === 'sql'">
            <div class="dock-head">{{ activeSession.environment }} 资源<span class="chip">仅你可见</span></div>
            <div class="sql-editor">SELECT 1;</div>
            <p class="hint hint-block">只读模式：执行层拒绝写 SQL 与多语句；敏感资源仍需会话授权。</p>
          </div>
          <div v-else>
            <div class="dock-head">{{ activeSession.node }} <span class="chip">仅你可见</span></div>
            <div class="term">{{ activeSession.node }} · 会话 {{ activeSession.id }}</div>
          </div>
        </div>
      </aside>
    </div>
  </div>
</template>
