<script setup lang="ts">
import { ref } from 'vue'
import { injectApp } from '../app-context'
import AppDialog from '../components/AppDialog.vue'
import { PROBE_READY } from '../model'

const { environments, environmentTab, selectEnvironmentTab, runtimeNodes, approvalRules, tokens, settings, createEnvAction, deleteEnvAction, issueToken, revokeTokenAction, copyAdmission, admissionPrompt, copyAdmissionPrompt, setAvailableResourcesAction } = injectApp()
const probeReady = PROBE_READY
const name = ref('')
const purpose = ref('')
const envOpen = ref(false)

async function submit() {
  if (await createEnvAction(name.value.trim(), purpose.value)) {
    name.value = ''
    purpose.value = ''
    envOpen.value = false
  }
}

function envNodes(env: string) {
  return runtimeNodes.value.filter((node) => node.environment === env)
}
function envTokens(env: string) {
  return tokens.value.filter((token) => token.environment === env)
}
function activeToken(env: string) {
  return envTokens(env).find((token) => !token.revoked)
}
function envRules(env: string) {
  return approvalRules.value.filter((rule) => rule.environment === env)
}

async function toggleAvailable(envName: string, resourceId: number, enabled: boolean) {
  const env = environments.value.find((item) => item.name === envName)
  if (!env) return
  const ids = env.available_resources
    .filter((item) => (item.resource.id === resourceId ? enabled : item.enabled))
    .map((item) => item.resource.id)
  await setAvailableResourcesAction(envName, ids)
}
</script>

