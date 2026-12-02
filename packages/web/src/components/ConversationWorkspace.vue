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
  /** Carries the id so the owner never has to guess which session failed. */
  (event: 'retry', sessionId: string): void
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
        v-else-if="props.error && props.sessionId"
        class="fd-error-block"
      >
        <span class="fd-error">{{ props.error }}</span>
        <button
          class="fd-button fd-button--quiet"
          type="button"
          @click="emit('retry', props.sessionId)"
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
      class="fd-blank"
      data-state="no-session"
    >
      <div
        class="fd-blank__mark"
        aria-hidden="true"
      >
        <svg
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          stroke-width="1.5"
          stroke-linecap="round"
          stroke-linejoin="round"
        >
          <path d="M4 5h16v11H9l-5 4V5Z" />
        </svg>
      </div>
      <h3 class="fd-blank__title">
        还没有会话
      </h3>
      <p class="fd-blank__body">
        会话由设备上的 agent 产生。接入一台设备、确认 agent 可用后，就能在这里看到对话并接着聊。
      </p>
      <ol class="fd-blank__steps">
        <li>接入一台装好 fdcli 的设备</li>
        <li>在设备概览确认有一个可用的 agent</li>
        <li>回到这里选择会话开始对话</li>
      </ol>
      <button
        class="fd-button fd-button--primary"
        type="button"
        data-empty-browse
        @click="emit('browse-agents')"
      >
        去设备概览
      </button>
    </div>
  </section>
</template>
