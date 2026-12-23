<script setup lang="ts">
import { computed } from 'vue'
import EyeToggle from './EyeToggle.vue'
import { injectApp } from '../app-context'

const { scene, password, confirm, message, passwordVisible, submitLogin, submitSetup, openGuideStep, completeGuideStep, environments, projects, runtimeNodes } = injectApp()

const guideRows = computed(() => {
  const rows = [
    { index: 0, title: '创建第一个环境', detail: '环境是最大管理项，资源放在环境下；当前不支持没有环境的项目', action: '去创建', test: 'guide-environment', done: environments.value.length > 0 },
    { index: 1, title: '创建第一个项目', detail: '项目选择可用环境；任务和通知都挂在项目下', action: '去创建', test: 'guide-project', done: projects.value.length > 0 },
    { index: 2, title: '接入节点', detail: '在环境页生成一次性准入令牌，节点主动外联', action: '看令牌', test: 'guide-node', done: runtimeNodes.value.length > 0 },
  ]
  const current = rows.findIndex((row) => !row.done)
  return rows.map((row, index) => ({ ...row, current: index === current }))
})
</script>

<template>
  <section v-if="scene === 'auth'" class="auth-shell" data-scene="login">
    <div class="auth-card auth-card-login">
      <div class="auth-brand"><span class="auth-mark">F</span><span class="auth-wordmark">FOUNDRY</span></div>
      <div class="auth-heading">
        <h1>登录 Foundry</h1>
        <span class="auth-cursor" aria-hidden="true"></span>
      </div>
      <form class="auth-form" @submit.prevent="submitLogin">
        <label for="login-password">管理密码</label>
        <div class="field-with-toggle auth-field">
          <input id="login-password" v-model="password" :type="passwordVisible.login ? 'text' : 'password'" data-test="login-password" placeholder="输入管理密码" autocomplete="current-password" />
          <EyeToggle :visible="passwordVisible.login" test="login-password-toggle" @toggle="passwordVisible.login = !passwordVisible.login" />
        </div>
        <button class="primary auth-submit" type="button" data-test="login-submit" @click="submitLogin"><span>登录</span><span class="auth-enter"><kbd>Enter</kbd><span class="arrow">→</span></span></button>
      </form>
      <p v-if="message" class="auth-error">{{ message }}</p>
    </div>
  </section>

  <section v-else-if="scene === 'setup-password'" class="auth-shell" data-scene="setup-password">
    <div class="auth-card">
      <div class="brand-line"><span class="mark">F</span> FOUNDRY</div>
      <div class="stepper"><span class="on">1 · 设置密码</span><span>2 · 完成</span></div>
      <h1>首次启动 · 设置密码</h1>
      <p class="desc">这是 Web 管理密码。设置后即可进入工作区；节点准入令牌在环境页生成。</p>
      <label>管理密码</label>
      <div class="field-with-toggle">
        <input v-model="password" :type="passwordVisible.setup ? 'text' : 'password'" data-test="setup-password" placeholder="至少 8 位" autocomplete="new-password" />
        <EyeToggle :visible="passwordVisible.setup" test="setup-password-toggle" @toggle="passwordVisible.setup = !passwordVisible.setup" />
      </div>
      <label>确认密码</label>
      <div class="field-with-toggle">
        <input v-model="confirm" :type="passwordVisible.confirm ? 'text' : 'password'" data-test="setup-confirm" placeholder="确认密码" autocomplete="new-password" />
        <EyeToggle :visible="passwordVisible.confirm" test="setup-confirm-toggle" @toggle="passwordVisible.confirm = !passwordVisible.confirm" />
      </div>
      <button class="primary" data-test="setup-submit" @click="submitSetup">设置并继续</button>
      <p v-if="message" class="message">{{ message }}</p>
    </div>
  </section>

  <section v-else-if="scene === 'guide'" class="auth-shell" data-scene="setup-done">
    <div class="auth-card">
      <div class="brand-line"><span class="mark">F</span> FOUNDRY</div>
      <div class="stepper"><span class="on">1 · 设置密码</span><span class="on">2 · 完成</span></div>
      <h1>密码已设置</h1>
      <p class="desc">Web 管理密码已写入；当前会话已登录，不需要再去登录页。</p>
      <div class="guide-list">
        <div v-for="row in guideRows" :key="row.index" class="guide-row" :class="{ current: row.current, done: row.done }"><b>{{ row.title }}</b><span>{{ row.detail }}</span><button :data-test="row.test" @click="openGuideStep(row.index)">{{ row.action }}</button></div>
      </div>
      <div class="auth-actions"><button data-test="guide-later" @click="openGuideStep(2)">稍后再说 · 去环境</button><button class="primary" data-test="guide-next" @click="completeGuideStep">进入工作区</button></div>
    </div>
  </section>
</template>
