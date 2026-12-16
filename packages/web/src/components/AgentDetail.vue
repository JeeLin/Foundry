<script setup lang="ts">
import { computed } from 'vue'
import type { AgentView } from '../api'
import { agentFacts } from '../agent-facts'
import { RESCAN_LOADING_TEXT } from '../text'
import { MISSING_VALUE } from '../tool-call'

interface Props {
  agent: AgentView
  /** Owner-issued rescan lifecycle; this view never posts on its own. */
  rescanLoading?: boolean
  rescanFeedback?: string
  rescanError?: string
  /** The bin the owner already tried, so a retry can be re-submitted verbatim. */
  binInput?: string
}

const props = withDefaults(defineProps<Props>(), {
  rescanLoading: false,
  rescanFeedback: undefined,
  rescanError: undefined,
  binInput: '',
})

const emit = defineEmits<{
  (event: 'rescan', bin: string): void
  (event: 'rescan-input', value: string): void
  (event: 'back'): void
  (event: 'import-session'): void
  (event: 'new-session'): void
  (event: 'edit-note'): void
}>()

/** One fact formatter for both the detail view and the table (bug 265). */
const facts = computed(() => agentFacts(props.agent))
const capabilityItems = computed<string[]>(() =>
  props.agent.capabilities.length > 0 ? [...props.agent.capabilities] : [MISSING_VALUE],
)
/** Real initialize capabilities from the scan payload — never a fabricated handshake. */
const traceCapabilities = computed(() => JSON.stringify(props.agent.capabilities))

// The owner holds the value (one-way `:value`), so resubmitting always sends
// exactly what the input shows — including after a failure.
function submit(): void {
  emit('rescan', props.binInput.trim())
}
</script>

<template>
  <section
    class="fd-page fd-page--agent-detail"
    data-page="agent-detail"
    :aria-label="`${props.agent.agent_id} 详情`"
  >
    <header class="fd-page__header">
      <div class="fd-agent-detail__heading">
        <h2 class="fd-page__title">
          {{ props.agent.agent_id }}
        </h2>
        <span
          class="fd-status fd-status--tag"
          :class="facts.stateClass"
          data-field="state"
        >
          <span
            class="fd-status-dot"
            aria-hidden="true"
          />
          <span>{{ facts.stateLabel }}</span>
        </span>
      </div>
      <button
        class="fd-button"
        type="button"
        data-action="new-session"
        @click="emit('new-session')"
      >
        在此对话
      </button>
      <button
        class="fd-button fd-button--quiet"
        type="button"
        data-action="back"
        @click="emit('back')"
      >
        返回设备概览
      </button>
    </header>

    <div class="fd-agent-detail__metrics">
      <div class="fd-agent-detail__metric">
        <strong data-field="node-id">{{ props.agent.node_id }}</strong>
        <span>归属设备</span>
      </div>
      <div class="fd-agent-detail__metric">
        <strong data-field="handshake">{{ facts.stateLabel }}</strong>
        <span>initialize 握手</span>
      </div>
      <div class="fd-agent-detail__metric">
        <strong data-field="scanned-at">{{ facts.scannedAt }}</strong>
        <span>最近扫描 / 心跳</span>
      </div>
    </div>

    <div class="fd-agent-detail__split">
      <div class="fd-agent-detail__main">
        <section class="fd-agent-detail__panel">
          <div class="fd-agent-detail__panel-head">
            <h3>事实</h3>
          </div>
          <dl class="fd-facts">
            <dt>agent_id</dt>
            <dd><code data-field="agent-id">{{ props.agent.agent_id }}</code></dd>
            <dt>detected_bin</dt>
            <dd data-field="detected-bin">
              {{ facts.detectedBin }}
            </dd>
            <dt>capabilities</dt>
            <dd data-field="capabilities">
              <template
                v-for="(capability, index) in capabilityItems"
                :key="capability"
              >
                <code>{{ capability }}</code><span
                  v-if="index + 1 < capabilityItems.length"
                  aria-hidden="true"
                >、</span>
              </template>
            </dd>
            <dt>来源</dt>
            <dd data-field="origin">
              {{ facts.origin }}
            </dd>
            <dt>note</dt>
            <dd data-field="note">
              {{ facts.note }}
            </dd>
          </dl>
        </section>

        <section class="fd-agent-detail__panel">
          <div class="fd-agent-detail__panel-head">
            <h3>本机轨迹</h3>
          </div>
          <div
            class="fd-agent-detail__trace"
            data-field="trace"
          >
            <span>initialize</span>
            <code>{{ traceCapabilities }}</code>
          </div>
        </section>
      </div>

      <aside class="fd-agent-detail__aside">
        <h3>本机操作</h3>
        <form
          class="fd-agent-detail__rescan"
          @submit.prevent="submit()"
        >
          <label
            class="fd-label"
            for="fd-agent-detail-bin"
          >指定 bin（可选）</label>
          <input
            id="fd-agent-detail-bin"
            class="fd-input"
            type="text"
            :value="props.binInput"
            placeholder="留空使用编译内扫描"
            data-agent-bin-input
            @input="emit('rescan-input', ($event.target as HTMLInputElement).value)"
          >
          <button
            class="fd-button fd-button--quiet"
            type="submit"
            :disabled="props.rescanLoading"
            :aria-busy="props.rescanLoading"
            data-agent-rescan-button
          >
            {{ props.rescanLoading ? RESCAN_LOADING_TEXT : '重新扫描' }}
          </button>
          <p
            v-if="props.rescanError"
            class="fd-error"
            role="alert"
            data-agent-rescan-error
          >
            {{ props.rescanError }}
          </p>
          <p
            v-else-if="props.rescanFeedback"
            class="fd-hint"
            role="status"
            data-agent-rescan-feedback
          >
            {{ props.rescanFeedback }}
          </p>
        </form>
        <button
          class="fd-button fd-button--quiet"
          type="button"
          data-action="import-session"
          @click="emit('import-session')"
        >
          导入会话
        </button>
        <button
          class="fd-button fd-button--quiet"
          type="button"
          data-action="edit-note"
          @click="emit('edit-note')"
        >
          填写备注
        </button>
      </aside>
    </div>
  </section>
