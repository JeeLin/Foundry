<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { ConversationEvent } from '../api'
import { AGENT_STATE_READY, type AgentState } from '../agent-state'
import { copyText } from '../clipboard'
import ToolCallCard from './ToolCallCard.vue'
import TracePanel from './TracePanel.vue'

interface Props {
  /** Absent = no session picked yet, so the workspace shows the empty guide. */
  sessionId?: string
  /** `agent @ device` label for the session header. */
  sessionLabel?: string
  /**
   * Full `agent @ node_id` behind the short header label, shown as its
   * `title` so the complete fingerprint stays reachable (L180).
   */
  sessionFullLabel?: string
  events: ConversationEvent[]
  loading: boolean
  error?: string
  /** Owned by the shell: the Hub can accept a prompt only inside a live session. */
  sendable?: boolean
  /** Draft lives in the shell so a failed prompt can leave the text untouched. */
  draft?: string
  sendError?: string
  /**
   * Agent states on the current device, when known. An absent list means
   * "not loaded yet" and never blocks; a non-empty list with no usable
   * (`ready`) agent blocks the empty-guide call to action below.
   */
  agentStates?: AgentState[]
  /** Node to re-scan from the empty guide; the shell owns the node list. */
  rescanNodeId?: string
}

const props = withDefaults(defineProps<Props>(), {
  sessionId: undefined,
  sessionLabel: undefined,
  sessionFullLabel: undefined,
  error: undefined,
  sendable: false,
  draft: '',
  sendError: undefined,
  agentStates: undefined,
  rescanNodeId: undefined,
})

const emit = defineEmits<{
  /** Carries the id so the owner never has to guess which session failed. */
  (event: 'retry', sessionId: string): void
  (event: 'browse-agents'): void
  (event: 'send', text: string): void
  (event: 'cancel'): void
  (event: 'update:draft', text: string): void
  (event: 'promote'): void
  (event: 'rescan-agent', nodeId: string): void
  /** Ask the shell to open its new-session panel from the empty guide (L181). */
  (event: 'new-session'): void
}>()

const composing = ref(false)
const canSend = computed(() => props.sendable && props.draft.trim() !== '')
const view = ref<'conversation' | 'trace'>('conversation')

// Opening another session starts from the conversation, not the previous trace tab.
watch(() => props.sessionId, () => {
  view.value = 'conversation'
})

function onDraftInput(event: Event): void {
  emit('update:draft', (event.target as HTMLTextAreaElement).value)
}

function submit(): void {
  if (!canSend.value) {
    return
  }
  emit('send', props.draft)
}

function onKeydown(event: KeyboardEvent): void {
  if (event.key !== 'Enter' || event.shiftKey || composing.value) {
    return
  }
  event.preventDefault()
  submit()
}

/**
 * Message carried by an error event. `text` is '' on the wire for errors:
 * the reason travels in `payload_json` ({ message, ... }), which the API
 * layer projects verbatim as a JSON string. Older shapes may arrive already
 * parsed, so accept both; anything unparsable yields undefined.
 */
function errorMessage(event: ConversationEvent): string | undefined {
  if (event.text !== '') {
    return event.text
  }
  const payload: unknown = event.payload_json
  let parsed: unknown = payload
  if (typeof payload === 'string') {
    if (payload === '') {
      return undefined
    }
    try {
      parsed = JSON.parse(payload) as unknown
    } catch {
      return undefined
    }
  }
  if (typeof parsed === 'object' && parsed !== null && 'message' in parsed) {
    const message = (parsed as { message: unknown }).message
    return typeof message === 'string' && message !== '' ? message : undefined
  }
  return undefined
}

/** Plain-text diagnostic for one error event, for pasting into a bug report. */
function errorDiagnostic(event: ConversationEvent): string {
  const lines = [`seq: ${event.seq}`, `kind: ${event.kind}`]
  const message = errorMessage(event)
  if (message !== undefined) {
    lines.push(`message: ${message}`)
  }
  if (event.payload_json) {
    lines.push(`payload_json: ${typeof event.payload_json === 'string' ? event.payload_json : JSON.stringify(event.payload_json)}`)
  }
  return lines.join('\n')
}

/** seq of the error whose diagnostic was just copied; feedback stays per-event. */
const copiedErrorSeq = ref<number | undefined>(undefined)
const copyErrorSeq = ref<number | undefined>(undefined)

async function copyErrorDiagnostic(event: ConversationEvent): Promise<void> {
  const result = await copyText(errorDiagnostic(event))
  if (result === 'clipboard' || result === 'fallback') {
    copiedErrorSeq.value = event.seq
    copyErrorSeq.value = undefined
  } else {
    // 'selected' (text left selected for Ctrl+C) or 'failed': never silent.
    copyErrorSeq.value = event.seq
    copiedErrorSeq.value = undefined
  }
}

/**
 * True only when the shell reported agent states and none of them is
 * usable (`ready`): `missing`/`unavailable`/`unknown` cannot run a session.
 * An absent or empty list means "nothing loaded yet" and never blocks.
 */
const noUsableAgent = computed(() =>
  props.agentStates !== undefined
  && props.agentStates.length > 0
  && !props.agentStates.some((state) => state === AGENT_STATE_READY),
)

