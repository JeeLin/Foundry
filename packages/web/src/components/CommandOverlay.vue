<script setup lang="ts">
import { injectApp } from '../app-context'

const { railOpen, commandOpen, commandText, commandItems, runCommand, show } = injectApp()
</script>

<template>
  <div v-if="railOpen" class="scrim" data-test="drawer-scrim" @click="railOpen = false"></div>
  <div class="mobile-topbar" data-test="mobile-topbar">
    <button class="mobile-rail-button" data-test="open-drawer" @click="railOpen = !railOpen">{{ railOpen ? '×' : '☰' }}</button>
    <button data-test="mobile-quick-search" @click="commandOpen = true; railOpen = false">搜索</button>
    <button data-test="mobile-quick-environments" @click="show('environments'); railOpen = false">环境</button>
    <button data-test="mobile-quick-projects" @click="show('projects'); railOpen = false">项目</button>
    <button data-test="mobile-quick-sessions" @click="show('sessions'); railOpen = false">会话</button>
    <button data-test="mobile-quick-notifications" @click="show('notifications'); railOpen = false">通知</button>
  </div>
  <div v-if="commandOpen" class="cmd-wrap">
    <div class="cmd-panel on" data-test="command-dialog">
      <div class="cmd-search"><span>›</span><input v-model="commandText" data-test="command-input" placeholder="跳项目 / 找任务 / 开资源 / 新建" autocomplete="off" /><kbd>Esc</kbd></div>
      <div class="cmd-list">
        <div v-if="commandItems().length" class="cmd-section-title">跳转 / 任务</div>
        <p v-else class="cmd-empty" data-test="command-empty">没有匹配的命令或任务</p>
        <button v-for="item in commandItems()" :key="item.key" class="cmd-row" :data-test="`command-${item.key}`" @click="runCommand(item)"><span class="cmd-main">{{ item.main }}</span><span v-if="item.sub" class="cmd-sub">{{ item.sub }}</span><span v-if="item.keyHint" class="key">{{ item.keyHint }}</span></button>
      </div>
    </div>
  </div>
</template>
