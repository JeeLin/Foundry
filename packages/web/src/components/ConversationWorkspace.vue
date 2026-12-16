<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { ConversationEvent } from '../api'
import { NO_USABLE_AGENT_MESSAGE } from '../agent-state'
import { copyText } from '../clipboard'
import ToolCallCard from './ToolCallCard.vue'
import TracePanel from './TracePanel.vue'

export interface SessionMeta {
  sessionId: string
  agentId: string
  nodeId: string
  createdAt: number
  updatedAt: number
  durationLabel: string
  stateLabel: string
}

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
  /** Header metadata from the shell; absent fields render as `—`/omitted, never invented. */
  sessionMeta?: SessionMeta
  sessionCwd?: string
  sessionModel?: string
  imageCapable?: boolean
  changedFiles?: string[]
  events: ConversationEvent[]
  loading: boolean
  error?: string
  /** Owned by the shell: the Hub can accept a prompt only inside a live session. */
  sendable?: boolean
  /** Draft lives in the shell so a failed prompt can leave the text untouched. */
  draft?: string
  sendError?: string
  /**
   * Whether the shell found no usable (`ready`) agent on the current device.
   * The shell owns the predicate (`agent-state.ts` `hasUsableAgent`); this
   * component only renders the block. Absent/false means "not known to be
   * blocked" and never blocks the empty guide.
   */
  noUsableAgent?: boolean
  /** Node to re-scan from the empty guide; the shell owns the node list. */
  rescanNodeId?: string
}

const props = withDefaults(defineProps<Props>(), {
  sessionId: undefined,
  sessionLabel: undefined,
  sessionFullLabel: undefined,
  sessionMeta: undefined,
  sessionCwd: undefined,
  sessionModel: undefined,
  imageCapable: false,
  changedFiles: () => [],
  error: undefined,
  sendable: false,
  draft: '',
  sendError: undefined,
  noUsableAgent: false,
  rescanNodeId: undefined,
})

const emit = defineEmits<{
  /** Carries the id so the owner never has to guess which session failed. */
  (event: 'retry', sessionId: string): void
  (event: 'browse-agents'): void
  (event: 'send', text: string): void
  (event: 'cancel'): void
  (event: 'close'): void
  (event: 'update:draft', text: string): void
  (event: 'promote'): void
  (event: 'rescan-agent', nodeId: string): void
  /** Ask the shell to open its new-session panel from the empty guide (L181). */
  (event: 'new-session'): void
}>()

const composing = ref(false)
/** Two-step close confirmation: the first click arms, the second emits. */
const closeConfirming = ref(false)
watch(() => props.sessionId, () => {
  closeConfirming.value = false
})

function onCloseClick(): void {
  if (!closeConfirming.value) {
    closeConfirming.value = true
    return
  }
  closeConfirming.value = false
  emit('close')
}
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
        v-if="props.sessionMeta"
        class="fd-conversation__meta"
        data-field="session-meta"
      >
        <span>{{ props.sessionMeta.stateLabel }}</span>
        <span>{{ props.sessionMeta.agentId }} @ {{ props.sessionMeta.nodeId }}</span>
        <span v-if="props.sessionCwd">cwd {{ props.sessionCwd }}</span>
        <span>已运行 {{ props.sessionMeta.durationLabel }}</span>
        <span v-if="props.sessionModel">模型 {{ props.sessionModel }}（只读）</span>
      </p>
      <button
        v-if="props.sessionId"
        class="fd-button fd-button--quiet"
        type="button"
        data-action="close-session"
        :data-confirming="closeConfirming ? 'true' : undefined"
        @click="onCloseClick"
      >
        {{ closeConfirming ? '确认释放？' : '释放' }}
      </button>
      <p
        v-else
        class="fd-state-line"
      >
        请先选择一个会话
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

        <div
          v-if="props.changedFiles && props.changedFiles.length > 0"
          class="fd-conversation__changed"
          data-field="changed-files"
        >
          <span>改动文件</span>
          <code
            v-for="file in props.changedFiles"
            :key="file"
          >{{ file }}</code>
        </div>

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
              v-if="props.imageCapable"
              class="fd-button fd-button--quiet"
              type="button"
              data-action="attach-image"
              :disabled="!props.sendable"
            >
              + 图片
            </button>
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
      class="fd-conversation__empty-workspace"
      data-state="no-session"
    >
      <div class="fd-conversation__empty-eventstream">
        <div
          class="fd-conversation__empty-card"
          data-field="empty-steps"
        >
          <h3>{{ props.noUsableAgent ? '还没有设备，先接入一台' : '还没有会话' }}</h3>
          <p>接入后，这台机器上的 agent 会自动出现在左侧会话列表，点一下就能聊，不用先建项目、也不用背 bin 路径。</p>
          <ol class="fd-conversation__empty-steps">
            <li>01 生成一次性令牌</li>
            <li>02 在机器上跑一条命令</li>
            <li>03 回来选中可用 agent 并开始对话</li>
          </ol>
          <p
            v-if="props.noUsableAgent"
            class="fd-error"
            role="alert"
            data-field="no-usable-agent"
          >{{ NO_USABLE_AGENT_MESSAGE }}</p>
          <button
            class="fd-button fd-button--primary"
            type="button"
            data-empty-browse
            :disabled="props.noUsableAgent"
            @click="emit('browse-agents')"
          >去接入第一台设备 →</button>
          <button
            class="fd-button fd-button--quiet"
            type="button"
            data-action="new-session"
            :disabled="props.noUsableAgent"
            @click="emit('new-session')"
          >新建会话</button>
          <button
            v-if="props.noUsableAgent && props.rescanNodeId"
            class="fd-button fd-button--quiet"
            type="button"
            data-action="rescan-agent"
            @click="requestRescan"
          >重新扫描</button>
        </div>
      </div>
      <form
        class="fd-conversation__composer"
        data-field="composer"
        @submit.prevent="submit"
      >
        <label
          class="fd-visually-hidden"
          for="fd-conversation-empty-input"
        >发送给 agent 的消息</label>
        <textarea
          id="fd-conversation-empty-input"
          class="fd-conversation__input"
          rows="3"
          placeholder="选中会话后继续聊…（Enter 发送 · Shift+Enter 换行）"
          :value="props.draft"
          disabled
          data-field="draft"
        />
        <div class="fd-conversation__actions">
          <p class="fd-state-line">请先选择一个会话</p>
          <button
            class="fd-button fd-button--quiet"
            type="button"
            data-action="cancel"
            disabled
          >停止</button>
          <button
            class="fd-button fd-button--primary"
            type="submit"
            data-action="send"
            disabled
          >发送 ↵</button>
        </div>
      </form>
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