<template>
  <div class="view-inner" data-test="view-environments">
    <div class="page-head"><h1>环境</h1><span class="sub">只做归属和隔离：节点、资源 / MCP、批准规则、默认环境</span><span class="sp"></span><button type="button" class="btn btn-sm" data-test="env-new" @click="envOpen = true">＋ 新建环境</button></div>
    <div class="pad">
      <div class="tabs" role="tablist" aria-label="环境">
        <button v-for="env in environments" :key="env.name" type="button" class="tab" :class="{ on: environmentTab === env.name }" role="tab" :data-test="`env-tab-${env.name}`" @click="selectEnvironmentTab(env.name)">{{ env.name }}<span v-if="settings.default_environment === env.name" class="chip">默认</span></button>
      </div>
      <div v-for="env in environments.filter((item) => !environmentTab || item.name === environmentTab)" :key="env.name" class="panel" :data-test="`env-pane-${env.name}`">
        <div class="panel-head"><h2>{{ env.name }}</h2><span v-if="settings.default_environment === env.name" class="chip">默认环境</span><span class="sp"></span><span class="hint">{{ envNodes(env.name).length }} 节点 · {{ env.resources.length }} 资源 · {{ envRules(env.name).length }} 条批准规则</span><button type="button" class="btn btn-sm" :data-test="`env-del-${env.name}`" @click="deleteEnvAction(env.name)">删除环境</button></div>
        <p class="desc">{{ env.purpose || '—' }} · 准入：{{ env.admission }}</p>
        <table class="tbl">
          <thead><tr><th>节点</th><th>状态</th><th>可运行 agent</th><th>当前执行</th></tr></thead><tbody>
            <tr v-for="node in envNodes(env.name)" :key="node.name" data-test="env-node-row"><td>{{ node.name }}</td><td>{{ node.status }}</td><td>{{ node.agents.filter((a) => a.status === probeReady).map((a) => a.name).join(' · ') || '—' }}</td><td class="mono">{{ node.current || '空闲' }}</td></tr>
            <tr v-if="!envNodes(env.name).length"><td colspan="4">暂无节点</td></tr>
          </tbody>
        </table>
        <div style="margin-top:10px">
          <b style="font-size:12px">可用资源</b>
          <table class="tbl">
            <thead><tr><th>启用</th><th>资源</th><th>来源</th><th>类型</th><th>作为 MCP</th></tr></thead><tbody>
              <tr v-for="item in env.available_resources" :key="item.resource.id" data-test="env-resource-row"><td><input type="checkbox" :checked="item.enabled" :data-test="`env-resource-toggle-${item.resource.id}`" @change="toggleAvailable(env.name, item.resource.id, ($event.target as HTMLInputElement).checked)" /></td><td>{{ item.resource.name }}</td><td>{{ item.resource.environment ? '本环境' : '全局' }}</td><td>{{ item.resource.fd_kind }}</td><td>{{ item.resource.mcp ? '是' : '否' }}</td></tr>
              <tr v-if="!env.available_resources.length"><td colspan="5">暂无资源</td></tr>
            </tbody>
          </table>
        </div>
        <div style="margin-top:10px">
          <b style="font-size:12px">批准规则</b>
          <table v-if="envRules(env.name).length" class="tbl">
            <thead><tr><th>动作</th><th>条件</th></tr></thead><tbody>
              <tr v-for="rule in envRules(env.name)" :key="rule.id" data-test="rule-row"><td>{{ rule.action }}</td><td>{{ rule.condition || '需要人工确认' }}</td></tr>
            </tbody>
          </table>
          <p v-else class="hint">没有规则；会话内照常确认。</p>
        </div>
        <div style="margin-top:10px">
          <b style="font-size:12px">准入令牌</b>
          <table class="tbl">
            <thead><tr><th>令牌</th><th>状态</th><th></th></tr></thead><tbody>
              <tr v-for="token in envTokens(env.name)" :key="token.id" data-test="env-token-row"><td class="mono">{{ token.revoked ? '••••' : token.token }}</td><td>{{ token.revoked ? '已撤销' : token.used ? '已使用' : '有效' }}</td><td><button v-if="!token.revoked" type="button" class="btn btn-sm" data-test="token-revoke" @click="revokeTokenAction(token.id)">撤销</button> <button type="button" class="btn btn-sm" data-test="token-copy" @click="copyAdmission(token)">复制接入命令</button> <button type="button" class="btn btn-sm" data-test="token-copy-prompt" @click="copyAdmissionPrompt(token)">复制提示词</button></td></tr>
              <tr v-if="!envTokens(env.name).length"><td colspan="3">暂无准入令牌</td></tr>
            </tbody>
          </table>
          <button type="button" class="btn btn-sm" :data-test="`token-create-${env.name}`" @click="issueToken(env.name)">＋ 初始化新令牌</button>
          <template v-if="activeToken(env.name)">
            <div class="panel-head" style="margin-top:10px"><h3>接入提示词</h3><span class="sp"></span><button type="button" class="btn btn-sm" data-test="copy-admission-prompt" @click="copyAdmissionPrompt(activeToken(env.name)!)">复制提示词</button></div>
            <p class="hint">令牌只在生成时完整显示；把下面这段话交给要接入的节点或 AI。</p>
            <pre class="mono admission-prompt" data-test="admission-prompt">{{ admissionPrompt(activeToken(env.name)!) }}</pre>
          </template>
        </div>
      </div>
      <p v-if="!environments.length" class="hint">暂无环境；点「新建环境」创建第一个环境。</p>
      <p class="hint">环境不再有配置同步、提供商 / 技能清单、项目绑定。</p>
      <AppDialog :open="envOpen" title="新建环境" test="env-form" @close="envOpen = false">
        <div class="field"><label>环境名</label><input v-model="name" data-test="env-name-input" placeholder="work" /></div>
        <div class="field"><label>用途</label><input v-model="purpose" data-test="env-purpose-input" placeholder="日常工作机环境" /></div>
        <template #actions>
          <button type="button" class="btn" data-test="env-cancel" @click="envOpen = false">取消</button>
          <button type="button" class="btn btn-primary" data-test="env-create" :disabled="!name.trim()" @click="submit">创建环境</button>
        </template>
      </AppDialog>
    </div>
  </div>
</template>
