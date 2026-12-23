<script setup lang="ts">
import { injectApp } from '../app-context'

const { sessions, formatTimestamp, openForm, openSession, openSessionMenu } = injectApp()
</script>

<template>
  <div class="page-head" data-test="view-sessions"><h2>会话列表</h2><span>最近会话入口；点击会话在工作区当前 pane 打开；支持新分栏打开</span><span class="sp"></span><button data-test="new-session" @click="openForm('session')">＋ 新 Agent 会话</button></div>
  <div class="panel">
    <h3>最近会话</h3>
    <table class="tbl">
      <thead><tr><th>会话</th><th>上下文</th><th>Agent</th><th>更新</th><th>操作</th></tr></thead>
      <tbody>
        <tr v-for="(session, index) in sessions" :key="session.id">
          <td>{{ session.title }}</td><td>{{ session.context }}</td><td>{{ session.agent }}</td><td>{{ session.updatedAt ? formatTimestamp(session.updatedAt) : '—' }}</td>
          <td><button data-test="session-continue" @click="openSession(session)">继续</button><button data-test="session-new-pane" @click="openSession(session, true)">新分栏打开</button><button data-test="session-row-menu" @click="openSessionMenu(session, index)">⋯</button></td>
        </tr>
        <tr v-if="sessions.length === 0"><td colspan="5">暂无会话；节点接入后 ACP 会话会出现在这里</td></tr>
      </tbody>
    </table>
  </div>
</template>
