<script setup lang="ts">
import { computed } from 'vue'
import EyeToggle from './EyeToggle.vue'
import { injectApp } from '../app-context'

const { scene, password, confirm, message, passwordVisible, submitLogin, submitSetup, guideOpen, guideDone, environments, runtimeNodes, providers } = injectApp()

const guideRows = computed(() => {
  const rows = [
    { index: 0, title: '创建第一个环境', detail: '环境是节点与资源的作用域', action: '去创建', test: 'guide-environment', done: environments.value.length > 0 },
    { index: 1, title: '接入节点', detail: '在节点页生成一次性准入令牌，fdnode 主动外联', action: '看令牌', test: 'guide-node', done: runtimeNodes.value.length > 0 },
    { index: 2, title: '配置模型提供商', detail: '凭据加密保存在 Hub，会话开始时下发给落点节点', action: '去配置', test: 'guide-provider', done: providers.value.length > 0 },
  ]
  const firstOpen = rows.findIndex((row) => !row.done)
  return rows.map((row, index) => ({ ...row, current: index === firstOpen }))
})
</script>

<template>
  <section v-if="scene === 'auth'" class="auth-screen on" data-scene="login">
    <div class="auth-card">
      <div class="auth-brand"><span class="mark">F</span>FOUNDRY</div>
      <h1>登录 Foundry</h1>
      <p class="desc">个人自托管的项目平台：主入口是对话，Agent、环境、资源都从对话按需接入。</p>
      <form class="auth-form" @submit.prevent="submitLogin">
        <div class="field"><label for="login-password">管理密码</label><div class="field-with-toggle"><input id="login-password" v-model="password" :type="passwordVisible.login ? 'text' : 'password'" data-test="login-password" placeholder="输入管理密码" autocomplete="current-password" /><EyeToggle :visible="passwordVisible.login" test="toggle-login" @toggle="passwordVisible.login = !passwordVisible.login" /></div></div>
        <p v-if="message" class="message err" data-test="auth-message">{{ message }}</p>
        <button type="submit" class="btn btn-primary auth-submit" data-test="login-submit">登录</button>
      </form>
      <div class="auth-note">会话过期后可在页面内续期；节点身份与 Web 密码互不签发。</div>
    </div>
  </section>
  <section v-else-if="scene === 'setup-password'" class="auth-screen on" data-scene="setup">
    <div class="auth-card">
      <div class="auth-brand"><span class="mark">F</span>FOUNDRY</div>
      <h1>设置管理密码</h1>
      <p class="desc">单用户 Hub，密码只保护 Web 登录；请至少 8 位。</p>
      <form class="auth-form" @submit.prevent="submitSetup">
        <div class="field"><label for="setup-password">新密码</label><div class="field-with-toggle"><input id="setup-password" v-model="password" :type="passwordVisible.setup ? 'text' : 'password'" data-test="setup-password" autocomplete="new-password" /><EyeToggle :visible="passwordVisible.setup" test="toggle-setup" @toggle="passwordVisible.setup = !passwordVisible.setup" /></div></div>
        <div class="field"><label for="setup-confirm">确认密码</label><div class="field-with-toggle"><input id="setup-confirm" v-model="confirm" :type="passwordVisible.confirm ? 'text' : 'password'" data-test="setup-confirm" autocomplete="new-password" /><EyeToggle :visible="passwordVisible.confirm" test="toggle-confirm" @toggle="passwordVisible.confirm = !passwordVisible.confirm" /></div></div>
        <p v-if="message" class="message err" data-test="setup-message">{{ message }}</p>
        <button type="submit" class="btn btn-primary auth-submit" data-test="setup-submit">创建并进入</button>
      </form>
    </div>
  </section>
  <section v-else class="auth-screen on" data-scene="setup-done">
    <div class="auth-card">
      <div class="auth-brand"><span class="mark">F</span>FOUNDRY</div>
      <h1>三步接入，开始第一段对话</h1>
      <div class="guide-list">
        <div v-for="row in guideRows" :key="row.index" class="guide-row" :class="{ current: row.current }" :data-test="`guide-row-${row.index}`">
          <div><div class="t">{{ row.title }}</div><div class="m">{{ row.detail }}</div></div><span class="sp"></span>
          <button type="button" class="btn btn-sm" :data-test="row.test" @click="guideOpen(row.index)">{{ row.done ? '已完成 · 再看看' : row.action }}</button>
        </div>
      </div>
      <div class="auth-actions"><button type="button" class="btn btn-primary" data-test="guide-later" @click="guideDone">进入 Foundry</button></div>
    </div>
  </section>
</template>
