<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import { injectApp } from '../app-context'
import AppDialog from '../components/AppDialog.vue'
import type { Resource, ResourceConfig } from '../api'
import { MCP_READ_ONLY, resourceKinds, sqlDialects } from '../model'

const { environments, allResources, environmentTab, settings, addResourceAction, updateResourceAction, removeResourceAction, setAvailableResourcesAction, openResourceWorkspace, openResourceInSession } = injectApp()
const resourceScope = ref(environmentTab.value || '')
const form = reactive({
  name: '',
  address: '',
  fd_kind: 'SQL',
  mcp: true,
  mode: MCP_READ_ONLY,
  fd_username: '',
  fd_credential_ref: '',
  fd_node: '',
  config: {
    dialect: 'auto',
    port: '',
    database: '',
    path: '',
    bucket: '',
    region: '',
    endpoint: '',
    auth_mode: 'password',
    host_key_fingerprint: '',
    db: '',
  },
})
const scopeMode = ref<'global' | 'environment' | 'node'>('environment')
const scopeEnv = ref(environmentTab.value || environments.value[0]?.name || '')
const resourceOpen = ref(false)
const editingId = ref<number | null>(null)

watch(resourceScope, (name) => {
  if (name) scopeEnv.value = name
})

const isGlobalTab = computed(() => resourceScope.value === '')
const visibleResources = computed<Resource[]>(() => {
  const scope = resourceScope.value
  return allResources.value
    .filter((resource) => resource.environment === scope)
    .sort((left, right) => left.id - right.id)
})

const scopeNodes = computed(() => environments.value.find((env) => env.name === scopeEnv.value)?.nodes ?? [])

function openEnv(): string {
  if (resourceScope.value) return resourceScope.value
  const preferred = settings.value.default_environment
  if (preferred && environments.value.some((env) => env.name === preferred)) return preferred
  return environments.value[0]?.name || ''
}

function openScopeFor(resource: Resource): string {
  return resource.environment || openEnv()
}

function buildConfig(): ResourceConfig {
  const source = form.config
  const config: ResourceConfig = {}
  if (form.fd_kind === 'SQL') {
    config.dialect = source.dialect
    if (source.database.trim()) config.database = source.database.trim()
    if (source.path.trim()) config.path = source.path.trim()
  }
  if (form.fd_kind === 'S3') {
    config.bucket = source.bucket.trim()
    if (source.region.trim()) config.region = source.region.trim()
    if (source.endpoint.trim()) config.endpoint = source.endpoint.trim()
  }
  if (form.fd_kind === 'SSH' || form.fd_kind === 'SFTP') {
    config.auth_mode = source.auth_mode
    if (source.host_key_fingerprint.trim()) config.host_key_fingerprint = source.host_key_fingerprint.trim()
  }
  if (source.port.trim()) config.port = Number(source.port)
  if ((form.fd_kind === 'REDIS') && source.db.trim()) config.db = Number(source.db)
  return config
}

function applyScope(mode: 'global' | 'environment' | 'node'): void {
  scopeMode.value = mode
  if (mode === 'global') form.fd_node = ''
}

watch(() => form.fd_node, (node) => {
  if (node) scopeMode.value = 'node'
  else if (scopeMode.value === 'node') scopeMode.value = 'environment'
})

watch(scopeEnv, () => {
  if (scopeMode.value === 'node' && !scopeNodes.value.includes(form.fd_node)) form.fd_node = ''
})

function resetForm(): void {
  editingId.value = null
  form.name = ''
  form.address = ''
  form.fd_username = ''
  form.fd_credential_ref = ''
  form.fd_node = ''
  form.config.dialect = 'auto'
  form.config.port = ''
  form.config.database = ''
  form.config.path = ''
  form.config.bucket = ''
  form.config.region = ''
  form.config.endpoint = ''
  form.config.auth_mode = 'password'
  form.config.host_key_fingerprint = ''
  form.config.db = ''
  scopeMode.value = 'environment'
  scopeEnv.value = openEnv()
}

function openNew(): void {
  resetForm()
  resourceOpen.value = true
}

function startEdit(resource: Resource): void {
  editingId.value = resource.id
  const config = resource.fd_config ?? {}
  form.name = resource.name
  form.address = resource.address
  form.fd_kind = resource.fd_kind
  form.mcp = resource.mcp
  form.mode = resource.mode
  form.fd_username = resource.fd_username
  form.fd_credential_ref = ''
  form.fd_node = resource.fd_node
  form.config.dialect = config.dialect ?? 'auto'
  form.config.port = config.port ? String(config.port) : ''
  form.config.database = config.database ?? ''
  form.config.path = config.path ?? ''
  form.config.bucket = config.bucket ?? ''
  form.config.region = config.region ?? ''
  form.config.endpoint = config.endpoint ?? ''
  form.config.auth_mode = config.auth_mode ?? 'password'
  form.config.host_key_fingerprint = config.host_key_fingerprint ?? ''
  form.config.db = config.db ? String(config.db) : ''
  if (!resource.environment) {
    scopeMode.value = 'global'
    scopeEnv.value = openEnv()
  } else {
    scopeMode.value = resource.fd_node ? 'node' : 'environment'
    scopeEnv.value = resource.environment
  }
  resourceOpen.value = true
}

