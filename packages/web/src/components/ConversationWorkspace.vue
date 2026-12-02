<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { ConversationEvent } from '../api'
import ToolCallCard from './ToolCallCard.vue'

interface Props {
  /** Absent = no session picked yet, so the workspace shows the empty guide. */
  sessionId?: string
  /** `agent @ device` label for the session header. */
  sessionLabel?: string
  events: ConversationEvent[]
  loading: boolean
  error?: string
  /** Sending is inert until a real session transport exists (later milestone). */
  sendable?: boolean
}

const props = withDefaults(defineProps<Props>(), {
  sessionId: undefined,
  sessionLabel: undefined,
  error: undefined,
  sendable: false,
})

const emit = defineEmits<{
  (event: 'retry'): void
  (event: 'browse-agents'): void
  (event: 'send', text: string): void
}>()

const draft = ref('')

/**
 * The parent owns the transport. It acknowledges an accepted send by growing
 * `events`, which is the only moment the draft may be dropped — a rejected
 * send keeps the text so nothing typed is ever lost.
 */
watch(
  () => props.events.length,
  () => {
    draft.value = ''
  },
)

const canSend = computed(() => draft.value.trim() !== '' && props.sendable)

function submit(): void {
  if (!canSend.value) {
    return
  }
  emit('send', draft.value)
}

/**
 * `Enter` sends and `Shift+Enter` inserts a newline. IME composition must not
 * be interrupted, so a composing keystroke is left to the input method.
 */
function onKeydown(event: KeyboardEvent): void {
  if (event.key !== 'Enter' || event.shiftKey || event.isComposing) {
    return
  }
  event.preventDefault()
  submit()
}
</script>

<template>
  <section
    class="fd-page fd-page--conversation"
    data-page="conversation-workspace"
  >
    <header class="fd-page__header">
      <h2 class="fd-page__title">
        对话
      </h2>
      <p
        v-if="props.sessionId"
        class="fd-conversation__session"
        data-field="session-label"
      >
        {{ props.sessionLabel ?? props.sessionId }}
      </p>
      <p
        v-else
        class="fd-state-line"
      >
        还没有选择会话
      </p>
    </header>

    <template v-if="props.sessionId">
      <p
        v-if="props.loading"
        class="fd-state-line"
        data-state="loading"
      >
        正在读取事件…
      </p>
      <div
        v-else-if="props.error"
        class="fd-error-block"
      >
        <span class="fd-error">{{ props.error }}</span>
        <button
          class="fd-button fd-button--quiet"
          type="button"
          @click="emit('retry')"
        >
          重试
        </button>
      </div>
      <div
        v-else-if="props.events.length === 0"
        class="fd-empty"
        data-state="empty-events"
      >
        <p class="fd-empty__title">
          这个会话还没有事件
        </p>
        <p>agent 还没有开始工作。</p>
      </div>
      <ol
        v-else
        class="fd-conversation__stream"
      >
        <li
          v-for="event in props.events"
          :key="event.seq"
          class="fd-conversation__event"
          :data-kind="event.kind"
        >
          <ToolCallCard
            v-if="event.tool_call !== null"
            :call="event.tool_call"
          />
          <p
            v-else-if="event.kind === 'agent_message' || event.kind === 'user_message'"
            class="fd-conversation__text"
          >
            {{ event.text }}
          </p>
          <p
            v-else
            class="fd-conversation__unknown"
            :data-kind="event.kind"
          >
            未渲染事件（{{ event.kind }}）
          </p>
        </li>
      </ol>

      <form
        class="fd-conversation__composer"
        @submit.prevent="submit"
      >
        <label
          class="fd-visually-hidden"
          for="fd-conversation-input"
        >发送给 agent 的消息</label>
        <textarea
          id="fd-conversation-input"
          v-model="draft"
          class="fd-conversation__input"
          rows="3"
          placeholder="Enter 发送，Shift+Enter 换行"
          @keydown="onKeydown"
        />
        <div class="fd-conversation__actions">
          <p
            v-if="!props.sendable"
            class="fd-state-line"
          >
            会话发送将在后续里程碑开放
          </p>
          <button
            class="fd-button"
            type="submit"
            :disabled="!canSend"
          >
            发送
          </button>
        </div>
      </form>
    </template>

    <div
      v-else
      class="fd-empty"
      data-state="no-session"
    >
      <p class="fd-empty__title">
        还没有会话
      </p>
      <p>先去设备概览选一个能用的 agent，再进入对话。</p>
      <button
        class="fd-button"
        type="button"
        @click="emit('browse-agents')"
      >
        去设备概览
      </button>
    </div>
  </section>
</template>
