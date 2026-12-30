<script setup lang="ts">
import { ref } from 'vue'
import { injectApp } from '../app-context'
import AppDialog from '../components/AppDialog.vue'
import { PROBE_FAILED, PROBE_NOT_FOUND, PROBE_READY } from '../model'

const { runtimeNodes, runtimeRegistry, scanRegistry, refreshRegistryAction, addBin, show } = injectApp()
const binText = ref('')
const binOpen = ref(false)

function readyAgents(node: (typeof runtimeNodes.value)[number]): string[] {
  return node.agents.filter((agent) => agent.status === PROBE_READY).map((agent) => agent.name)
}

function probeSummary(status: string, count: number): string {
  if (status === PROBE_NOT_FOUND) return `${count} 个 agent 没找到可执行文件（npx / uvx 条目需节点装有对应命令；普通 CLI 需 ACP 包装器或手动填 bin）`
  if (status === PROBE_FAILED) return `${count} 个 agent 起不来（initialize 握手失败）`
  return `${count} 个 agent ${status}`
}

function unavailableSummary(node: (typeof runtimeNodes.value)[number]): string {
  const counts = new Map<string, number>()
  for (const agent of node.agents) {
    if (agent.status === PROBE_READY) continue
    counts.set(agent.status, (counts.get(agent.status) ?? 0) + 1)
  }
  return [...counts.entries()].map(([status, count]) => probeSummary(status, count)).join(' · ')
}

function machineSummary(node: (typeof runtimeNodes.value)[number]): string {
  const system = [node.os, node.arch].filter(Boolean).join('/')
  return [node.hostname, system, node.version ? `fdnode ${node.version}` : ''].filter(Boolean).join(' · ') || '—'
}

function addBinNow() {
  void addBin(binText.value).then(() => {
    binText.value = ''
    binOpen.value = false
  })
}
</script>

<template>
  <div class="view-inner" data-test="view-nodes">
    <div class="page-head"><h1>节点</h1><span class="sub">接入只绑一个环境；节点自己报能跑的 agent 和机器标签</span><span class="sp"></span><button type="button" class="btn btn-sm" data-test="registry-refresh" @click="refreshRegistryAction">刷新 Registry</button><button type="button" class="btn btn-sm" data-test="nodes-scan" @click="scanRegistry">重新扫描</button><button type="button" class="btn btn-sm" @click="show('environments')">环境页</button></div>
    <div class="pad">
      <div class="panel">
        <div class="panel-head"><h2>已接入</h2></div>
        <table class="tbl">
          <thead><tr><th>节点</th><th>环境</th><th>状态</th><th>机器 / 版本</th><th>能跑</th><th>机器标签</th><th>当前执行</th></tr></thead><tbody>
            <tr v-for="node in runtimeNodes" :key="node.name" data-test="node-row"><td>{{ node.name }}</td><td>{{ node.environment }}</td><td>{{ node.status }}</td><td class="mono" data-test="node-machine">{{ machineSummary(node) }}</td><td><span data-test="node-ready-agents">{{ readyAgents(node).join(' · ') || '—' }}</span><span v-if="unavailableSummary(node)" class="hint" data-test="node-unavailable-summary">（{{ unavailableSummary(node) }}）</span></td><td>{{ node.tags.join(' · ') || '—' }}</td><td class="mono">{{ node.current || '空闲' }}</td></tr>
            <tr v-if="!runtimeNodes.length"><td colspan="7">暂无接入节点；在环境页生成准入令牌后启动 fdnode</td></tr>
          </tbody>
        </table>
      </div>
      <div class="panel">
        <div class="panel-head"><h2>接入</h2></div>
        <p class="desc">在环境页生成令牌 → 在机器上启动 node → 它自己报上来。没有“绑定环境”、没有“同步配置”、没有预先配置凭据。</p>
        <div class="mono" style="font-size:11px;color:var(--muted)">fdnode --hub https://hub.local:8080 --token fd_ad_8a3f…</div>
      </div>
      <div class="panel">
        <h2>Registry 元数据</h2>
        <p class="desc">从 ACP Registry 在线拉取并缓存在 Hub；拉取失败保留旧缓存并报错。「刷新 Registry」只更新元数据，「重新扫描」让节点重新探测。节点只探测本机已安装的 ACP 可执行文件；npx / uvx 分发的条目在节点装有 npx / uvx 时会显式启动（发现阶段不自动下载）；普通 CLI（如 claude、codex）需要对应 ACP 包装器，或点「手填 bin」指定路径。</p>
        <table class="tbl">
          <thead><tr><th>Agent</th><th>版本</th><th>分发</th><th>许可</th></tr></thead>
          <tbody>
            <tr v-for="entry in runtimeRegistry" :key="entry.id" data-test="registry-row"><td>{{ entry.name }}<span class="hint"> · {{ entry.id }}</span></td><td>{{ entry.version }}</td><td>{{ entry.distribution || '—' }}</td><td>{{ entry.license || '—' }}</td></tr>
            <tr v-if="!runtimeRegistry.length"><td colspan="4">暂无 Registry 元数据；点「刷新 Registry」在线拉取</td></tr>
          </tbody>
        </table>
      </div>
      <div class="panel">
        <div class="panel-head"><h2>手填 bin</h2><span class="sp"></span><button type="button" class="btn btn-sm" data-test="bin-new" @click="binOpen = true">＋ 添加 bin</button></div>
        <p class="desc">2s initialize 握手判三态：没找到 / 起不来 / 能用。不代装、不查安装环境。</p>
      </div>
      <AppDialog :open="binOpen" title="手填 bin" test="bin-form" @close="binOpen = false">
        <div class="sel-row"><input v-model="binText" class="inline-input" data-test="bin-input" placeholder="agent 可执行文件路径或命令名" /><button type="button" class="btn btn-primary btn-sm" data-test="bin-add" :disabled="!binText.trim()" @click="addBinNow">添加并扫描</button></div>
      </AppDialog>
    </div>
  </div>
</template>