</template>

<style scoped>
.fd-agent-detail__heading {
  display: flex;
  align-items: center;
  gap: var(--fd-space-3);
}

.fd-status--tag {
  display: inline-flex;
  align-items: center;
  gap: var(--fd-space-2);
  padding: var(--fd-space-1) var(--fd-space-2);
  border: 1px solid var(--fd-border);
  border-radius: var(--fd-radius-sm);
  font-size: var(--fd-font-sm);
  line-height: var(--fd-line-sm);
}

.fd-agent-detail__metrics {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: var(--fd-space-3);
}

.fd-agent-detail__metric {
  display: flex;
  flex-direction: column;
  gap: var(--fd-space-1);
  padding: var(--fd-space-3);
  background: var(--fd-surface-raised);
  border: 1px solid var(--fd-border);
  border-radius: var(--fd-radius);
}

.fd-agent-detail__metric strong {
  font-size: var(--fd-font-lg);
  line-height: var(--fd-line-lg);
  font-weight: var(--fd-font-weight-strong);
}

.fd-agent-detail__metric span {
  color: var(--fd-text-muted);
  font-size: var(--fd-font-sm);
  line-height: var(--fd-line-sm);
}

.fd-agent-detail__split {
  display: grid;
  grid-template-columns: minmax(0, 2fr) minmax(240px, 1fr);
  gap: var(--fd-space-4);
  align-items: start;
}

.fd-agent-detail__main,
.fd-agent-detail__aside {
  display: flex;
  flex-direction: column;
  gap: var(--fd-space-3);
}

.fd-agent-detail__panel {
  padding: var(--fd-space-3);
  border: 1px solid var(--fd-border);
  border-radius: var(--fd-radius);
  background: var(--fd-surface-raised);
}

.fd-agent-detail__panel-head {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  justify-content: space-between;
  gap: var(--fd-space-2);
  margin-bottom: var(--fd-space-3);
}

.fd-agent-detail__panel-head h3,
.fd-agent-detail__aside h3 {
  margin: 0;
  font-size: var(--fd-font-lg);
  line-height: var(--fd-line-lg);
  font-weight: var(--fd-font-weight-strong);
}

.fd-agent-detail__trace {
  display: flex;
  flex-wrap: wrap;
  gap: var(--fd-space-2);
  color: var(--fd-text-muted);
  font-size: var(--fd-font-sm);
  line-height: var(--fd-line-sm);
}

.fd-agent-detail__aside {
  padding: var(--fd-space-3);
  border: 1px solid var(--fd-border);
  border-radius: var(--fd-radius);
  background: var(--fd-surface-raised);
}

.fd-agent-detail__rescan {
  display: flex;
  flex-direction: column;
  gap: var(--fd-space-2);
}

@media (max-width: 900px) {
  .fd-agent-detail__metrics,
  .fd-agent-detail__split {
    grid-template-columns: 1fr;
  }
}
</style>
