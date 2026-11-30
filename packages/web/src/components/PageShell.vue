<script setup lang="ts">
import type { PageKey } from '../page-key'

interface Props {
  active: PageKey
  authenticated: boolean
  refreshDisabled?: boolean
  refreshBusy?: boolean
}

const props = defineProps<Props>()

const emit = defineEmits<{
  (event: 'navigate', page: PageKey): void
  (event: 'refresh'): void
  (event: 'change-password'): void
  (event: 'logout'): void
}>()

const pages: Array<{ key: PageKey, label: string, id: string }> = [
  { key: 'devices', label: '设备', id: 'fd-nav-devices' },
  { key: 'agents', label: 'agent', id: 'fd-nav-agents' },
  { key: 'sessions', label: '会话', id: 'fd-nav-sessions' },
  { key: 'trace', label: '轨迹', id: 'fd-nav-trace' },
]

function navigate(page: PageKey): void {
  emit('navigate', page)
}
</script>

<template>
  <div class="fd-workspace">
    <header class="fd-topbar">
      <div class="fd-brand">
        <strong>Foundry</strong>
        <span class="fd-stage">阶段 0 · 接入与对话</span>
      </div>
      <div class="fd-actions">
        <button
          v-if="props.authenticated"
          id="fd-refresh"
          class="fd-button fd-button--quiet"
          type="button"
          :disabled="props.refreshDisabled"
          :aria-busy="props.refreshBusy ? 'true' : 'false'"
          @click="emit('refresh')"
        >
          刷新
        </button>
        <button
          v-if="props.authenticated"
          id="fd-change-password"
          class="fd-button fd-button--quiet"
          type="button"
          @click="emit('change-password')"
        >
          改密
        </button>
        <button
          v-if="props.authenticated"
          id="fd-logout"
          class="fd-button fd-button--quiet"
          type="button"
          @click="emit('logout')"
        >
          登出
        </button>
      </div>
    </header>
    <div
      v-if="props.authenticated"
      class="fd-workspace__body"
    >
      <nav
        class="fd-sidenav"
        aria-label="页面导航"
      >
        <button
          v-for="page in pages"
          :id="page.id"
          :key="page.key"
          class="fd-navitem"
          type="button"
          :class="{ 'fd-navitem--active': props.active === page.key }"
          :aria-current="props.active === page.key ? 'page' : undefined"
          @click="navigate(page.key)"
        >
          {{ page.label }}
        </button>
      </nav>
      <section class="fd-workspace__main">
        <slot />
      </section>
    </div>
    <div
      v-else
      class="fd-workspace__main"
    >
      <slot />
    </div>
  </div>
</template>
