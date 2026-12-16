<script setup lang="ts">
import BrandMark from './BrandMark.vue'
import NavIcon from './NavIcon.vue'
import { PAGE_KEYS, PAGE_LABELS, PAGE_SHORTCUTS, type PageKey } from '../page-key'
import { nextTheme, type Theme } from '../theme'
import type { ProjectView } from '../api'

export interface RailProject {
  projectId: string
  name: string
}

export interface RailSession {
  sessionId: string
  label: string
  title?: string
}

const props = withDefaults(defineProps<{
  active: PageKey
  authenticated: boolean
  theme: Theme
  refreshDisabled?: boolean
  refreshBusy?: boolean
  projects?: ProjectView[]
  selectedProjectId?: string | null
  draftSessions?: RailSession[]
  railSessions?: RailSession[]
  selectedSessionId?: string
}>(), {
  projects: () => [],
  selectedProjectId: null,
  draftSessions: () => [],
  railSessions: () => [],
  selectedSessionId: '',
})

const emit = defineEmits<{
  (event: 'navigate', page: PageKey): void
  (event: 'open-new-session'): void
  (event: 'refresh'): void
  (event: 'change-password'): void
  (event: 'logout'): void
  (event: 'set-theme', theme: Theme): void
  (event: 'open-help'): void
  (event: 'focus-search'): void
  (event: 'open-library'): void
  (event: 'select-project', projectId: string): void
  (event: 'open-draft-project'): void
  (event: 'open-session', sessionId: string): void
}>()

/** Reverse lookup so each rail row can show its own `g x` keyhint. */
const SHORTCUT_BY_PAGE: Record<PageKey, string> = Object.fromEntries(
  Object.entries(PAGE_SHORTCUTS).map(([key, page]) => [page, key]),
) as Record<PageKey, string>

const NAV = PAGE_KEYS.map((key) => ({
  key,
  label: PAGE_LABELS[key],
  hint: `g ${SHORTCUT_BY_PAGE[key]}`,
  icon: key === 'chat' ? 'conversation' as const : key === 'devices' ? 'agent' as const : 'home' as const,
}))

function isActive(page: PageKey): boolean {
  return props.active === page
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
      <button
        id="fd-rail-search"
        type="button"
        class="fd-siderail__search"
        data-testid="rail-search"
        aria-label="新建会话（快捷键 ⌘K）"
        @click="emit('focus-search')"
      >
        <span>新建会话</span>
        <kbd class="fd-siderail__keyhint">⌘K</kbd>
      </button>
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
      <section
        class="fd-siderail__projects"
        data-testid="rail-projects"
        aria-label="项目"
      >
        <h3 class="fd-siderail__section-title">
          项目
        </h3>
        <a
          v-for="project in props.projects"
          :key="project.project_id"
          href="#"
          class="fd-siderail__project-link"
          :class="{ 'is-active': props.selectedProjectId === project.project_id }"
          :aria-current="props.selectedProjectId === project.project_id ? 'page' : undefined"
          :data-project-id="project.project_id"
          @click.prevent="emit('select-project', project.project_id)"
        >
          <span class="fd-siderail__project-name">{{ project.name }}</span>
          <span
            v-if="project.has_code"
            class="fd-siderail__project-badge"
          >有代码</span>
        </a>
        <a
          href="#"
          class="fd-siderail__project-link"
          :class="{ 'is-active': props.selectedProjectId === null }"
          data-project-id="__draft__"
          @click.prevent="emit('open-draft-project')"
        >
          <span class="fd-siderail__project-name">未归入项目 / 草稿</span>
          <span
            v-if="props.draftSessions.length > 0"
            class="fd-siderail__project-badge"
          >{{ props.draftSessions.length }} 个对话待归档</span>
        </a>
      </section>
      <section
        v-if="props.railSessions.length > 0"
        class="fd-siderail__recent"
        data-testid="rail-recent-sessions"
        aria-label="最近会话"
      >
        <h3 class="fd-siderail__section-title">
          最近会话
        </h3>
        <a
          v-for="session in props.railSessions"
          :key="session.sessionId"
          href="#"
          class="fd-siderail__session-link"
          :class="{ 'is-active': props.selectedSessionId === session.sessionId }"
          :aria-current="props.selectedSessionId === session.sessionId ? 'page' : undefined"
          :data-session-id="session.sessionId"
          :title="session.title"
          @click.prevent="emit('open-session', session.sessionId)"
        >
          {{ session.label }}
        </a>
      </section>
      <div class="fd-siderail__footer">
        <a
          id="fd-nav-conversation"
          href="#"
          class="fd-siderail__chat"
          data-testid="direct-chat"
          @click.prevent="emit('open-new-session')"
        >
          <NavIcon name="conversation" />
          <span>新建会话</span>
        </a>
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
          aria-label="更多"
        >
          更多
        </summary>
        <div class="fd-siderail__menu-list">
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
            id="fd-refresh"
            type="button"
            :disabled="refreshDisabled"
            :aria-busy="refreshBusy ? 'true' : undefined"
            @click="emit('refresh')"
          >
            {{ refreshBusy ? '刷新中…' : '刷新数据' }}
          </button>
          <button
            id="fd-open-library"
            type="button"
            data-testid="open-library"
            @click="emit('open-library')"
          >
            资源库（折叠）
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