function requestRescan(): void {
  if (props.rescanNodeId !== undefined && props.rescanNodeId !== '') {
    emit('rescan-agent', props.rescanNodeId)
  }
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
        :title="props.sessionFullLabel"
      >
        {{ props.sessionLabel ?? props.sessionId }}
      </p>
      <p
        v-else
        class="fd-state-line"
      >
        还没有选择会话
      </p>
      <div
        v-if="props.sessionId"
        class="fd-viewswitch"
        role="tablist"
        aria-label="会话视图"
        data-field="view-switch"
      >
        <button
          class="fd-button fd-button--quiet"
          :class="{ 'fd-viewswitch__tab--active': view === 'conversation' }"
          type="button"
          role="tab"
          :aria-selected="view === 'conversation' ? 'true' : 'false'"
          data-view="conversation"
          @click="view = 'conversation'"
        >
          对话
        </button>
        <button
          class="fd-button fd-button--quiet"
          :class="{ 'fd-viewswitch__tab--active': view === 'trace' }"
          type="button"
          role="tab"
          :aria-selected="view === 'trace' ? 'true' : 'false'"
          data-view="trace"
          @click="view = 'trace'"
        >
          轨迹
        </button>
      </div>
      <button
        v-if="props.sessionId"
        class="fd-button fd-button--quiet"
        type="button"
        data-action="promote-session"
        @click="emit('promote')"
      >
        转为任务
      </button>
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
          @click="emit('retry', props.sessionId)"
        >
          重试
        </button>
      </div>
      <template v-if="view === 'conversation'">
        <div
          v-if="props.events.length === 0 && !props.loading && !props.error"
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
            <div
              v-else-if="event.kind === 'error'"
              class="fd-conversation__error"
              data-field="error-event"
            >
              <p class="fd-conversation__error-text">
                {{ errorMessage(event) ?? `未渲染事件（${event.kind}）` }}
              </p>
              <button
                class="fd-button fd-button--quiet"
                type="button"
                data-action="copy-error-diagnostic"
                @click="copyErrorDiagnostic(event)"
              >
                复制诊断文本
              </button>
              <p
                v-if="copiedErrorSeq === event.seq"
                class="fd-hint"
                role="status"
                data-field="error-copied"
              >
                已复制
              </p>
              <p
                v-else-if="copyErrorSeq === event.seq"
                class="fd-error"
                role="alert"
                data-field="error-copy-hint"
              >
                已选中诊断文本，请按 Ctrl+C 复制
              </p>
            </div>
            <p
              v-else
              class="fd-conversation__unknown"
              :data-kind="event.kind"
            >
              {{ event.text ? event.text : `未渲染事件（${event.kind}）` }}
            </p>
          </li>
        </ol>

        <form
          class="fd-conversation__composer"
          data-field="composer"
          @submit.prevent="submit"
        >
          <label
            class="fd-visually-hidden"
            for="fd-conversation-input"
          >发送给 agent 的消息</label>
          <textarea
            id="fd-conversation-input"
            class="fd-conversation__input"
            rows="3"
            placeholder="输入消息，Enter 发送，Shift+Enter 换行"
            :value="props.draft"
            :disabled="!props.sendable"
            data-field="draft"
            @input="onDraftInput"
            @keydown="onKeydown"
            @compositionstart="composing = true"
            @compositionend="composing = false"
          />
          <p
            v-if="props.sendError"
            class="fd-error"
            role="alert"
            data-field="send-error"
          >
            {{ props.sendError }}
          </p>
          <div class="fd-conversation__actions">
            <p
              v-if="!props.sendable"
              class="fd-state-line"
            >
              请先选择一个会话
            </p>
            <button
              class="fd-button fd-button--quiet"
              type="button"
              data-action="cancel"
              :disabled="!props.sendable"
              @click="emit('cancel')"
            >
              停止
            </button>
            <button
              class="fd-button fd-button--primary"
              type="submit"
              data-action="send"
              :disabled="!canSend"
            >
              发送
            </button>
          </div>
        </form>
      </template>
      <TracePanel
        v-else
        :events="props.events"
      />
    </template>

    <div
      v-else
      class="fd-conversation__empty-guide"
      data-state="no-session"
    >
      <span class="fd-conversation__empty-guide-text">还没有会话。选择左侧会话，或新建一个开始对话。</span>
      <p
        v-if="noUsableAgent"
        class="fd-error"
        role="alert"
        data-field="no-usable-agent"
      >
        当前设备无可用 agent
      </p>
      <button
        class="fd-button fd-button--primary"
        type="button"
        data-action="new-session"
        :disabled="noUsableAgent"
        @click="emit('new-session')"
      >
        新建会话
      </button>
      <button
        class="fd-button fd-button--quiet"
        type="button"
        data-empty-browse
        :disabled="noUsableAgent"
        @click="emit('browse-agents')"
      >
        去设备概览
      </button>
      <button
        v-if="noUsableAgent && props.rescanNodeId"
        class="fd-button fd-button--quiet"
        type="button"
        data-action="rescan-agent"
        @click="requestRescan"
      >
        重新扫描
      </button>
    </div>
  </section>
</template>

<style scoped>
.fd-viewswitch {
  display: flex;
  gap: var(--fd-space-1);
}

.fd-viewswitch__tab--active {
  color: var(--fd-accent);
  border-color: var(--fd-accent);
}
</style>
