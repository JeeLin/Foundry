<script setup lang="ts">
import { injectApp } from '../app-context'

const { scene, password, confirm, setupStep, message, passwordVisible, submitLogin, submitSetup, openGuideStep, completeGuideStep } = injectApp()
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
          <button type="button" class="eye" :aria-label="passwordVisible.login ? '隐藏密码' : '显示密码'" data-test="login-password-toggle" @click="passwordVisible.login = !passwordVisible.login">
            <svg v-if="passwordVisible.login" viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M3 3l18 18" /><path d="M10.6 10.6a2 2 0 0 0 2.8 2.8" /><path d="M9.4 5.3A9.7 9.7 0 0 1 12 5c5 0 9 4.5 9 7 0 1-.6 2.2-1.7 3.4M6.2 6.6C4.2 8 3 9.9 3 12c0 2.5 4 7 9 7 1.4 0 2.7-.4 3.9-1" /></svg>
            <svg v-else viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12c0-2.5 4-7 9-7s9 4.5 9 7-4 7-9 7-9-4.5-9-7z" /><circle cx="12" cy="12" r="2.6" /></svg>
          </button>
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
        <button type="button" class="eye" :aria-label="passwordVisible.setup ? '隐藏密码' : '显示密码'" data-test="setup-password-toggle" @click="passwordVisible.setup = !passwordVisible.setup">{{ passwordVisible.setup ? '隐藏' : '显示' }}</button>
      </div>
      <label>确认密码</label>
      <div class="field-with-toggle">
        <input v-model="confirm" :type="passwordVisible.confirm ? 'text' : 'password'" data-test="setup-confirm" placeholder="确认密码" autocomplete="new-password" />
        <button type="button" class="eye" :aria-label="passwordVisible.confirm ? '隐藏密码' : '显示密码'" data-test="setup-confirm-toggle" @click="passwordVisible.confirm = !passwordVisible.confirm">{{ passwordVisible.confirm ? '隐藏' : '显示' }}</button>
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
        <div class="guide-row" :class="{ current: setupStep === 0, done: setupStep > 0 }"><b>创建第一个环境</b><span>环境是最大管理项，资源放在环境下；当前不支持没有环境的项目</span><button data-test="guide-environment" @click="openGuideStep(0)">去创建</button></div>
        <div class="guide-row" :class="{ current: setupStep === 1, done: setupStep > 1 }"><b>创建第一个项目</b><span>项目选择可用环境；任务和通知都挂在项目下</span><button data-test="guide-project" @click="openGuideStep(1)">去创建</button></div>
        <div class="guide-row" :class="{ current: setupStep === 2, done: setupStep > 2 }"><b>接入节点</b><span>在环境页生成一次性准入令牌，节点主动外联</span><button data-test="guide-node" @click="openGuideStep(2)">看令牌</button></div>
      </div>
      <div class="auth-actions"><button data-test="guide-later" @click="openGuideStep(2)">稍后再说 · 去环境</button><button class="primary" data-test="guide-next" @click="completeGuideStep">进入工作区</button></div>
    </div>
  </section>
</template>
