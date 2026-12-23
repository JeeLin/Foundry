<script setup lang="ts">
import { injectApp } from '../app-context'

const { drawerOpen, commandOpen, commandText, commandItems, runCommand, show } = injectApp()
</script>

<template>
  <div v-if="drawerOpen" class="scrim" data-test="drawer-scrim" @click="drawerOpen = false"></div>
  <div class="mobile-topbar" data-test="mobile-topbar">
    <button class="mobile-rail-button" data-test="open-drawer" @click="drawerOpen = !drawerOpen">{{ drawerOpen ? '×' : '☰' }}</button>
    <button data-test="mobile-quick-environments" @click="show('environments'); drawerOpen = false">环境</button>
    <button data-test="mobile-quick-projects" @click="show('projects'); drawerOpen = false">项目</button>
    <button data-test="mobile-quick-sessions" @click="show('sessions'); drawerOpen = false">会话</button>
    <button data-test="mobile-quick-search" @click="commandOpen = true; drawerOpen = false">搜索</button>
  </div>
  <div v-if="commandOpen" class="cmd-wrap">
    <div class="cmd-panel on" data-test="command-dialog">
      <div class="cmd-search"><span>›</span><input v-model="commandText" data-test="command-input" placeholder="跳项目 / 找任务 / 开资源 / 新建" autocomplete="off" /><kbd>Esc</kbd></div>
      <div class="cmd-list">
        <div class="cmd-section-title">跳转 / 任务</div>
        <button v-for="item in commandItems()" :key="item.key" class="cmd-row" :data-test="`command-${item.key}`" @click="runCommand(item)"><span class="cmd-main">{{ item.main }}</span><span v-if="item.sub" class="cmd-sub">{{ item.sub }}</span><span v-if="item.keyHint" class="key">{{ item.keyHint }}</span></button>
      </div>
    </div>
  </div>
</template>
