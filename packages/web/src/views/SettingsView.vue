<script setup lang="ts">
import { ref } from 'vue'
import { injectApp } from '../app-context'
import AppDialog from '../components/AppDialog.vue'
import type { Preference } from '../api'

const { settings, environments, setDefaultEnvironment, renewOpen, logout, toggleTheme, preferences, savePreferenceAction, deletePreferenceAction } = injectApp()
const prefText = ref('')
const prefTag = ref('')
const prefOpen = ref(false)
const prefEditId = ref<number | undefined>(undefined)

function openPref(pref?: Preference) {
  prefEditId.value = pref?.id
  prefTag.value = pref?.tag ?? ''
  prefText.value = pref?.text ?? ''
  prefOpen.value = true
}

async function savePref() {
  if (await savePreferenceAction(prefTag.value, prefText.value, prefEditId.value)) {
    prefOpen.value = false
    prefText.value = ''
    prefTag.value = ''
    prefEditId.value = undefined
  }
}
</script>

<template>
  <div class="view-inner" data-test="view-settings">
    <div class="page-head"><h1>设置</h1><span class="sub">默认环境、用户偏好、会话默认、登录与节点</span><span class="sp"></span><button type="button" class="btn btn-sm" data-test="theme-toggle" @click="toggleTheme">切换深浅色</button></div>
    <div class="pad">
      <div class="panel">
        <h2>默认环境</h2>
        <p class="desc">没有项目的新会话落在这里。只有一个环境时无需设置。</p>
        <select class="inline-input" data-test="default-env-select" :value="settings.default_environment" @change="setDefaultEnvironment(($event.target as HTMLSelectElement).value)">
          <option value="">未设置</option>
          <option v-for="env in environments" :key="env.name" :value="env.name">{{ env.name }}</option>
        </select>
      </div>
      <div class="panel">
        <div class="panel-head"><h2>用户偏好</h2><span class="sp"></span><button type="button" class="btn btn-sm" data-test="pref-new" @click="openPref()">＋ 添加偏好</button></div>
        <p class="desc">短句、可读、可编辑；会话开始时带上相关条目。</p>
        <div v-for="p in preferences" :key="p.id" class="tag-row" data-test="pref-row">
          <span class="chip accent">{{ p.tag || '通用' }}</span><span class="t">{{ p.text }}</span><span class="sp"></span>
          <button type="button" class="btn btn-sm" :data-test="`pref-edit-${p.id}`" @click="openPref(p)">编辑</button>
          <button type="button" class="btn btn-sm" :data-test="`pref-del-${p.id}`" @click="deletePreferenceAction(p.id)">删除</button>
        </div>
      </div>
      <div class="panel">
        <h2>会话默认</h2>
        <p class="desc">默认权限是「需要批准」，并记住上次的 Agent（{{ settings.last_choices.agent || '—' }}）/ 模型（{{ settings.last_choices.model || '—' }}）/ 项目（{{ settings.last_choices.project_id || '—' }}）/ 节点（{{ settings.last_choices.node || '自动' }}）。</p>
      </div>
      <AppDialog :open="prefOpen" :title="prefEditId ? '编辑偏好' : '添加偏好'" test="pref-form" @close="prefOpen = false">
        <div class="field"><label>标签（可选）</label><input v-model="prefTag" class="inline-input" data-test="pref-tag-input" placeholder="标签" /></div>
        <div class="field"><label>偏好</label><input v-model="prefText" class="inline-input" data-test="pref-text-input" placeholder="例如：提交信息用英文 ASCII" /></div>
        <template #actions>
          <button type="button" class="btn" data-test="pref-cancel" @click="prefOpen = false">取消</button>
          <button type="button" class="btn btn-primary" :data-test="prefEditId ? `pref-save-${prefEditId}` : 'pref-add'" :disabled="!prefText.trim()" @click="savePref">{{ prefEditId ? '保存偏好' : '添加偏好' }}</button>
        </template>
      </AppDialog>
      <div class="panel">
        <h2>登录与节点</h2>
        <table class="tbl"><thead><tr><th>入口</th><th>方式</th></tr></thead><tbody><tr><td>Web（本页）</td><td>管理密码 + cookie</td></tr><tr><td>节点</td><td>密钥对 + 指纹；准入令牌绑环境</td></tr></tbody></table>
        <div class="sel-row"><button type="button" class="btn btn-sm" data-test="settings-renew" @click="renewOpen = true">立即续期</button><button type="button" class="btn btn-sm" data-test="settings-logout" @click="logout">退出登录</button></div>
      </div>
    </div>
  </div>
</template>
