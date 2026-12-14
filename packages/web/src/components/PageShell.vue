<script setup lang="ts">
import BrandMark from './BrandMark.vue'
import NavIcon from './NavIcon.vue'
import { PAGE_KEYS, PAGE_LABELS, PAGE_SHORTCUTS, type PageKey } from '../page-key'
import { nextTheme, type Theme } from '../theme'

const props = defineProps<{
  active: PageKey
  authenticated: boolean
  theme: Theme
  refreshDisabled?: boolean
  refreshBusy?: boolean
}>()

const emit = defineEmits<{
  (event: 'navigate', page: PageKey): void
  (event: 'open-new-session'): void
  (event: 'refresh'): void
  (event: 'change-password'): void
  (event: 'logout'): void
  (event: 'set-theme', theme: Theme): void
  (event: 'open-help'): void
  (event: 'focus-search'): void
}>()

/** Reverse lookup so each rail row can show its own `g x` keyhint. */
const SHORTCUT_BY_PAGE: Record<PageKey, string> = Object.fromEntries(
  Object.entries(PAGE_SHORTCUTS).map(([key, page]) => [page, key]),
) as Record<PageKey, string>

const NAV = PAGE_KEYS.map((key) => ({
  key,
  label: PAGE_LABELS[key],
  hint: `g ${SHORTCUT_BY_PAGE[key]}`,
  icon: key === 'home' ? 'home' as const : key === 'project' ? 'conversation' as const : 'agent' as const,
}))

function isActive(page: PageKey): boolean {
  return props.active === page
}

/**
 * The rail search box is a placeholder jump target (DESIGN.md §2): Enter
 * leaves the rail and lands on the home prompt. App owns the navigation;
 * the shell only reports the intent, same as its other emits.
 */
function onSearchKeydown(event: KeyboardEvent): void {
  if (event.key === 'Enter') {
    event.preventDefault()
    emit('focus-search')
  }
}

function onHelpClick(): void {
  emit('open-help')
}

function onThemeToggleClick(): void {
  emit('set-theme', nextTheme(props.theme))
}
</script>

<template>
  <div class="fd-app">
    <aside
      class="fd-siderail"
      data-testid="siderail"
    >
      <span class="fd-siderail__brand"><BrandMark />FOUNDRY</span>
      <label class="fd-siderail__search">
        <span class="fd-siderail__search-label">搜索（⌘K）</span>
        <input
          id="fd-rail-search"
          data-testid="rail-search"
          type="search"
          placeholder="派活 / 跳转…  ⌘K"
          @keydown="onSearchKeydown"
        >
      </label>
      <nav
        class="fd-siderail__nav"
        aria-label="主导航"
      >
        <a
          v-for="item in NAV"
          :id="`fd-nav-${item.key}`"
          :key="item.key"
          href="#"
          class="fd-siderail__nav-link"
          :class="{ 'is-active': isActive(item.key) }"
          :aria-current="isActive(item.key) ? 'page' : undefined"
          :data-testid="`nav-${item.key}`"
          @click.prevent="emit('navigate', item.key)"
        >
          <NavIcon :name="item.icon" />
          <span class="fd-siderail__nav-label">{{ item.label }}</span>
          <kbd class="fd-siderail__keyhint">{{ item.hint }}</kbd>
        </a>
      </nav>
      <div class="fd-siderail__footer">
        <a
          id="fd-nav-conversation"
          href="#"
          class="fd-siderail__chat"
          data-testid="direct-chat"
          @click.prevent="emit('open-new-session')"
        >
          <NavIcon name="conversation" />
          <span>直接对话</span>
        </a>
        <button
          id="fd-theme-toggle"
          type="button"
          class="fd-siderail__theme-toggle"
          data-testid="theme-toggle"
          @click="onThemeToggleClick"
        >
          <NavIcon name="theme" />
          <span>切换主题</span>
        </button>
        <button
          id="fd-open-help"
          type="button"
          class="fd-siderail__help"
          data-testid="shortcuts-help"
          @click="onHelpClick"
        >
          快捷键 <kbd>?</kbd>
        </button>
      </div>
      <details
        v-if="authenticated"
        class="fd-siderail__menu"
        data-testid="siderail-menu"
      >
        <summary
          class="fd-siderail__menu-trigger"
          aria-label="更多操作"
        >
          更多
        </summary>
        <div class="fd-siderail__menu-list">
          <button
            id="fd-refresh"
            type="button"
            :disabled="refreshDisabled"
            :aria-busy="refreshBusy ? 'true' : undefined"
            @click="emit('refresh')"
          >
            {{ refreshBusy ? '刷新中…' : '刷新数据' }}
          </button>
          <button
            id="fd-change-password"
            type="button"
            @click="emit('change-password')"
          >
            修改密码
          </button>
          <button
            id="fd-logout"
            type="button"
            @click="emit('logout')"
          >
            退出登录
          </button>
        </div>
      </details>
    </aside>
    <div class="fd-app__main">
      <slot />
    </div>
  </div>
</template>
