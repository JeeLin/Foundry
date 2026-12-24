<script setup lang="ts">
import { computed, ref } from 'vue'
import { injectApp } from '../app-context'
import { NODE_ONLINE, SYNC_PENDING } from '../model'

const { environmentNodes, environmentTokens, admissionPrompt, copyAdmissionPrompt, configGroups, environments, show, openForm, currentEnvironment, environmentOnline, selectEnvironment, setupSteps, addConfigItem, prepareEnvironmentCopy, syncConfig, initToken, revokeToken, openConfigCopy, openRailMenu, scanRegistry, openDelete } = injectApp()
const agentsSection = ref<HTMLElement | null>(null)
const nodesSection = ref<HTMLElement | null>(null)
const resourcesSection = ref<HTMLElement | null>(null)
const configSection = ref<HTMLElement | null>(null)

// The page is about one environment: the selected one, with all others listed.
const selected = computed(() => currentEnvironment())
const resources = computed(() => selected.value?.resources ?? [])
const configVersion = computed(() => selected.value?.config_version ?? 1)
// The rail card and the sync bar show the same fallback, so it lives here.
function syncLabel(env: { sync_status?: string } | null | undefined): string {
  return env?.sync_status || SYNC_PENDING
}
const syncStatus = computed(() => syncLabel(selected.value))
const onlineNodeCount = computed(() => environmentNodes.value.filter((node) => node.status === NODE_ONLINE).length)
const agentCount = computed(() => environmentNodes.value.reduce((sum, node) => sum + (node.agents || []).length, 0))

function deleteCurrentEnvironment() {
  const name = selected.value?.name
  if (name) openDelete('environment', name)
}

function scrollTo(section: HTMLElement | null) {
  section?.scrollIntoView({ behavior: 'smooth', block: 'start' })
}
</script>

