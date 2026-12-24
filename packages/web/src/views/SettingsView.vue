<script setup lang="ts">
import { reactive, ref } from 'vue'
import { injectApp } from '../app-context'

const { settings, environments, setDefaultEnvironment, renewOpen, logout, toggleTheme, preferences, savePreferenceAction, deletePreferenceAction, approvalRules } = injectApp()
const prefText = ref('')
const prefTag = ref('')
const prefEdit = reactive<Record<number, string>>({})

async function addPref() {
  if (await savePreferenceAction(prefTag.value, prefText.value)) {
    prefText.value = ''
    prefTag.value = ''
  }
}
</script>

<template>
  <div class="view-inner" data-test="view-settings">
    <div class="page-head"><h1>设置</h1><span class="sub">默认环境、用户偏好、权限默认与登录状态</span><span class="sp"></span><button type="button" class="btn btn-sm" data-test="theme-toggle" @click="toggleTheme">切换深浅色</button></div>
    <div class="pad">
      <div class="panel">
        <h2>默认环境</h2>
        <p class="desc">不贴标签的新会话落在这里。只有一个环境时无需设置。</p>
        <select class="inline-input" data-test="default-env-select" :value="settings.default_environment" @change="setDefaultEnvironment(($event.target as HTMLSelectElement).value)">
          <option value="">未设置</option>
          <option v-for="env in environments" :key="env.name" :value="env.name">{{ env.name }}</option>
        </select>
      </div>
      <div class="panel">
        <h2>用户偏好</h2>
        <p class="desc">短句、可读、可编辑；会话开始时带上相关条目。</p>
        <div v-for="p in preferences" :key="p.id" class="tag-row" data-test="pref-row">
          <template v-if="prefEdit[p.id] === undefined"><span class="chip accent">{{ p.tag || '通用' }}</span><span class="t">{{ p.text }}</span><span class="sp"></span><button type="button" class="btn btn-sm" :data-test="`pref-edit-${p.id}`" @click="prefEdit[p.id] = p.text">编辑</button></template>
          <template v-else><input v-model="prefEdit[p.id]" class="inline-input" /><span class="sp"></span><button type="button" class="btn btn-sm" :data-test="`pref-save-${p.id}`" @click="savePreferenceAction(p.tag, prefEdit[p.id] ?? '', p.id).then((ok) => { if (ok) delete prefEdit[p.id] })">保存</button></template>
          <button type="button" class="btn btn-sm" :data-test="`pref-del-${p.id}`" @click="deletePreferenceAction(p.id)">删除</button>
        </div>
        <div class="sel-row">
          <input v-model="prefTag" class="inline-input narrow" data-test="pref-tag-input" placeholder="标签（可选）" />
          <input v-model="prefText" class="inline-input" data-test="pref-text-input" placeholder="例如：提交信息用英文 ASCII" />
          <button type="button" class="btn btn-sm" data-test="pref-add" :disabled="!prefText.trim()" @click="addPref">添加偏好</button>
        </div>
      </div>
      <div class="panel">
        <h2>会话默认</h2>
        <p class="desc">默认权限是「需要批准」，并记住上次的 Agent（{{ settings.last_choices.agent || '—' }}）/ 模型（{{ settings.last_choices.model || '—' }}）/ 标签（{{ settings.last_choices.tag || '—' }}）/ 节点（{{ settings.last_choices.node || '自动' }}）。</p>
      </div>
      <div class="panel">
        <h2>环境批准规则</h2>
        <table class="tbl">
          <thead><tr><th>环境</th><th>动作</th><th>条件</th><th>启用</th></tr></thead><tbody>
            <tr v-for="rule in approvalRules" :key="rule.id" data-test="rule-row"><td>{{ rule.environment }}</td><td>{{ rule.action }}</td><td>{{ rule.condition || '—' }}</td><td>{{ rule.enabled ? '是' : '否' }}</td></tr>
            <tr v-if="!approvalRules.length"><td colspan="4">暂无批准规则</td></tr>
          </tbody>
        </table>
      </div>
      <div class="panel">
        <h2>登录与节点</h2>
        <table class="tbl"><thead><tr><th>入口</th><th>方式</th></tr></thead><tbody><tr><td>Web（本页）</td><td>管理密码 + cookie</td></tr><tr><td>节点</td><td>密钥对 + 指纹；准入令牌绑环境</td></tr></tbody></table>
        <div class="sel-row"><button type="button" class="btn btn-sm" data-test="settings-renew" @click="renewOpen = true">立即续期</button><button type="button" class="btn btn-sm" data-test="settings-logout" @click="logout">退出登录</button></div>
      </div>
    </div>
  </div>
</template>
