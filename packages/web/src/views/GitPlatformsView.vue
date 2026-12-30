<script setup lang="ts">
import { computed, reactive, ref } from 'vue'
import { injectApp } from '../app-context'
import AppDialog from '../components/AppDialog.vue'
import { copyText } from '../clipboard'
import type { GitPlatform, OAuthSetup } from '../api'

const { gitPlatforms, startGitOAuthAction, saveGitPlatformAction, deleteGitPlatformAction, toast } = injectApp()
const editingId = ref('')
const confirmDeleteId = ref('')
const formOpen = ref(false)
const formError = ref('')
const oauthBusy = ref(false)
const oauthSetup = ref<OAuthSetup | null>(null)
const oauthOpen = ref(false)
const form = reactive({ name: '', kind: 'github', base_url: '', clone_protocol: 'https', credential: '' })
const defaultBaseUrl = computed(() => (form.kind === 'github' ? 'https://github.com' : 'https://gitlab.com'))
const providerLabel = computed(() => (form.kind === 'github' ? 'GitHub' : 'GitLab'))

function resetForm(): void {
  editingId.value = ''
  form.name = ''
  form.kind = 'github'
  form.base_url = 'https://github.com'
  form.clone_protocol = 'https'
  form.credential = ''
  formError.value = ''
  oauthBusy.value = false
  oauthSetup.value = null
  oauthOpen.value = false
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

function onKindChange(): void {
  if (!form.base_url || form.base_url === 'https://github.com' || form.base_url === 'https://gitlab.com') {
    form.base_url = defaultBaseUrl.value
  }
}

async function startOAuth(): Promise<void> {
  if (!form.name.trim()) {
    formError.value = '请先填写平台名称'
    return
  }
  formError.value = ''
  oauthBusy.value = true
  const result = await startGitOAuthAction({
    name: form.name.trim(),
    kind: form.kind,
    base_url: form.base_url.trim() || defaultBaseUrl.value,
    clone_protocol: form.clone_protocol,
  })
  oauthBusy.value = false
  if (!result) return
  if (result.setup) {
    oauthSetup.value = result.setup
    oauthOpen.value = true
    return
  }
  window.location.href = result.authorize_url
}

function closeOAuth(): void {
  oauthOpen.value = false
  oauthSetup.value = null
}

async function copyOAuthText(text: string): Promise<void> {
  toast((await copyText(text)) ? '已复制' : '复制失败，请手动选择复制')
}

async function submit(): Promise<void> {
  if (!form.name.trim()) {
    formError.value = '请填写平台名称'
    return
  }
  formError.value = ''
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
    <div class="page-head"><h1>Git 平台</h1><span class="sub">GitHub / GitLab 实例与 Token；支持官方 OAuth 跳转接入，Token 加密存储，只回显掩码</span><span class="sp"></span><button type="button" class="btn btn-sm" data-test="git-platform-new" @click="edit()">＋ 新建 Git 平台</button></div>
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
          <div class="field"><label>类型</label><select v-model="form.kind" data-test="git-platform-kind-select" @change="onKindChange"><option value="github">github</option><option value="gitlab">gitlab</option></select></div>
          <div class="field"><label>Base URL</label><input v-model="form.base_url" data-test="git-platform-base-url-input" :placeholder="defaultBaseUrl" /></div>
          <div class="field"><label>克隆协议</label><select v-model="form.clone_protocol" data-test="git-platform-protocol-select"><option value="https">https</option><option value="ssh">ssh</option></select></div>
          <div v-if="!editingId" class="field" style="grid-column:1/-1">
            <label>官方授权接入</label>
            <div class="sel-row">
              <button type="button" class="btn btn-primary btn-sm" data-test="git-oauth-start" :disabled="oauthBusy" @click="startOAuth">
                {{ oauthBusy ? '正在准备…' : `跳转到 ${providerLabel} 授权` }}
              </button>
              <span class="hint">跳转到 {{ providerLabel }} 官方授权页，完成后自动创建平台并加密保存 Token。</span>
            </div>
          </div>
          <div class="field" style="grid-column:1/-1"><label>{{ editingId ? '更新 Token（留空表示不修改；只写不回显）' : '或手动填写 Token（高级；只写不回显）' }}</label><input v-model="form.credential" type="password" autocomplete="off" data-test="git-platform-credential-input" /></div>
        </div>
        <p v-if="formError" class="err" data-test="git-platform-form-error">{{ formError }}</p>
        <p class="hint" data-test="git-platform-token-help">平台用于建 PR/MR、查询合并状态与 issue 同步；OAuth 或 Token 都只加密保存在 Hub，不进节点环境变量，不写 .git/config。官方 OAuth 需要 Hub 配置对应平台的 client id / secret。</p>
        <template #actions>
          <button type="button" class="btn" data-test="git-platform-cancel" @click="resetForm">取消</button>
          <button type="button" class="btn btn-primary" data-test="git-platform-save" @click="submit">保存平台</button>
        </template>
      </AppDialog>
      <AppDialog :open="oauthOpen" :title="oauthSetup ? `配置 ${oauthSetup.label} OAuth App` : '配置 OAuth App'" test="git-oauth-setup" @close="closeOAuth">
        <template v-if="oauthSetup">
          <p class="hint" data-test="git-oauth-setup-message">{{ oauthSetup.message }}</p>
          <div class="field">
            <label>回调地址（Callback URL）</label>
            <div class="sel-row">
              <input class="inline-input mono" readonly :value="oauthSetup.callback_url" data-test="git-oauth-callback" />
              <button type="button" class="btn btn-sm" data-test="git-oauth-copy-callback" @click="copyOAuthText(oauthSetup.callback_url)">复制</button>
            </div>
          </div>
          <div class="field">
            <label>环境变量</label>
            <div class="sel-row">
              <input class="inline-input mono" readonly :value="`${oauthSetup.env_id}=... ${oauthSetup.env_secret}=...`" data-test="git-oauth-env" />
              <button type="button" class="btn btn-sm" data-test="git-oauth-copy-env" @click="copyOAuthText(`${oauthSetup.env_id}=... ${oauthSetup.env_secret}=...`)">复制</button>
            </div>
          </div>
          <p class="hint"><a :href="oauthSetup.create_url" target="_blank" rel="noreferrer" data-test="git-oauth-create-link">前往 {{ oauthSetup.label }} 创建 OAuth App ↗</a></p>
        </template>
        <template #actions>
          <button type="button" class="btn" data-test="git-oauth-close" @click="closeOAuth">稍后再配</button>
          <button type="button" class="btn btn-primary" data-test="git-oauth-retry" :disabled="oauthBusy" @click="startOAuth">已配置，重试</button>
        </template>
      </AppDialog>
    </div>
  </div>
</template>
