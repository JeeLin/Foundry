<script setup lang="ts">
import { reactive, ref } from 'vue'
import { injectApp } from '../app-context'
import { MCP_READ_ONLY } from '../model'

const { environments, environments: envList, addResourceAction, removeResourceAction, show } = injectApp()
const selectedEnv = ref('')
const form = reactive({ name: '', address: '', fd_kind: 'SQL', mcp: true, mode: MCP_READ_ONLY })

function currentEnv() {
  return selectedEnv.value || envList.value[0]?.name || ''
}

function openWorkbench() {
  show('workbench')
}
</script>

<template>
  <div class="view-inner" data-test="view-resources">
    <div class="page-head"><h1>资源 / MCP</h1><span class="sub">资源嵌在环境下；会话开始时作为可用工具下发，不自动塞进提示词</span></div>
    <div class="pad">
      <div class="panel">
        <div class="panel-head"><h2>已登记资源</h2><span class="sp"></span><select v-model="selectedEnv" class="inline-input" data-test="resource-env-filter"><option value="">全部环境</option><option v-for="env in environments" :key="env.name" :value="env.name">{{ env.name }}</option></select></div>
        <table class="tbl">
          <thead><tr><th>环境</th><th>资源</th><th>类型</th><th>地址</th><th>作为 MCP</th><th>模式</th><th></th></tr></thead><tbody>
            <template v-for="env in environments" :key="env.name">
              <tr v-for="r in (selectedEnv && selectedEnv !== env.name ? [] : env.resources)" :key="r.id" data-test="resource-row"><td>{{ env.name }}</td><td>{{ r.name }}</td><td>{{ r.fd_kind }}</td><td class="mono">{{ r.address }}</td><td>{{ r.mcp ? '是' : '否' }}</td><td>{{ r.mode }}</td><td><button type="button" class="btn btn-sm" :data-test="`resource-open-${r.id}`" @click="openWorkbench">打开工作台</button> <button type="button" class="btn btn-sm" :data-test="`resource-del-${r.id}`" @click="removeResourceAction(env.name, r.id)">移除</button></td></tr>
            </template>
          </tbody>
        </table>
      </div>
      <div class="panel">
        <h2>登记资源</h2>
        <div class="field"><label>所属环境</label><select v-model="selectedEnv" class="inline-input" data-test="resource-add-env"><option value="">默认环境</option><option v-for="env in environments" :key="env.name" :value="env.name">{{ env.name }}</option></select></div>
        <div class="field"><label>名称</label><input v-model="form.name" data-test="resource-name-input" /></div>
        <div class="field"><label>类型</label><select v-model="form.fd_kind" class="inline-input" data-test="resource-kind-input"><option>SQL</option><option>SSH</option><option>MySQL</option><option>S3</option></select></div>
        <div class="field"><label>地址</label><input v-model="form.address" data-test="resource-address-input" /></div>
        <div class="field"><label>模式</label><select v-model="form.mode" class="inline-input" data-test="resource-mode-input"><option>只读</option><option>可写</option></select></div>
        <button type="button" class="btn btn-primary btn-sm" data-test="resource-save" :disabled="!form.name.trim() || !currentEnv()" @click="addResourceAction(currentEnv(), form)">登记资源</button>
      </div>
    </div>
  </div>
</template>
