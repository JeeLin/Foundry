<script setup lang="ts">
import { injectApp } from '../app-context'

const { inboxPending, inboxReview, inboxFailed, inboxProjectFilter, projects, projectNameOf, openSession, formatTimestamp, markAllRead } = injectApp()

function cardMeta(session: { environment: string; project_id: string; updated_at: number }): string {
  return `${session.environment} · ${formatTimestamp(session.updated_at)} · ${projectNameOf(session.project_id)}`
}
</script>

<template>
  <div class="view-inner" data-test="view-inbox">
    <div class="page-head"><h1>收件箱</h1><span class="sub">只有需要你处理的会话会出现在这里</span><span class="sp"></span><select v-model="inboxProjectFilter" class="inline-input narrow" data-test="inbox-project-filter"><option value="all">全部项目</option><option value="none">无项目</option><option v-for="project in projects.filter((p) => !p.archived)" :key="project.id" :value="project.id">{{ project.name }}</option></select><button type="button" class="btn btn-sm" data-test="inbox-read-all" title="仅清除通知未读标记，不改变会话状态" @click="markAllRead">全部标为已读</button></div>
    <div class="pad">
      <div class="panel">
        <div class="panel-head"><h2>等你决定</h2><span class="sp"></span><span class="chip warn">{{ inboxPending.length }}</span></div>
        <div v-if="inboxPending.length" class="grid2">
          <div v-for="session in inboxPending" :key="session.id" class="card warn" data-test="inbox-pending" @click="openSession(session)"><div class="t">{{ session.title }}</div><div class="m">{{ cardMeta(session) }}</div></div>
        </div>
        <p v-else class="hint">没有等你决定的会话</p>
      </div>
      <div class="panel">
        <div class="panel-head"><h2>待验收</h2><span class="sp"></span><span class="chip warn">{{ inboxReview.length }}</span></div>
        <div v-if="inboxReview.length" class="grid2">
          <div v-for="session in inboxReview" :key="session.id" class="card warn" data-test="inbox-review" @click="openSession(session)"><div class="t">{{ session.title }}</div><div class="m">{{ cardMeta(session) }}</div></div>
        </div>
        <p v-else class="hint">没有待验收的会话</p>
      </div>
      <div class="panel">
        <div class="panel-head"><h2>失败</h2><span class="sp"></span><span class="chip bad">{{ inboxFailed.length }}</span></div>
        <div v-if="inboxFailed.length" class="grid2">
          <div v-for="session in inboxFailed" :key="session.id" class="card fail" data-test="inbox-failed" @click="openSession(session)"><div class="t">{{ session.title }}</div><div class="m">{{ cardMeta(session) }}</div></div>
        </div>
        <p v-else class="hint">没有失败的会话</p>
      </div>
    </div>
  </div>
</template>
