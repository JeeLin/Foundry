<script setup lang="ts">
import { injectApp } from '../app-context'

const { commandOpen, commandText, commandItems, shortcutsOpen } = injectApp()
</script>

<template>
  <div v-if="commandOpen" class="cmd-scrim" data-test="command-scrim" @click.self="commandOpen = false">
    <section class="cmd-dialog" data-test="command-dialog" role="dialog" aria-label="命令面板">
      <input v-model="commandText" class="cmd-input" placeholder="跳转页面 / 打开会话…" data-test="command-input" />
      <div class="cmd-list">
        <button v-for="item in commandItems" :key="item.key" type="button" class="cmd-item" :data-test="`command-${item.key}`" @click="item.run(); commandOpen = false">{{ item.label }}</button>
        <p v-if="!commandItems.length" class="hint" data-test="command-empty">没有匹配项</p>
      </div>
    </section>
  </div>
  <div v-if="shortcutsOpen" class="cmd-scrim" data-test="shortcuts-scrim" @click.self="shortcutsOpen = false">
    <section class="cmd-dialog" role="dialog" aria-label="快捷键">
      <p class="cmd-item">Ctrl+K 命令面板 · ? 快捷键 · Esc 关闭浮层</p>
      <p class="cmd-item">E 环境 · g c 新对话 · g i 收件箱 · g p 项目 · g e 环境 · g n 节点 · g t Git 平台</p>
    </section>
  </div>
</template>
