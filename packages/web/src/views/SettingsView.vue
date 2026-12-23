<script setup lang="ts">
import { injectApp } from '../app-context'

const { renewOpen, setTheme, show } = injectApp()
</script>

<template>
  <div class="page-head"><h2>设置</h2><span>登录状态 / 节点准入 / 主题</span></div>
  <div class="panel"><h3>登录状态</h3><p>Web 会话有效 · token 剩余 14:32</p><button data-test="simulate-expired" @click="renewOpen = true">模拟 token 过期</button></div>
  <div class="panel"><h3>主题</h3><button data-test="theme-dark" @click="setTheme('dark')">dark</button><button data-test="theme-eye" @click="setTheme('eye')">eye</button><button data-test="theme-light" @click="setTheme('light')">light</button></div>
  <div class="panel"><h3>节点准入</h3><p>节点使用一次性准入令牌主动外联接入；令牌在环境页生成和撤销。</p><button data-test="settings-admission" @click="show('environments')">去环境页管理准入令牌</button></div>
</template>
