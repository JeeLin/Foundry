<script setup lang="ts">
import { injectApp } from '../app-context'

const { sessions, importableSessions, openSession, importDiscoveredSession, formatTimestamp, sessionDotClass, show } = injectApp()
</script>

<template>
  <div class="view-inner" data-test="view-sessions">
    <div class="page-head"><h1>会话列表</h1><span class="sub">按最近更新排序；点击打开会话详情</span><span class="sp"></span><button type="button" class="btn btn-sm" data-test="sessions-new" @click="show('chat')">新对话</button></div>
    <div class="pad">
      <div v-if="importableSessions.length" class="panel" data-test="importable-panel">
        <div class="panel-head"><h2>节点发现的会话</h2><span class="sub">来自 session/list，导入后按需恢复，不回放历史</span></div>
        <table class="tbl">
          <thead><tr><th>会话</th><th>Agent</th><th>环境</th><th>节点</th><th>更新</th><th></th></tr></thead><tbody>
            <tr v-for="item in importableSessions" :key="`${item.node}:${item.id}`" :data-test="`importable-row-${item.id}`"><td>{{ item.title }}</td><td>{{ item.agent }}</td><td>{{ item.environment }}</td><td>{{ item.node }}</td><td>{{ formatTimestamp(item.updated_at) }}</td><td><button type="button" class="btn btn-sm" :data-test="`import-session-${item.id}`" @click="importDiscoveredSession(item)">导入</button></td></tr>
          </tbody>
        </table>
      </div>
      <div class="panel">
        <table class="tbl">
          <thead><tr><th>状态</th><th>会话</th><th>环境</th><th>Agent / 模型</th><th>节点</th><th>更新</th></tr></thead><tbody>
            <tr v-for="s in sessions" :key="s.id" :data-test="`session-row-${s.id}`" @click="openSession(s)"><td><span class="dot" :class="sessionDotClass(s.status)"></span>{{ s.status }}</td><td>{{ s.title }}</td><td>{{ s.environment }}</td><td>{{ s.agent }} · {{ s.model }}</td><td>{{ s.node }}</td><td>{{ formatTimestamp(s.updated_at) }}</td></tr>
            <tr v-if="!sessions.length"><td colspan="6">暂无会话</td></tr>
          </tbody>
        </table>
      </div>
    </div>
  </div>
</template>
