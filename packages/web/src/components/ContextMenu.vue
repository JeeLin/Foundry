<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue'
import { injectApp } from '../app-context'
import { copyText } from '../clipboard'

const props = defineProps<{ enabled: boolean }>()
const { view, show, activeSession } = injectApp()

const visible = ref(false)
const position = ref({ left: 0, top: 0 })

function isEditable(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false
  return Boolean(target.closest('input, textarea, select, [contenteditable="true"]'))
}

function open(event: MouseEvent): void {
  if (!props.enabled) return
  if (window.getSelection()?.toString() || isEditable(event.target)) return
  event.preventDefault()
  position.value = {
    left: Math.max(0, Math.min(event.clientX, window.innerWidth - 168)),
    top: Math.max(0, Math.min(event.clientY, window.innerHeight - 122)),
  }
  visible.value = true
}

function close(): void {
  visible.value = false
}

function onKey(event: KeyboardEvent): void {
  if (event.key === 'Escape') close()
}

function backToConversation(): void {
  close()
  show('conversation')
}

async function copyAddress(): Promise<void> {
  close()
  await copyText(window.location.href)
}

function reload(): void {
  close()
  window.location.reload()
}

onMounted(() => {
  document.addEventListener('contextmenu', open)
  document.addEventListener('keydown', onKey)
  document.addEventListener('click', close)
})

onBeforeUnmount(() => {
  document.removeEventListener('contextmenu', open)
  document.removeEventListener('keydown', onKey)
  document.removeEventListener('click', close)
})
</script>

<template>
  <div v-if="visible" class="context-menu" data-test="context-menu" :style="{ left: `${position.left}px`, top: `${position.top}px` }">
    <button v-if="view !== 'conversation' && activeSession" type="button" data-test="context-back-conversation" @click="backToConversation">返回对话</button>
    <button type="button" data-test="context-copy-address" @click="copyAddress">复制页面地址</button>
    <button type="button" data-test="context-reload" @click="reload">刷新页面</button>
  </div>
</template>
