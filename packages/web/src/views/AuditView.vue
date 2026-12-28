<script setup lang="ts">
import { injectApp } from '../app-context'

const { formatTimestamp, runtimeAudit } = injectApp()
</script>

<template>
  <div class="view-inner" data-test="view-audit">
    <div class="page-head"><h1>审计日志</h1><span class="sub">跨节点 / 资源 / 权限的统一操作留痕；不记凭据明文</span></div>
    <div class="pad">
      <table class="tbl"><thead><tr><th>时间</th><th>对象</th><th>动作</th><th>详情</th><th>来源</th><th>结果</th></tr></thead><tbody><tr v-for="row in runtimeAudit" :key="row.id"><td>{{ formatTimestamp(row.at) }}</td><td>{{ row.object }}</td><td>{{ row.action }}</td><td>{{ row.detail || '—' }}</td><td>{{ row.source }}</td><td>{{ row.result }}</td></tr><tr v-if="runtimeAudit.length === 0"><td colspan="6">暂无审计记录</td></tr></tbody></table>
    </div>
  </div>
</template>
