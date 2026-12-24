<script setup lang="ts">
import { injectApp } from '../app-context'

const { environments, show } = injectApp()
</script>

<template>
  <div class="view-inner" data-test="view-workbench">
    <div class="page-head"><h1>资源工作台</h1><span class="sub">不经过对话也能直接查库、连终端；执行结果不自动进会话</span><span class="sp"></span><button type="button" class="btn btn-sm" data-test="workbench-back" @click="show('resources')">返回资源列表</button></div>
    <div class="pad">
      <div class="panel">
        <h2>可用资源</h2>
        <div class="tag-row"><span class="t">在会话详情中点击「打开资源面板」可停靠 SQL / SSH 面板；此处为独立工作台入口。</span></div>
        <div v-for="env in environments" :key="env.name" class="tag-row"><span class="tag-name">{{ env.name }}</span><span>{{ env.resources.map((r) => r.name).join(' · ') || '暂无资源' }}</span></div>
      </div>
    </div>
  </div>
</template>
