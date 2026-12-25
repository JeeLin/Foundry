<script setup lang="ts">
import { injectApp } from '../app-context'

const { inboxPending, inboxFailed, inboxDone, openSession, formatTimestamp, markAllRead } = injectApp()

function cardMeta(session: { environment: string; project_id: string; updated_at: number }): string {
  return `${session.environment} · ${formatTimestamp(session.updated_at)} · ${session.project_id ? '项目会话' : '无项目'}`
}
</script>

<template>
  <div class="view-inner" data-test="view-inbox">
    <div class="page-head"><h1>收件箱</h1><span class="sub">只有需要你处理的会话会出现在这里</span><span class="sp"></span><button type="button" class="btn btn-sm" data-test="inbox-read-all" @click="markAllRead">全部标为已读</button></div>
    <div class="pad">
      <div class="panel">
        <div class="panel-head"><h2>等你决定</h2><span class="sp"></span><span class="chip warn">{{ inboxPending.length }}</span></div>
        <div v-if="inboxPending.length" class="grid2">
          <div v-for="session in inboxPending" :key="session.id" class="card warn" data-test="inbox-pending" @click="openSession(session)"><div class="t">{{ session.title }}</div><div class="m">{{ cardMeta(session) }}</div></div>
        </div>
        <p v-else class="hint">没有等你决定的会话</p>
      </div>
      <div class="panel">
        <div class="panel-head"><h2>失败</h2><span class="sp"></span><span class="chip bad">{{ inboxFailed.length }}</span></div>
        <div v-if="inboxFailed.length" class="grid2">
          <div v-for="session in inboxFailed" :key="session.id" class="card fail" data-test="inbox-failed" @click="openSession(session)"><div class="t">{{ session.title }}</div><div class="m">{{ cardMeta(session) }}</div></div>
        </div>
        <p v-else class="hint">没有失败的会话</p>
      </div>
      <div class="panel">
        <div class="panel-head"><h2>已完成</h2><span class="sp"></span><span class="chip">今天 {{ inboxDone.length }}</span></div>
        <div v-if="inboxDone.length" class="grid2">
          <div v-for="session in inboxDone" :key="session.id" class="card done" data-test="inbox-done" @click="openSession(session)"><div class="t">{{ session.title }}</div><div class="m">{{ cardMeta(session) }}</div></div>
        </div>
        <p v-else class="hint">还没有已完成的会话</p>
      </div>
    </div>
  </div>
</template>