async function submitResource() {
  const environment = scopeMode.value === 'global' ? '' : scopeEnv.value
  const fdNode = scopeMode.value === 'node' ? form.fd_node : ''
  const payload = {
    environment,
    name: form.name,
    address: form.address,
    fd_kind: form.fd_kind,
    mcp: form.mcp,
    mode: form.mode,
    fd_username: form.fd_username,
    fd_credential_ref: form.fd_credential_ref,
    fd_node: fdNode,
    fd_config: buildConfig(),
  }
  const saved = editingId.value === null
    ? await addResourceAction(payload)
    : await updateResourceAction(editingId.value, payload)
  if (saved) {
    resetForm()
    resourceOpen.value = false
  }
}

function resourceKind(r: { fd_kind: string; fd_config: ResourceConfig }): string {
  if (r.fd_kind === 'SQL' && r.fd_config.dialect) return `SQL · ${r.fd_config.dialect}`
  return r.fd_kind
}

function scopeLabel(r: Resource): string {
  if (!r.environment) return '全局'
  if (r.fd_node) return `节点 · ${r.fd_node}`
  return `环境 · ${r.environment}`
}

async function toggleAvailable(envName: string, resourceId: number, enabled: boolean): Promise<void> {
  const env = environments.value.find((item) => item.name === envName)
  if (!env) return
  const ids = env.available_resources
    .filter((item) => (item.resource.id === resourceId ? enabled : item.enabled))
    .map((item) => item.resource.id)
  await setAvailableResourcesAction(envName, ids)
}

const canSubmit = computed(() => {
  if (!form.name.trim()) return false
  if (scopeMode.value === 'global') return true
  if (!scopeEnv.value) return false
  if (scopeMode.value === 'node' && !form.fd_node) return false
  return true
})
</script>

