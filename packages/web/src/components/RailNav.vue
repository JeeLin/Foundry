<script setup lang="ts">
import { injectApp } from '../app-context'
import type { ViewName } from '../model'

const { view, show, sessionDotClass, sessions, activeSession, openSession, inboxCount, tags, environments, runtimeNodes, providers, skills, commandOpen, commandText, openCommand } = injectApp()

const objects: { scene: ViewName; ico: string; label: string }[] = [
  { scene: 'tags', ico: '#', label: '标签' },
  { scene: 'environments', ico: 'E', label: '环境' },
  { scene: 'nodes', ico: 'N', label: '节点' },
  { scene: 'providers', ico: 'M', label: '模型提供商' },
  { scene: 'skills', ico: 'S', label: '技能' },
  { scene: 'resources', ico: 'R', label: '资源 / MCP' },
]

function objectCount(scene: ViewName): string {
  if (scene === 'tags') return String(tags.value.length)
  if (scene === 'environments') return String(environments.value.length)
  if (scene === 'nodes') return String(runtimeNodes.value.length)
  if (scene === 'providers') return String(providers.value.length)
  if (scene === 'skills') return String(skills.value.length)
  return ''
}
</script>

<template>
  <aside class="rail">
    <button type="button" class="brand" @click="show('chat')"><span class="mark">F</span>FOUNDRY</button>
    <button type="button" class="rail-search" data-test="open-command-rail" @click="openCommand()"><span class="ico">⌕</span><span>搜索会话 / 标签 / 节点</span><kbd>⌘K</kbd></button>
    <div v-if="commandOpen" class="rail-search-pop" data-test="rail-search-pop">
      <input v-model="commandText" placeholder="筛选页面或会话…" data-test="rail-search-input" />
    </div>
    <nav aria-label="主导航" class="rail-nav">
      <button type="button" class="nav-item" :class="{ 'is-active': view === 'chat' }" data-scene="chat" data-test="rail-new-chat" @click="show('chat')"><span class="ico">＋</span><span class="t">新对话</span></button>
      <button type="button" class="nav-item" :class="{ 'is-active': view === 'inbox' }" data-scene="inbox" data-test="rail-inbox" @click="show('inbox')"><span class="ico">!</span><span class="t">收件箱</span><span v-if="inboxCount" id="inbox-count" class="badge" data-test="inbox-count">{{ inboxCount }}</span></button>
      <div class="nav-subtitle">会话</div>
      <div class="sess-list" data-test="rail-session-list">
        <div v-for="session in sessions" :key="session.id" class="sess-item" :class="{ on: activeSession?.id === session.id && view === 'conversation' }" :data-test="`rail-session-${session.id}`" @click="openSession(session)">
          <span class="dot" :class="sessionDotClass(session.status)"></span><span class="t">{{ session.title }}</span>
        </div>
        <p v-if="!sessions.length" class="hint rail-empty">暂无会话</p>
      </div>
      <div class="nav-subtitle">对象</div>
      <button v-for="item in objects" :key="item.scene" type="button" class="nav-item" :class="{ 'is-active': view === item.scene }" :data-scene="item.scene" :data-test="`rail-${item.scene}`" @click="show(item.scene)"><span class="ico">{{ item.ico }}</span><span class="t">{{ item.label }}</span><span v-if="objectCount(item.scene)" class="badge">{{ objectCount(item.scene) }}</span></button>
    </nav>
    <div class="rail-foot">
      <button type="button" class="nav-item" :class="{ 'is-active': view === 'audit' }" data-test="rail-audit" @click="show('audit')"><span class="ico">≡</span><span class="t">审计日志</span></button>
      <button type="button" class="nav-item" :class="{ 'is-active': view === 'settings' }" data-scene="settings" data-test="rail-settings" @click="show('settings')"><span class="ico">G</span><span class="t">设置</span></button>
    </div>
  </aside>
</template>
