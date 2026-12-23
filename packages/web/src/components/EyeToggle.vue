<script setup lang="ts">
defineProps<{ visible: boolean; test: string }>()
defineEmits<{ toggle: [] }>()
</script>

<template>
  <button type="button" class="eye" :aria-label="visible ? '隐藏密码' : '显示密码'" :data-test="test" @click="$emit('toggle')">
    <svg v-if="visible" viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M3 3l18 18" /><path d="M10.6 10.6a2 2 0 0 0 2.8 2.8" /><path d="M9.4 5.3A9.7 9.7 0 0 1 12 5c5 0 9 4.5 9 7 0 1-.6 2.2-1.7 3.4M6.2 6.6C4.2 8 3 9.9 3 12c0 2.5 4 7 9 7 1.4 0 2.7-.4 3.9-1" /></svg>
    <svg v-else viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12c0-2.5 4-7 9-7s9 4.5 9 7-4 7-9 7-9-4.5-9-7z" /><circle cx="12" cy="12" r="2.6" /></svg>
  </button>
</template>
