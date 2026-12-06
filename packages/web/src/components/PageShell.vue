<script setup lang="ts">
import type { PageKey } from '../page-key'
import { PAGE_KEYS, PAGE_LABELS, STAGE_LABEL } from '../page-key'
import type { NavIconName } from './NavIcon.vue'
import NavIcon from './NavIcon.vue'
import BrandMark from './BrandMark.vue'
import type { Theme } from '../theme'
import { THEMES, themeLabel } from '../theme'
import type { ConversationEvent } from '../api'
import PermissionPanel from './PermissionPanel.vue'

/** One conversation row: `label` is the `agent @ device` shape the spec asks for. */
export interface SidebarConversation {
  session_id: string
  label: string
}

interface Props {
  active: PageKey
  authenticated: boolean
  theme: Theme
  refreshDisabled?: boolean
  refreshBusy?: boolean
  /** Collapsed sidebar keeps only the icon strip; owned by App so it survives navigation. */
  collapsed?: boolean
  /** Read-only conversation list; empty means the Hub has not reported any yet. */
  conversations?: SidebarConversation[]
  /** Read-only trace view of the selected session; no remote answers are sent. */
  permissionEvents?: ConversationEvent[]
}

const props = withDefaults(defineProps<Props>(), {
  refreshDisabled: false,
  refreshBusy: false,
  collapsed: false,
  conversations: () => [],
  permissionEvents: () => [],
})

const emit = defineEmits<{
  (event: 'navigate', page: PageKey): void
  (event: 'refresh'): void
  (event: 'change-password'): void
  (event: 'logout'): void
  (event: 'set-theme', theme: Theme): void
  (event: 'toggle-sidebar'): void
  (event: 'open-session', sessionId: string): void
}>()

type NavGroup = 'projects' | 'scenes' | 'devices'

interface NavConfig {
  id: string
  icon: NavIconName
  group: NavGroup
}

/**
 * Sidebar groups, top to bottom: projects and tasks are implemented stage-1
 * destinations, the scene list and conversation rows sit in the middle, device
 * management and the theme switch are pinned to the bottom. Work enters through
 * projects/scenes, management enters through devices - the group order is that
 * rule, not styling.
 *
 * `Record<PageKey, NavConfig>` is the compile-time exhaustiveness gate: adding a
 * key to `page-key.ts` without configuring its nav entry here fails type-check
 * instead of silently dropping the item at runtime. Iterating `PAGE_KEYS` keeps
 * the single source of truth for ordering as well.
 */
const NAV_CONFIG: Record<PageKey, NavConfig> = {
  project: { id: 'fd-nav-project', icon: 'device', group: 'projects' },
  task: { id: 'fd-nav-task', icon: 'agent', group: 'projects' },
  conversation: { id: 'fd-nav-conversation', icon: 'conversation', group: 'scenes' },
  device: { id: 'fd-nav-device', icon: 'device', group: 'devices' },
  agent: { id: 'fd-nav-agent', icon: 'agent', group: 'scenes' },
  join: { id: 'fd-nav-join', icon: 'join', group: 'devices' },
}

const navItems = PAGE_KEYS.map((key) => ({ key, ...NAV_CONFIG[key] }))

function navigate(page: PageKey): void {
  emit('navigate', page)
}
</script>

<template>
  <div
    class="fd-workspace"
    :data-collapsed="props.collapsed ? 'true' : 'false'"
  >
    <header class="fd-topbar">
      <div class="fd-brand">
        <BrandMark :size="20" />
        <strong class="fd-brand__name">Foundry</strong>
        <span class="fd-stage">{{ STAGE_LABEL }}</span>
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
          id="fd-sidebar-toggle"
          class="fd-sidenav__toggle"
          type="button"
          :aria-expanded="props.collapsed ? 'false' : 'true'"
          :aria-label="props.collapsed ? '展开侧栏' : '收起侧栏'"
          @click="emit('toggle-sidebar')"
        >
          <span aria-hidden="true">{{ props.collapsed ? '»' : '«' }}</span>
        </button>
        <div
          class="fd-sidenav__group"
          data-group="projects"
        >
          <p class="fd-sidenav__title">
            项目
          </p>
          <template
            v-for="item in navItems"
            :key="item.key"
          >
            <button
              v-if="item.group === 'projects'"
              :id="item.id"
              class="fd-navitem"
              type="button"
              :class="{ 'fd-navitem--active': props.active === item.key }"
              :aria-current="props.active === item.key ? 'page' : undefined"
              :title="PAGE_LABELS[item.key]"
              @click="navigate(item.key)"
            >
              <NavIcon
                class="fd-navitem__icon"
                :name="item.icon"
              />
              <span class="fd-navitem__label">{{ PAGE_LABELS[item.key] }}</span>
            </button>
          </template>
        </div>
        <div
          class="fd-sidenav__group"
          data-group="scenes"
        >
          <p class="fd-sidenav__title">
            对话
          </p>
          <template
            v-for="item in navItems"
            :key="item.key"
          >
            <button
              v-if="item.group === 'scenes'"
              :id="item.id"
              class="fd-navitem"
              type="button"
              :class="{ 'fd-navitem--active': props.active === item.key }"
              :aria-current="props.active === item.key ? 'page' : undefined"
              :title="PAGE_LABELS[item.key]"
              @click="navigate(item.key)"
            >
              <NavIcon
                class="fd-navitem__icon"
                :name="item.icon"
              />
              <span class="fd-navitem__label">{{ PAGE_LABELS[item.key] }}</span>
            </button>
          </template>
          <p
            v-if="props.conversations.length === 0"
            class="fd-sidenav__empty"
            data-state="conversations-empty"
          >
            还没有会话
          </p>
          <ul
            v-else
            class="fd-sidenav__conversations"
            data-group="conversations"
          >
            <li
              v-for="row in props.conversations"
              :key="row.session_id"
            >
              <button
                class="fd-sidenav__conversation"
                type="button"
                :data-session-id="row.session_id"
                @click="emit('open-session', row.session_id)"
              >
                {{ row.label }}
              </button>
            </li>
          </ul>
          <div data-group="permissions">
            <PermissionPanel :events="props.permissionEvents" />
          </div>
        </div>
        <div
          class="fd-sidenav__group fd-sidenav__group--bottom"
          data-group="devices"
        >
          <p class="fd-sidenav__title">
            设备
          </p>
          <template
            v-for="item in navItems"
            :key="item.key"
          >
            <button
              v-if="item.group === 'devices'"
              :id="item.id"
              class="fd-navitem"
              type="button"
              :class="{ 'fd-navitem--active': props.active === item.key }"
              :aria-current="props.active === item.key ? 'page' : undefined"
              :title="PAGE_LABELS[item.key]"
              @click="navigate(item.key)"
            >
              <NavIcon
                class="fd-navitem__icon"
                :name="item.icon"
              />
              <span class="fd-navitem__label">{{ PAGE_LABELS[item.key] }}</span>
            </button>
          </template>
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
              :title="themeLabel(candidate)"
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
