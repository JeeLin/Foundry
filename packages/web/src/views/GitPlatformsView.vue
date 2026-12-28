<script setup lang="ts">
import { reactive, ref } from 'vue'
import { injectApp } from '../app-context'
import AppDialog from '../components/AppDialog.vue'
import type { GitPlatform } from '../api'

const { gitPlatforms, saveGitPlatformAction, deleteGitPlatformAction } = injectApp()
const editingId = ref('')
const confirmDeleteId = ref('')
const formOpen = ref(false)
const form = reactive({ name: '', kind: 'github', base_url: '', clone_protocol: 'https', credential: '' })

function resetForm(): void {
  editingId.value = ''
  form.name = ''
  form.kind = 'github'
  form.base_url = ''
  form.clone_protocol = 'https'
  form.credential = ''
  formOpen.value = false
}

function edit(platform?: GitPlatform): void {
  resetForm()
  if (platform) {
    editingId.value = platform.id
    form.name = platform.name
    form.kind = platform.kind
    form.base_url = platform.base_url
    form.clone_protocol = platform.clone_protocol
  }
  formOpen.value = true
}

async function submit(): Promise<void> {
  if (!form.name.trim()) return
  const ok = await saveGitPlatformAction({
    name: form.name.trim(),
    kind: form.kind,
    base_url: form.base_url.trim(),
    clone_protocol: form.clone_protocol,
    ...(form.credential ? { credential: form.credential } : {}),
  }, editingId.value)
  if (ok) resetForm()
}

async function confirmDelete(id: string): Promise<void> {
  confirmDeleteId.value = ''
  await deleteGitPlatformAction(id)
  if (editingId.value === id) resetForm()
}
</script>

<template>
  <div class="view-inner" data-test="view-git-platforms">
    <div class="page-head"><h1>Git 平台</h1><span class="sub">GitHub / GitLab 实例与 Token；Token 加密存储，只回显掩码</span><span class="sp"></span><button type="button" class="btn btn-sm" data-test="git-platform-new" @click="edit()">＋ 新建 Git 平台</button></div>
    <div class="pad">
      <div class="panel">
        <div class="panel-head"><h2>全部平台</h2></div>
        <table class="tbl tbl-top">
          <thead><tr><th>名称</th><th>类型</th><th>Base URL</th><th>克隆协议</th><th>Token</th><th></th></tr></thead>
          <tbody>
            <tr v-for="platform in gitPlatforms" :key="platform.id" :data-test="`git-platform-row-${platform.id}`">
              <td>{{ platform.name }}</td>
              <td>{{ platform.kind }}</td>
              <td class="mono">{{ platform.base_url }}</td>
              <td>{{ platform.clone_protocol }}</td>
              <td class="mono" data-test="git-platform-hint">{{ platform.credential_hint || '未设置' }}</td>
              <td>
                <template v-if="confirmDeleteId === platform.id">
                  <button type="button" class="btn btn-sm" :data-test="`git-platform-delete-confirm-${platform.id}`" @click="confirmDelete(platform.id)">确认删除</button>
                  <button type="button" class="btn btn-sm" :data-test="`git-platform-delete-cancel-${platform.id}`" @click="confirmDeleteId = ''">取消</button>
                </template>
                <template v-else>
                  <button type="button" class="btn btn-sm" :data-test="`git-platform-edit-${platform.id}`" @click="edit(platform)">编辑</button>
                  <button type="button" class="btn btn-sm" :data-test="`git-platform-delete-${platform.id}`" @click="confirmDeleteId = platform.id">删除</button>
                </template>
              </td>
            </tr>
            <tr v-if="!gitPlatforms.length"><td colspan="6">暂无 Git 平台</td></tr>
          </tbody>
        </table>
      </div>
      <AppDialog :open="formOpen" :title="editingId ? '编辑 Git 平台' : '新建 Git 平台'" test="git-platform-form" @close="resetForm">
        <div class="grid2">
          <div class="field"><label>名称</label><input v-model="form.name" data-test="git-platform-name-input" /></div>
          <div class="field"><label>类型</label><select v-model="form.kind" data-test="git-platform-kind-select"><option value="github">github</option><option value="gitlab">gitlab</option></select></div>
          <div class="field"><label>Base URL</label><input v-model="form.base_url" data-test="git-platform-base-url-input" placeholder="https://gitlab.example.com" /></div>
          <div class="field"><label>克隆协议</label><select v-model="form.clone_protocol" data-test="git-platform-protocol-select"><option value="https">https</option><option value="ssh">ssh</option></select></div>
          <div class="field"><label>Token（留空表示不修改；只写不回显）</label><input v-model="form.credential" type="password" autocomplete="off" data-test="git-platform-credential-input" /></div>
        </div>
        <p class="hint">平台用于建 PR/MR 与查询合并状态；Token 不进节点环境变量，不写 .git/config。</p>
        <template #actions>
          <button type="button" class="btn" data-test="git-platform-cancel" @click="resetForm">取消</button>
          <button type="button" class="btn btn-primary" data-test="git-platform-save" :disabled="!form.name.trim()" @click="submit">保存 Git 平台</button>
        </template>
      </AppDialog>
    </div>
  </div>
</template>
