<script setup lang="ts">
import { reactive, ref } from 'vue'
import { injectApp } from '../app-context'
import AppDialog from '../components/AppDialog.vue'

const { providers, saveProviderAction, deleteProviderAction } = injectApp()
const editing = ref<string | undefined>(undefined)
const formOpen = ref(false)
const form = reactive({ name: '', endpoint: '', default_model: '', modelsText: '', credential: '' })

function edit(provider?: { name: string; endpoint: string; default_model: string; models: string[] }) {
  editing.value = provider?.name
  form.name = provider?.name ?? ''
  form.endpoint = provider?.endpoint ?? ''
  form.default_model = provider?.default_model ?? ''
  form.modelsText = provider ? provider.models.join(', ') : ''
  form.credential = ''
  formOpen.value = true
}

function closeForm() {
  formOpen.value = false
  editing.value = undefined
}

async function submit() {
  const models = form.modelsText.split(/[,，\s]+/).filter(Boolean)
  const ok = await saveProviderAction({ name: form.name.trim(), endpoint: form.endpoint.trim(), default_model: form.default_model.trim(), models, ...(form.credential ? { credential: form.credential } : {}) }, editing.value)
  if (ok) closeForm()
}
</script>

<template>
  <div class="view-inner" data-test="view-providers">
    <div class="page-head"><h1>模型提供商</h1><span class="sub">全局目录；凭据保存在 Hub（加密），会话开始时经 ACP 交给 agent</span><span class="sp"></span><button type="button" class="btn btn-sm" data-test="provider-new" @click="edit()">＋ 添加提供商</button></div>
    <div class="pad">
      <div class="panel">
        <table class="tbl">
          <thead><tr><th>名称</th><th>端点</th><th>默认模型</th><th>模型</th><th>凭据</th><th></th></tr></thead><tbody>
            <tr v-for="p in providers" :key="p.name" data-test="provider-row"><td>{{ p.name }}</td><td class="mono">{{ p.endpoint || '—' }}</td><td>{{ p.default_model || '—' }}</td><td>{{ p.models.join(' · ') }}</td><td class="mono" data-test="provider-credential">{{ p.has_credential ? `${p.credential_hint || 'sk-…'} 已保存` : '无凭据' }}</td><td><button type="button" class="btn btn-sm" :data-test="`provider-edit-${p.name}`" @click="edit(p)">编辑</button> <button type="button" class="btn btn-sm" :data-test="`provider-del-${p.name}`" @click="deleteProviderAction(p.name)">删除</button></td></tr>
            <tr v-if="!providers.length"><td colspan="6">暂无模型提供商</td></tr>
          </tbody>
        </table>
      </div>
      <p class="hint">Foundry 不直接调用模型 API：端点、模型与凭据随会话经 ACP 交给所选 agent，API 格式（OpenAI 兼容 / Anthropic 等）由 agent 的支持范围决定。凭据不下发到不相关的节点，也不写日志、通知或审计。</p>
      <AppDialog :open="formOpen" :title="editing ? `编辑提供商 ${editing}` : '添加提供商'" test="provider-form" @close="closeForm">
        <div class="field"><label>名称</label><input v-model="form.name" data-test="provider-name-input" /></div>
        <div class="field"><label>端点</label><input v-model="form.endpoint" data-test="provider-endpoint-input" placeholder="https://api.example.com/v1" /></div>
        <div class="field"><label>默认模型</label><input v-model="form.default_model" data-test="provider-default-input" /></div>
        <div class="field"><label>模型列表（逗号分隔）</label><input v-model="form.modelsText" data-test="provider-models-input" /></div>
        <div class="field"><label>凭据（留空表示不修改；只写不回显）</label><input v-model="form.credential" type="password" data-test="provider-credential-input" autocomplete="off" /></div>
        <template #actions>
          <button type="button" class="btn" data-test="provider-cancel" @click="closeForm">取消</button>
          <button type="button" class="btn btn-primary" data-test="provider-save" :disabled="!form.name.trim()" @click="submit">保存提供商</button>
        </template>
      </AppDialog>
    </div>
  </div>
</template>
