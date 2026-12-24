<script setup lang="ts">
import { injectApp } from '../app-context'

const { message, toastVisible, toastKind } = injectApp()
</script>

<template>
  <div v-if="message && toastVisible" class="toast on" :class="{ err: toastKind === 'error' }" data-test="toast" :role="toastKind === 'error' ? 'alert' : 'status'">{{ message }}</div>
</template>
