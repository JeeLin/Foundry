<script setup lang="ts">
import { injectApp } from '../app-context'

const { view, show, sessionDotClass, sessions, activeSession, openSession, inboxCount, environments, openResourceFromRail } = injectApp()

</script>

<template>
  <aside class="rail">
    <button type="button" class="brand" @click="show('chat')"><span class="mark">F</span>FOUNDRY</button>
    <nav aria-label="主导航" class="rail-nav">
      <div class="nav-subtitle">会话</div>
      <div class="sess-list" data-test="rail-session-list">
        <div v-for="session in sessions" :key="session.id" class="sess-item" :class="{ on: activeSession?.id === session.id && view === 'conversation' }" :data-test="`rail-session-${session.id}`" @click="openSession(session)">
          <span class="dot" :class="sessionDotClass(session.status)"></span><span class="t">{{ session.title }}</span>
        </div>
        <p v-if="!sessions.length" class="hint rail-empty">暂无会话</p>
      </div>
      <div class="nav-subtitle">资源</div>
      <div class="rail-res-list" data-test="rail-resources-list">
        <template v-for="env in environments" :key="env.name">
          <template v-if="env.resources.length">
            <div class="rail-res-env">{{ env.name }}</div>
            <button v-for="res in env.resources" :key="`${env.name}-${res.id}`" type="button" class="sess-item rail-res-item" :data-test="`rail-resource-${res.id}`" @click="openResourceFromRail(env.name, res)">
              <span class="ico-mini">{{ res.fd_kind === 'SSH' ? 'S' : res.mcp ? 'M' : 'R' }}</span><span class="t">{{ res.name }}</span><span class="badge">{{ res.fd_kind }}</span>
            </button>
          </template>
        </template>
        <p v-if="!environments.some((env) => env.resources.length)" class="hint rail-empty">暂无资源</p>
      </div>
    </nav>
    <div class="rail-foot">
      <button type="button" class="nav-item" :class="{ 'is-active': view === 'chat' }" data-scene="chat" data-test="rail-new-chat" @click="show('chat')"><span class="ico">＋</span><span class="t">新对话</span></button>
      <button type="button" class="nav-item" :class="{ 'is-active': view === 'inbox' }" data-scene="inbox" data-test="rail-inbox" @click="show('inbox')"><span class="ico">!</span><span class="t">收件箱</span><span v-if="inboxCount" id="inbox-count" class="badge" data-test="inbox-count">{{ inboxCount }}</span></button>
    </div>
  </aside>
</template>
