<script setup lang="ts">
import { reactive, ref } from 'vue'
import { injectApp } from '../app-context'
import AppDialog from '../components/AppDialog.vue'
import { MCP_READ_ONLY, resourceKinds } from '../model'

const { environments, environmentTab, selectEnvironmentTab, addResourceAction, removeResourceAction, openWorkbench, openResourceInSession } = injectApp()
const form = reactive({ name: '', address: '', fd_kind: 'SQL', mcp: true, mode: MCP_READ_ONLY, fd_username: '', fd_credential_ref: '' })
const resourceOpen = ref(false)

function currentEnv() {
  return environmentTab.value
}

async function submitResource() {
  if (await addResourceAction(currentEnv(), form)) {
    form.name = ''
    form.address = ''
    form.fd_username = ''
    form.fd_credential_ref = ''
    resourceOpen.value = false
  }
}

function paneEnvs() {
  return environments.value.filter((env) => env.name === environmentTab.value)
}
</script>

<template>
  <div class="view-inner" data-test="view-resources">
    <div class="page-head"><h1>资源 / MCP</h1><span class="sub">按环境分组；会话落在哪个环境，就只能用那个环境的资源</span><span class="sp"></span><button type="button" class="btn btn-sm" data-test="resource-new" @click="resourceOpen = true">＋ 登记资源</button></div>
    <div class="tabs" role="tablist" aria-label="环境">
      <button v-for="env in environments" :key="env.name" type="button" class="tab" :class="{ on: currentEnv() === env.name }" :data-test="`resource-tab-${env.name}`" @click="selectEnvironmentTab(env.name)">{{ env.name }}</button>
    </div>
    <div class="pad">
      <div v-for="env in paneEnvs()" :key="env.name" class="panel" :data-test="`resource-env-${env.name}`">
        <table class="tbl">
          <thead><tr><th>资源</th><th>类型</th><th>地址</th><th>账户</th><th>凭据</th><th>作为 MCP</th><th>模式</th><th></th></tr></thead><tbody>
            <tr v-for="r in env.resources" :key="r.id" data-test="resource-row"><td>{{ r.name }}</td><td>{{ r.fd_kind }}</td><td class="mono">{{ r.address }}</td><td>{{ r.fd_username || '—' }}</td><td data-test="resource-credential-hint">{{ r.fd_credential_hint || '—' }}</td><td>{{ r.mcp ? '是' : '否' }}</td><td>{{ r.mode }}</td><td><button type="button" class="btn btn-sm btn-primary" :data-test="`resource-open-${r.id}`" @click="openWorkbench(env.name, r)">打开工作台</button><button v-if="r.mcp" type="button" class="btn btn-sm" :data-test="`resource-session-${r.id}`" @click="openResourceInSession(env.name, r)">在会话中打开</button><button type="button" class="btn btn-sm" :data-test="`resource-del-${r.id}`" @click="removeResourceAction(env.name, r.id)">移除</button></td></tr>
            <tr v-if="!env.resources.length"><td colspan="8">暂无资源</td></tr>
          </tbody>
        </table>
      </div>
      <p class="hint">三种打开方式：事件流里的 tool 行（点开看返回）、会话内右侧停靠面板、资源整页工作台（无需开会话）。手动打开 ≠ agent 可用。</p>
      <AppDialog :open="resourceOpen" title="登记资源" test="resource-form" @close="resourceOpen = false">
        <div class="field"><label>所属环境</label><input class="inline-input" :value="currentEnv()" disabled data-test="resource-add-env" /></div>
        <div class="field"><label>名称</label><input v-model="form.name" data-test="resource-name-input" /></div>
        <div class="field"><label>类型</label><select v-model="form.fd_kind" class="inline-input" data-test="resource-kind-input"><option v-for="kind in resourceKinds" :key="kind">{{ kind }}</option></select></div>
        <div class="field"><label>地址</label><input v-model="form.address" data-test="resource-address-input" /></div>
        <div class="field"><label>账户</label><input v-model="form.fd_username" data-test="resource-username-input" autocomplete="off" /></div>
        <div class="field"><label>密码 / 凭据引用</label><input v-model="form.fd_credential_ref" type="password" data-test="resource-credential-input" placeholder="只写不回显" autocomplete="new-password" /></div>
        <div class="field"><label>模式</label><select v-model="form.mode" class="inline-input" data-test="resource-mode-input"><option>只读</option><option>可写</option></select></div>
        <template #actions>
          <button type="button" class="btn" data-test="resource-cancel" @click="resourceOpen = false">取消</button>
          <button type="button" class="btn btn-primary" data-test="resource-save" :disabled="!form.name.trim() || !currentEnv()" @click="submitResource">登记资源</button>
        </template>
      </AppDialog>
    </div>
  </div>
</template>
