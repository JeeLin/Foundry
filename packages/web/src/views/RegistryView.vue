<script setup lang="ts">
import { injectApp } from '../app-context'

const { runtimeRegistry, show, openForm, scanRegistry } = injectApp()
</script>

<template>
  <div class="page-head"><h2>Agent 注册表</h2><span>Agent Client Protocol Registry · 通用 ACP 客户端</span><span class="sp"></span><button @click="show('environments')">返回环境</button><button data-test="registry-scan" @click="scanRegistry">重新扫描</button><button data-test="registry-bin-open" @click="openForm('bin')">＋ 手填 bin</button></div>
  <div class="panel"><h3>Registry 元数据</h3><p>Foundry 只消费 id / name / version / license / icon / distribution / authMethods 等通用元数据；实际可用性由 node 启动后的 ACP initialize 握手决定。</p><table class="tbl"><thead><tr><th>Agent</th><th>版本</th><th>许可</th><th>分发</th><th>ACP 状态</th></tr></thead><tbody><tr v-for="row in runtimeRegistry" :key="row.id"><td>{{ row.name }}</td><td>{{ row.version }}</td><td data-test="registry-license">{{ row.license || '未知' }}</td><td data-test="registry-distribution">{{ row.distribution || '未知' }}</td><td>由节点握手决定</td></tr><tr v-if="runtimeRegistry.length === 0"><td colspan="5">暂无 Registry 元数据</td></tr></tbody></table></div>
</template>
