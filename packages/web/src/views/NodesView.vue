<script setup lang="ts">
import { ref } from 'vue'
import { injectApp } from '../app-context'
import { getNodeActivity, getNodeLogs, type NodeActivityItem } from '../api'
import { copyText } from '../clipboard'
import AppDialog from '../components/AppDialog.vue'
import { errorMessage } from '../errors'
import { formatTimestamp, PROBE_FAILED, PROBE_NOT_FOUND, PROBE_READY } from '../model'

const { runtimeNodes, runtimeRegistry, scanRegistry, refreshRegistryAction, addBin, show, toast } = injectApp()
const binText = ref('')
const binOpen = ref(false)
const logsOpen = ref(false)
const logsNode = ref('')
const logsLines = ref<string[]>([])
const logsTotal = ref(0)
const logsOffset = ref(0)
const logsHasMore = ref(false)
const logsBusy = ref(false)
const logsError = ref('')
const activityOpen = ref(false)
const activityNode = ref('')
const activityItems = ref<NodeActivityItem[]>([])
const activityError = ref('')

const activityLabels: Record<string, string> = {
  start_session: '启动会话',
  resume_session: '恢复会话',
  permission_decision: '权限决定',
  git_sync: '同步 Git',
  git_push_branch: '推送分支',
  git_local_merge: '本地合并',
  worktree_cleanup: '清理工作树',
  session_cleanup: '清理会话目录',
  switch_model: '切换模型',
  switch_agent: '切换 Agent',
}

function activityLabel(kind: string): string {
  return activityLabels[kind] ?? kind
}

async function openActivity(name: string): Promise<void> {
  activityNode.value = name
  activityItems.value = []
  activityError.value = ''
  activityOpen.value = true
  try {
    const result = await getNodeActivity(name)
    activityItems.value = result.items
  } catch (error) {
    activityError.value = errorMessage(error, '节点活动加载失败')
  }
}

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

async function loadLogs(name: string, offset: number, reset: boolean): Promise<void> {
  logsBusy.value = true
  logsError.value = ''
  try {
    const result = await getNodeLogs(name, offset)
    logsLines.value = reset ? result.lines : [...result.lines, ...logsLines.value]
    logsTotal.value = result.total
    logsHasMore.value = result.has_more
    logsOffset.value = offset + result.lines.length
  } catch (error) {
    logsError.value = errorMessage(error, '节点日志加载失败')
  } finally {
    logsBusy.value = false
  }
}

function openLogs(name: string): void {
  logsNode.value = name
  logsLines.value = []
  logsTotal.value = 0
  logsOffset.value = 0
  logsHasMore.value = false
  logsError.value = ''
  logsOpen.value = true
  void loadLogs(name, 0, true)
}

function refreshLogs(): void {
  void loadLogs(logsNode.value, 0, true)
}

function loadMoreLogs(): void {
  void loadLogs(logsNode.value, logsOffset.value, false)
}

async function copyLogs(): Promise<void> {
  toast((await copyText(logsLines.value.join('\n'))) ? '已复制节点日志' : '复制失败，请手动选择日志')
}

function downloadLogs(): void {
  const blob = new Blob([logsLines.value.join('\n')], { type: 'text/plain' })
  const url = URL.createObjectURL(blob)
  const link = document.createElement('a')
  link.href = url
  link.download = `${logsNode.value}-logs.txt`
  link.click()
  URL.revokeObjectURL(url)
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
          <thead><tr><th>节点</th><th>环境</th><th>状态</th><th>机器 / 版本</th><th>能跑</th><th>机器标签</th><th>当前执行</th><th>操作</th></tr></thead><tbody>
            <tr v-for="node in runtimeNodes" :key="node.name" data-test="node-row"><td>{{ node.name }}</td><td>{{ node.environment }}</td><td>{{ node.status }}</td><td class="mono" data-test="node-machine">{{ machineSummary(node) }}</td><td><span data-test="node-ready-agents">{{ readyAgents(node).join(' · ') || '—' }}</span><span v-if="unavailableSummary(node)" class="hint" data-test="node-unavailable-summary">（{{ unavailableSummary(node) }}）</span></td><td>{{ node.tags.join(' · ') || '—' }}</td><td class="mono">{{ node.current || '空闲' }}</td><td><button type="button" class="btn btn-sm" data-test="node-logs-open" @click="openLogs(node.name)">日志</button><button type="button" class="btn btn-sm" data-test="node-activity-open" @click="openActivity(node.name)">活动</button></td></tr>
            <tr v-if="!runtimeNodes.length"><td colspan="8">暂无接入节点；在环境页生成准入令牌后启动 fdnode</td></tr>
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
      <AppDialog :open="logsOpen" :title="`节点日志 · ${logsNode}`" test="node-logs-dialog" @close="logsOpen = false">
        <div class="sel-row">
          <button type="button" class="btn btn-sm" data-test="node-logs-refresh" :disabled="logsBusy" @click="refreshLogs">刷新</button>
          <button type="button" class="btn btn-sm" data-test="node-logs-copy" :disabled="!logsLines.length" @click="copyLogs">复制</button>
          <button type="button" class="btn btn-sm" data-test="node-logs-download" :disabled="!logsLines.length" @click="downloadLogs">下载</button>
          <span class="sp"></span>
          <button v-if="logsHasMore" type="button" class="btn btn-sm" data-test="node-logs-more" :disabled="logsBusy" @click="loadMoreLogs">加载更早</button>
        </div>
        <p v-if="logsError" class="hint" data-test="node-logs-error">{{ logsError }}</p>
        <pre v-else-if="logsLines.length" class="mono" data-test="node-logs-content" style="max-height:360px;overflow:auto">{{ logsLines.join('\n') }}</pre>
        <p v-else class="hint" data-test="node-logs-empty">{{ logsBusy ? '加载中…' : '暂无日志（节点心跳时上报最近日志）' }}</p>
        <p class="hint" data-test="node-logs-total">共 {{ logsTotal }} 行</p>
      </AppDialog>
      <AppDialog :open="activityOpen" :title="`节点活动 · ${activityNode}`" test="node-activity-dialog" @close="activityOpen = false">
        <p v-if="activityError" class="hint" data-test="node-activity-error">{{ activityError }}</p>
        <table v-else-if="activityItems.length" class="tbl">
          <thead><tr><th>时间</th><th>动作</th><th>状态</th><th>结果</th></tr></thead>
          <tbody>
            <tr v-for="item in activityItems" :key="item.id" data-test="node-activity-row">
              <td class="mono">{{ formatTimestamp(item.updated_at || item.created_at) }}</td>
              <td>{{ activityLabel(item.kind) }}</td>
              <td>{{ item.status }}</td>
              <td class="mono">{{ item.result || '—' }}</td>
            </tr>
          </tbody>
        </table>
        <p v-else class="hint" data-test="node-activity-empty">暂无交互记录</p>
      </AppDialog>
    </div>
  </div>
</template>