<template>
  <div class="page-head" data-test="view-environments"><h2>环境</h2><span>最大管理项：节点 / 资源 MCP / 配置同步 · 接入边界</span><span class="sp"></span><button data-test="open-registry" @click="show('registry')">Agent 注册表</button><button data-test="copy-environment" @click="prepareEnvironmentCopy">复制当前环境</button><button data-test="new-environment" @click="openForm('environment')">＋ 新建环境</button><button class="danger" data-test="delete-environment" @click="deleteCurrentEnvironment">删除当前环境</button></div>
  <div class="env-page">
    <aside class="env-list">
      <div class="rail-sec">环境</div>
      <button v-for="env in environments" :key="env.name" class="env-card" :class="{ on: env.name === selected?.name }" data-test="env-card" @click="selectEnvironment(env.name)" @contextmenu.prevent="openRailMenu('environment', env.name, $event, { environment: env.name })"><span class="t"><span class="dot" :class="environmentOnline(env) ? 'on' : 'off'"></span>{{ env.name }}</span><span class="d">{{ (env.nodes || []).length }} 节点 · {{ (env.agents || []).length }} Agent · {{ env.resources?.length ?? 0 }} 资源</span><span class="v">配置 v{{ env.config_version ?? 1 }} · {{ syncLabel(env) }}</span></button>
    </aside>
    <div class="env-detail">
      <div class="panel env-section"><h3>从这里开始</h3><p>项目必须选择环境；当前不支持没有环境的项目。按顺序完成四步，环境就能承接项目任务。</p><div class="setup-steps"><div v-for="(step, index) in setupSteps" :key="step.title" class="setup-step" :class="step.state"><div class="step-n">{{ String(index + 1).padStart(2, '0') }} · {{ step.label }}</div><div class="step-t">{{ step.title }}</div><div class="step-d">{{ step.detail }}</div></div></div><div class="env-toc"><button data-test="toc-agents" @click="scrollTo(agentsSection)">查看 Agent</button><button data-test="toc-nodes" @click="scrollTo(nodesSection)">去接入节点</button><button data-test="toc-resources" @click="scrollTo(resourcesSection)">去登记资源</button><button data-test="toc-config" @click="scrollTo(configSection)">去同步配置</button><button @click="show('registry')">查看 Agent 注册表</button></div></div>
      <div class="stat-row" data-test="env-stats">
        <div class="stat"><b>{{ onlineNodeCount }}</b><span>在线节点</span></div>
        <div class="stat"><b>{{ agentCount }}</b><span>Agent</span></div>
        <div class="stat"><b>{{ resources.length }}</b><span>资源 / MCP 候选</span></div>
        <div class="stat"><b>v{{ configVersion }}</b><span>配置版本</span></div>
      </div>
      <div ref="agentsSection" class="env-section" data-test="agents-section"><div class="env-section-title"><h3>1 · Agent 可用性</h3><span>按节点查看哪些 Agent 能用，以及不能用的原因</span></div><div class="panel"><div class="panel-head"><h3>当前环境 Agent</h3><span class="sp"></span><button data-test="rescan-agents" @click="scanRegistry">重新扫描</button><button @click="show('registry')">Agent 注册表</button></div><p>Registry 元数据只说明可发现 / 可启动模板；这里只展示已发现的 Agent 和实测状态。2s initialize 握手决定最终可用性。</p><table class="tbl"><thead><tr><th>节点</th><th>Agent</th><th>状态</th><th>原因</th></tr></thead><tbody><template v-for="node in environmentNodes" :key="node.name"><tr v-for="agent in node.agents" :key="`${node.name}-${agent.name}`"><td>{{ node.name }}</td><td>{{ agent.name }}</td><td>{{ agent.status }}</td><td data-test="agent-reason">{{ agent.fd_reason || '—' }}</td></tr></template><tr v-if="environmentNodes.length === 0"><td colspan="4">暂无已接入节点</td></tr></tbody></table></div></div>
      <div ref="configSection" class="env-section" data-test="config-section"><div class="env-section-title"><h3>2 · Agent 配置</h3><span>直接编辑模型提供商、技能、规则和上下文</span></div><div class="panel"><div class="panel-head"><h3>配置内容</h3><span class="sp"></span><button data-test="copy-config" @click="openConfigCopy">从其他环境复制配置</button><button class="primary" data-test="sync-config" @click="syncConfig">同步到全部 Agent</button></div><p>这里不填抽象引用。每个清单都可以直接新增 / 编辑；同步后 node 把这些具体配置下发给当前环境的 Agent。</p><div class="config-grid"><div v-for="group in configGroups" :key="group.key" class="config-card"><div class="h"><span class="ico">{{ group.mark }}</span>{{ group.title }}<span class="sp"></span><button data-test="add-config" @click="addConfigItem(group)">＋ 添加</button></div><ul><li v-for="item in selected?.config?.[group.key] ?? []" :key="item.name"><span>{{ item.name }}</span><span class="meta">{{ item.secret ? 'secret-ref' : item.value }}</span></li></ul></div></div></div><div class="panel"><div class="sync-bar"><div><b>环境配置 v{{ configVersion }}</b><span class="meta">当前版本 · 修改任一清单后生成新版本</span></div><span class="state">{{ syncStatus }}</span></div><table class="tbl"><thead><tr><th>Agent</th><th>状态</th></tr></thead><tbody><tr><td>当前环境 Agent</td><td>{{ syncStatus }}</td></tr></tbody></table></div></div>
      <div ref="resourcesSection" class="env-section" data-test="resources-section"><div class="env-section-title"><h3>3 · 资源 / MCP 候选</h3><span>资源嵌在环境下；敏感资源仍按任务授权</span></div><div class="panel"><div class="panel-head"><h3>已登记资源</h3><span class="sp"></span><button data-test="new-resource" @click="openForm('resource')">＋ 新建资源</button></div><p>「作为 MCP」决定资源是否会暴露给 Agent；关闭后只保留人工连接入口。敏感资源即使作为 MCP，仍需任务授权。</p><table class="tbl"><thead><tr><th>资源</th><th>地址</th><th>作为 MCP</th><th>MCP 模式</th><th>授权</th></tr></thead><tbody><tr v-for="resource in resources" :key="resource.id"><td>{{ resource.name }}</td><td>{{ resource.address }}</td><td>{{ resource.mcp ? '是' : '否' }}</td><td>{{ resource.mode }}</td><td data-test="resource-grant">{{ resource.fd_sensitive ? '敏感 · 按任务授权' : '直接可用' }}{{ resource.fd_task_grants ? ` · ${resource.fd_task_grants}` : '' }}</td></tr><tr v-if="resources.length === 0"><td colspan="5">当前环境暂无资源</td></tr></tbody></table></div></div>
      <div ref="nodesSection" class="env-section" data-test="nodes-section"><div class="env-section-title"><h3>4 · 节点与准入</h3><span>节点主动外联；Hub 不暴露入站端口</span></div><div class="panel"><h3>已连接节点</h3><table class="tbl"><thead><tr><th>节点</th><th>状态</th><th>Agent</th></tr></thead><tbody><tr v-for="node in environmentNodes" :key="node.name"><td>{{ node.name }}</td><td>{{ node.status }}</td><td>{{ (node.agents || []).length }}</td></tr><tr v-if="environmentNodes.length === 0"><td colspan="3">暂无已接入节点</td></tr></tbody></table></div><div class="panel"><div class="panel-head"><h3>一次性准入令牌</h3><span class="sp"></span><button data-test="init-token" @click="initToken">＋ 初始化新令牌</button></div><p>节点首次接入使用；生成后可撤销。生成新令牌会使旧令牌立即失效。</p><table class="tbl"><thead><tr><th>令牌</th><th>状态</th><th>操作</th></tr></thead><tbody><tr v-for="token in environmentTokens" :key="token.id"><td class="mono">{{ token.token }}</td><td>{{ token.revoked ? '已撤销' : token.used ? '已使用' : '有效' }}</td><td><button v-if="!token.revoked" data-test="revoke-token" @click="revokeToken(token.id)">撤销</button></td></tr><tr v-if="environmentTokens.length === 0"><td colspan="3">暂无准入令牌</td></tr></tbody></table><template v-if="admissionPrompt"><div class="panel-head"><h3>接入提示词</h3><span class="sp"></span><button data-test="copy-admission-prompt" @click="copyAdmissionPrompt">复制提示词</button></div><p>令牌只在生成时显示一次；把下面这段话交给要接入的节点。</p><pre class="mono admission-prompt" data-test="admission-prompt">{{ admissionPrompt }}</pre></template></div></div>
      <div class="env-section"><div class="env-section-title"><h3>5 · Agent 来源</h3><span>通用 ACP 客户端 + Registry 元数据</span></div><div class="panel"><h3>Agent 注册表</h3><p>查看 Agent Client Protocol Registry 元数据与通用接入入口；Foundry 不为具体 agent 写适配逻辑。</p><button @click="show('registry')">打开 Agent 注册表</button></div></div>
    </div>
  </div>
</template>
