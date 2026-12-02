<script setup lang="ts">
import type { AgentView } from '../api'
import { AGENT_STATE_PRESENTATION } from '../agent-state'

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
}>()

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
      <h2 class="fd-page__title">
        {{ props.agent.agent_id }}
      </h2>
      <button
        class="fd-button fd-button--quiet"
        type="button"
        data-action="back"
        @click="emit('back')"
      >
        返回设备概览
      </button>
    </header>

    <dl class="fd-facts">
      <dt>归属设备</dt>
      <dd data-field="node-id">
        {{ props.agent.node_id }}
      </dd>
      <dt>状态</dt>
      <dd>
        <span
          class="fd-status"
          :class="AGENT_STATE_PRESENTATION[props.agent.state].className"
          data-field="state"
        >
          <span
            class="fd-status-dot"
            aria-hidden="true"
          />
          <!-- colour plus text: the state must survive greyscale. -->
          <span>{{ AGENT_STATE_PRESENTATION[props.agent.state].label }}</span>
        </span>
      </dd>
      <dt>检测到的 bin</dt>
      <dd data-field="detected-bin">
        {{ props.agent.detected_bin ?? '—' }}
      </dd>
      <dt>来源</dt>
      <dd data-field="origin">
        {{ props.agent.is_custom ? '手填 bin' : '自动扫描' }}
      </dd>
      <dt>能力</dt>
      <dd data-field="capabilities">
        {{ props.agent.capabilities.length === 0 ? '—' : props.agent.capabilities.join('、') }}
      </dd>
      <dt>备注</dt>
      <dd data-field="note">
        {{ props.agent.note ?? '—' }}
      </dd>
      <dt>扫描时间</dt>
      <dd data-field="scanned-at">
        {{ props.agent.scanned_at }}
      </dd>
    </dl>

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
        {{ props.rescanLoading ? '重扫提交中…' : '重新扫描' }}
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
  </section>
</template>