<template>
  <div class="view-inner" data-test="view-resources">
    <div class="page-head"><h1>资源 / MCP</h1><span class="sub">资源可全局或用环境 / 节点归属；环境页可勾选本环境可用资源</span><span class="sp"></span><button type="button" class="btn btn-sm" data-test="resource-new" @click="openNew">＋ 登记资源</button></div>
    <div class="tabs" role="tablist" aria-label="资源作用域">
      <button type="button" class="tab" :class="{ on: isGlobalTab }" data-test="resource-tab-global" @click="resourceScope = ''">全局</button>
      <button v-for="env in environments" :key="env.name" type="button" class="tab" :class="{ on: resourceScope === env.name }" :data-test="`resource-tab-${env.name}`" @click="resourceScope = env.name">{{ env.name }}</button>
    </div>
    <div class="pad">
      <div class="panel" :data-test="isGlobalTab ? 'resource-env-global' : `resource-env-${resourceScope}`">
        <table class="tbl">
          <thead><tr><th>资源</th><th>作用域</th><th>类型</th><th>地址</th><th>账户</th><th>凭据</th><th>作为 MCP</th><th>模式</th><th></th></tr></thead><tbody>
            <tr v-for="r in visibleResources" :key="r.id" data-test="resource-row"><td>{{ r.name }}</td><td data-test="resource-scope-label">{{ scopeLabel(r) }}</td><td>{{ resourceKind(r) }}</td><td class="mono">{{ r.address }}</td><td>{{ r.fd_username || '—' }}</td><td data-test="resource-credential-hint">{{ r.fd_credential_hint || '—' }}</td><td>{{ r.mcp ? '是' : '否' }}</td><td>{{ r.mode }}</td><td><button type="button" class="btn btn-sm btn-primary" :data-test="`resource-open-${r.id}`" @click="openResourceWorkspace(openScopeFor(r), r)">在工作区打开</button><button v-if="r.mcp" type="button" class="btn btn-sm" :data-test="`resource-session-${r.id}`" @click="openResourceInSession(openScopeFor(r), r)">在会话中打开</button><button type="button" class="btn btn-sm" :data-test="`resource-edit-${r.id}`" @click="startEdit(r)">编辑</button><button type="button" class="btn btn-sm" :data-test="`resource-del-${r.id}`" @click="removeResourceAction(r.id)">移除</button></td></tr>
            <tr v-if="!visibleResources.length"><td colspan="9">暂无资源</td></tr>
          </tbody>
        </table>
        <div v-if="!isGlobalTab && resourceScope" style="margin-top:10px">
          <b style="font-size:12px">本环境可用资源</b>
          <table class="tbl">
            <thead><tr><th>启用</th><th>资源</th><th>来源</th></tr></thead><tbody>
              <tr v-for="item in environments.find((env) => env.name === resourceScope)?.available_resources ?? []" :key="item.resource.id" data-test="available-resource-row">
                <td><input type="checkbox" :checked="item.enabled" :data-test="`available-resource-${item.resource.id}`" @change="toggleAvailable(resourceScope, item.resource.id, ($event.target as HTMLInputElement).checked)" /></td>
                <td>{{ item.resource.name }}</td>
                <td>{{ item.resource.environment ? '本环境' : '全局' }}</td>
              </tr>
              <tr v-if="!(environments.find((env) => env.name === resourceScope)?.available_resources ?? []).length"><td colspan="3">暂无候选资源</td></tr>
            </tbody>
          </table>
        </div>
      </div>
      <p class="hint">全局资源默认对所有环境可用；环境页可取消本环境的使用。节点作用域的资源只在该节点执行。</p>
      <AppDialog :open="resourceOpen" :title="editingId === null ? '登记资源' : '编辑资源'" test="resource-form" @close="resourceOpen = false">
        <div class="field"><label>作用域</label><select class="inline-input" :value="scopeMode" data-test="resource-scope-input" @change="applyScope(($event.target as HTMLSelectElement).value as 'global' | 'environment' | 'node')"><option value="global">全局</option><option value="environment">所属环境</option><option value="node">所属环境下的节点</option></select></div>
        <div class="field"><label>所属环境</label><select v-model="scopeEnv" class="inline-input" :disabled="scopeMode === 'global'" data-test="resource-add-env"><option v-if="!environments.length" value="">（先创建环境）</option><option v-for="env in environments" :key="env.name" :value="env.name">{{ env.name }}</option></select></div>
        <div class="field"><label>名称</label><input v-model="form.name" data-test="resource-name-input" /></div>
        <div class="field"><label>类型</label><select v-model="form.fd_kind" class="inline-input" data-test="resource-kind-input"><option v-for="kind in resourceKinds" :key="kind">{{ kind }}</option></select></div>
        <div class="field"><label>地址</label><input v-model="form.address" data-test="resource-address-input" /></div>
        <div class="field"><label>执行节点</label><select v-model="form.fd_node" class="inline-input" :disabled="scopeMode === 'global'" data-test="resource-node-input"><option value="">自动（环境内在线节点）</option><option v-for="node in scopeNodes" :key="node" :value="node">{{ node }}</option></select></div>
        <template v-if="form.fd_kind === 'SQL'">
          <div class="field"><label>方言</label><select v-model="form.config.dialect" class="inline-input" data-test="resource-dialect-input"><option v-for="dialect in sqlDialects" :key="dialect">{{ dialect }}</option></select></div>
          <div class="field"><label>端口</label><input v-model="form.config.port" data-test="resource-port-input" /></div>
          <div class="field"><label>数据库</label><input v-model="form.config.database" data-test="resource-database-input" /></div>
          <div v-if="form.config.dialect === 'sqlite' || form.config.dialect === 'auto'" class="field"><label>SQLite 路径（自动方言可选）</label><input v-model="form.config.path" data-test="resource-path-input" /></div>
        </template>
        <template v-if="form.fd_kind === 'SSH' || form.fd_kind === 'SFTP'">
          <div class="field"><label>认证方式</label><select v-model="form.config.auth_mode" class="inline-input" data-test="resource-auth-input"><option value="password">密码</option><option value="private_key">私钥</option></select></div>
          <div class="field"><label>端口</label><input v-model="form.config.port" data-test="resource-port-input" /></div>
          <div class="field"><label>主机密钥指纹（SHA256）</label><input v-model="form.config.host_key_fingerprint" data-test="resource-host-key-input" placeholder="SHA256:..." /></div>
        </template>
        <template v-if="form.fd_kind === 'S3'">
          <div class="field"><label>Bucket</label><input v-model="form.config.bucket" data-test="resource-bucket-input" /></div>
          <div class="field"><label>Region</label><input v-model="form.config.region" data-test="resource-region-input" /></div>
          <div class="field"><label>Endpoint</label><input v-model="form.config.endpoint" data-test="resource-endpoint-input" /></div>
        </template>
        <template v-if="form.fd_kind === 'REDIS'">
          <div class="field"><label>端口</label><input v-model="form.config.port" data-test="resource-port-input" /></div>
          <div class="field"><label>DB</label><input v-model="form.config.db" data-test="resource-db-input" /></div>
        </template>
        <div class="field"><label>账户</label><input v-model="form.fd_username" data-test="resource-username-input" autocomplete="off" /></div>
        <div class="field"><label>密码 / 凭据引用</label><input v-model="form.fd_credential_ref" type="password" data-test="resource-credential-input" :placeholder="editingId === null ? '只写不回显' : '留空则保留原凭据'" autocomplete="new-password" /></div>
        <div class="field"><label>模式</label><select v-model="form.mode" class="inline-input" data-test="resource-mode-input"><option>只读</option><option>可写</option></select></div>
        <template #actions>
          <button type="button" class="btn" data-test="resource-cancel" @click="resourceOpen = false">取消</button>
          <button type="button" class="btn btn-primary" data-test="resource-save" :disabled="!canSubmit" @click="submitResource">{{ editingId === null ? '登记资源' : '保存修改' }}</button>
        </template>
      </AppDialog>
    </div>
  </div>
</template>
