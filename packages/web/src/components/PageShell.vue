<script setup lang="ts">
import type { PageKey } from '../page-key'
import { PAGE_LABELS } from '../page-key'
import type { Theme } from '../theme'
import { THEMES, themeLabel } from '../theme'

interface Props {
  active: PageKey
  authenticated: boolean
  theme: Theme
  refreshDisabled?: boolean
  refreshBusy?: boolean
}

const props = defineProps<Props>()

const emit = defineEmits<{
  (event: 'navigate', page: PageKey): void
  (event: 'refresh'): void
  (event: 'change-password'): void
  (event: 'logout'): void
  (event: 'set-theme', theme: Theme): void
}>()

/**
 * Sidebar groups, top to bottom: projects (v0.7+) are out of scope for now, so
 * the scene list itself sits in the "conversation" slot; device management is
 * pinned to the bottom with settings, matching the rule that work enters through
 * scenes and management enters through devices.
 */
const conversationItems: Array<{ key: PageKey, id: string }> = [
  { key: 'conversation', id: 'fd-nav-conversation' },
  { key: 'agent', id: 'fd-nav-agent' },
]

const deviceItems: Array<{ key: PageKey, id: string }> = [
  { key: 'device', id: 'fd-nav-device' },
  { key: 'join', id: 'fd-nav-join' },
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
        <div
          class="fd-sidenav__group"
          data-group="scenes"
        >
          <p class="fd-sidenav__title">
            对话
          </p>
          <button
            v-for="item in conversationItems"
            :id="item.id"
            :key="item.key"
            class="fd-navitem"
            type="button"
            :class="{ 'fd-navitem--active': props.active === item.key }"
            :aria-current="props.active === item.key ? 'page' : undefined"
            @click="navigate(item.key)"
          >
            {{ PAGE_LABELS[item.key] }}
          </button>
        </div>
        <div
          class="fd-sidenav__group fd-sidenav__group--bottom"
          data-group="devices"
        >
          <p class="fd-sidenav__title">
            设备
          </p>
          <button
            v-for="item in deviceItems"
            :id="item.id"
            :key="item.key"
            class="fd-navitem"
            type="button"
            :class="{ 'fd-navitem--active': props.active === item.key }"
            :aria-current="props.active === item.key ? 'page' : undefined"
            @click="navigate(item.key)"
          >
            {{ PAGE_LABELS[item.key] }}
          </button>
          <div
            class="fd-themes"
            role="group"
            aria-label="主题"
          >
            <button
              v-for="candidate in THEMES"
              :id="`fd-theme-${candidate}`"
              :key="candidate"
              class="fd-themes__option"
              type="button"
              :aria-pressed="props.theme === candidate ? 'true' : 'false'"
              @click="emit('set-theme', candidate)"
            >
              {{ themeLabel(candidate) }}
            </button>
          </div>
        </div>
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
