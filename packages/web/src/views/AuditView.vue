<script setup lang="ts">
import { injectApp } from '../app-context'

const { formatTimestamp, runtimeAudit } = injectApp()
</script>

<template>
  <div class="page-head"><h2>审计日志</h2><span>跨项目 / 节点 / 资源的统一操作留痕</span></div>
  <table class="tbl"><thead><tr><th>时间</th><th>对象</th><th>动作</th><th>来源</th><th>结果</th></tr></thead><tbody><tr v-for="row in runtimeAudit" :key="row.id"><td>{{ formatTimestamp(row.at) }}</td><td>{{ row.object }}</td><td>{{ row.action }}</td><td>{{ row.source }}</td><td>{{ row.result }}</td></tr><tr v-if="runtimeAudit.length === 0"><td colspan="5">暂无审计记录</td></tr></tbody></table>
</template>
