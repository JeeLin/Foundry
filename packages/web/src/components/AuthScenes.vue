<script setup lang="ts">
import { computed, ref } from 'vue'
import EyeToggle from './EyeToggle.vue'
import { injectApp } from '../app-context'

const { scene, password, confirm, message, passwordVisible, submitLogin, submitSetup, guideOpen, guideDone, environments, runtimeNodes, providers, skills, tags } = injectApp()

const guideStep = ref(0)
const guideSteps = computed(() => [
  { index: 0, title: '创建第一个环境', detail: '环境是节点与资源的作用域；节点接入时绑定一个环境', action: '去创建', test: 'guide-environment', done: environments.value.length > 0 },
  { index: 1, title: '接入节点', detail: '在节点页生成一次性准入令牌，fdnode 主动外联接入', action: '看令牌', test: 'guide-node', done: runtimeNodes.value.length > 0 },
  { index: 2, title: '配置模型提供商', detail: '凭据加密保存在 Hub，会话开始时下发给落点节点', action: '去配置', test: 'guide-provider', done: providers.value.length > 0 },
  { index: 3, title: '配置技能', detail: '技能随会话下发给 Agent，用来补充规则与做法', action: '去配置', test: 'guide-skill', done: skills.value.length > 0 },
  { index: 4, title: '创建标签', detail: '标签决定会话落到哪个环境、哪些节点，并可带默认做法', action: '去创建', test: 'guide-tag', done: tags.value.length > 0 },
  { index: 5, title: '登记资源 / MCP', detail: '给环境登记 SQL / SSH / MCP 资源，会话中可停靠打开并按需授权', action: '去登记', test: 'guide-resource', done: environments.value.some((env) => env.resources.length > 0) },
])
const currentStep = computed(() => guideSteps.value[guideStep.value] ?? guideSteps.value[0])
function nextGuideStep(): void {
  if (guideStep.value < guideSteps.value.length - 1) guideStep.value += 1
}
function prevGuideStep(): void {
  if (guideStep.value > 0) guideStep.value -= 1
}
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
      <h1>配置指南</h1>
      <div class="guide-progress" data-test="guide-progress">第 {{ guideStep + 1 }} / {{ guideSteps.length }} 步<span v-if="currentStep.done" class="chip" data-test="guide-done-chip">已完成</span></div>
      <div class="guide-page" data-test="guide-page">
        <div class="t">{{ currentStep.title }}</div>
        <div class="m">{{ currentStep.detail }}</div>
        <div class="guide-actions">
          <button type="button" class="btn btn-primary btn-sm" :data-test="currentStep.test" @click="guideOpen(currentStep.index)">{{ currentStep.done ? '已完成 · 再看看' : currentStep.action }}</button>
        </div>
      </div>
      <div class="guide-pager">
        <button type="button" class="btn btn-sm" data-test="guide-prev" :disabled="guideStep === 0" @click="prevGuideStep">上一步</button>
        <span class="sp"></span>
        <button type="button" class="btn btn-sm" data-test="guide-next" :disabled="guideStep === guideSteps.length - 1" @click="nextGuideStep">下一步</button>
      </div>
      <div class="auth-actions"><button type="button" class="btn btn-primary" data-test="guide-later" @click="guideDone">进入 Foundry</button></div>
    </div>
  </section>
</template>
