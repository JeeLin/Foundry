<script setup lang="ts">
import type { AgentSessionView } from '../api'
import { MISSING_VALUE } from '../tool-call'

interface Props {
  open: boolean
  sessions: AgentSessionView[]
  loading: boolean
  error?: string
}

const props = withDefaults(defineProps<Props>(), {
  error: undefined,
})

const emit = defineEmits<{
  (event: 'close'): void
  (event: 'import', sessionId: string): void
}>()
</script>

<template>
  <div
    v-if="props.open"
    class="fd-dialog-backdrop"
    data-state="import-dialog"
    @keydown.esc.stop="emit('close')"
  >
    <section
      class="fd-dialog fd-dialog--import"
      role="dialog"
      aria-modal="true"
      aria-labelledby="fd-import-title"
      tabindex="-1"
    >
      <header class="fd-dialog__header">
        <h2
          id="fd-import-title"
          class="fd-dialog__title"
        >
          导入 agent 会话
        </h2>
        <button
          class="fd-button fd-button--quiet"
          type="button"
          autofocus
          data-action="close-import"
          @click="emit('close')"
        >
          关闭
        </button>
      </header>
      <p class="fd-state-line">
        仅调用 session/list 与 session/resume；不会读取 agent 私有数据库。
      </p>
      <p
        v-if="props.loading"
        class="fd-state-line"
        data-state="import-loading"
      >
        正在列出 agent 会话…
      </p>
      <p
        v-else-if="props.error"
        class="fd-error"
        role="alert"
        data-field="import-error"
      >
        {{ props.error }}
      </p>
      <p
        v-else-if="props.sessions.length === 0"
        class="fd-state-line"
        data-state="import-empty"
      >
        这个 agent 当前没有可导入的会话。
      </p>
      <table
        v-else
        class="fd-table"
        data-field="agent-sessions"
      >
        <thead>
          <tr>
            <th scope="col">
              会话 ID
            </th>
            <th scope="col">
              工作目录
            </th>
            <th scope="col">
              操作
            </th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="session in props.sessions"
            :key="session.session_id"
            :data-session-id="session.session_id"
          >
            <td>
              <code>{{ session.session_id }}</code>
            </td>
            <td>{{ session.cwd === '' ? MISSING_VALUE : session.cwd }}</td>
            <td>
              <button
                class="fd-button fd-button--quiet"
                type="button"
                data-action="import-session"
                :disabled="props.loading"
                @click="emit('import', session.session_id)"
              >
                导入
              </button>
            </td>
          </tr>
        </tbody>
      </table>
    </section>
  </div>
</template>

<style scoped>
.fd-dialog-backdrop {
  position: fixed;
  inset: 0;
  z-index: 20;
  display: grid;
  place-items: center;
  padding: var(--fd-space-4);
  background: rgba(0, 0, 0, 0.6);
}

.fd-dialog {
  max-height: 80vh;
  overflow: auto;
  border: var(--fd-border-width) solid var(--fd-border-strong);
  border-radius: var(--fd-radius);
  background: var(--fd-surface-raised);
  box-shadow: var(--fd-shadow-raised);
  padding: var(--fd-space-4);
}

.fd-dialog--import {
  width: min(52rem, 94vw);
}

.fd-dialog__header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--fd-space-3);
}

.fd-dialog__title {
  font-size: var(--fd-font-lg);
}

.fd-table td:first-child {
  white-space: nowrap;
}
</style>
