<script setup lang="ts">
import { injectApp } from '../app-context'

const { sessions, openSession, formatTimestamp, sessionDotClass, show } = injectApp()
</script>

<template>
  <div class="view-inner" data-test="view-sessions">
    <div class="page-head"><h1>会话列表</h1><span class="sub">按最近更新排序；点击打开会话详情</span><span class="sp"></span><button type="button" class="btn btn-sm" data-test="sessions-new" @click="show('chat')">新对话</button></div>
    <div class="pad">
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
