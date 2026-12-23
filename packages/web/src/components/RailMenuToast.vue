<script setup lang="ts">
import { injectApp } from '../app-context'

const { message, toastVisible, toastKind, railMenu, closeRailMenu, railMenuItems, runRailMenuAction } = injectApp()
</script>

<template>
  <div v-if="railMenu" class="ctx-scrim" data-test="rail-menu-scrim" @click="closeRailMenu" @contextmenu.prevent="closeRailMenu"></div>
  <div v-if="railMenu" class="ctx-menu on rail-context-menu" data-test="rail-context-menu" :style="{ left: `${railMenu.x}px`, top: `${railMenu.y}px` }" @click.stop>
    <button v-for="item in railMenuItems()" :key="item.key" :data-test="`rail-menu-${item.key}`" @click="runRailMenuAction(item.key)">{{ item.label }}</button>
  </div>
  <div v-if="message && toastVisible" class="toast on" :class="{ err: toastKind === 'error' }" data-test="toast" :role="toastKind === 'error' ? 'alert' : 'status'">{{ message }}</div>
</template>
