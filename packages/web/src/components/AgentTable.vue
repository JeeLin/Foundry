<script setup lang="ts">
import { computed, ref } from 'vue'
import type { AgentView } from '../api'
import { agentFacts } from '../agent-facts'
import { AGENT_READ_ERROR_PREFIX, LOADING_TEXT, RESCAN_LOADING_TEXT } from '../text'

const props = defineProps<{
  agents: AgentView[]
  loading: boolean
  error?: string
  /** The scope label; per-agent rows also need the node the rescan targets. */
  nodeId: string
  /** The owner issues the POST and reports its lifecycle back through these props. */
  rescanning?: boolean
  rescanFeedback?: string
}>()

const emit = defineEmits<{
  retry: []
  rescan: [{ nodeId: string, bin?: string }]
}>()

// The toolbar owns its own optional bin value; no caller mirrors it in.
const bin = ref('')

function targetNodeId(agent: AgentView | null): string {
  // A single-device panel rescans that device; the all-agents page has to use
  // the row's own node, or the Hub would be asked to rescan a label.
  return agent === null ? props.nodeId : agent.node_id
}

function submitRescan(agent: AgentView | null = null): void {
  // The button is disabled while a rescan is in flight; this guard keeps a
  // programmatic emit from racing an already pending request.
  if (props.rescanning === true) {
    return
  }
  const trimmed = bin.value.trim()
  const nodeId = targetNodeId(agent)
  emit('rescan', trimmed === '' ? { nodeId } : { nodeId, bin: trimmed })
}

// Each row renders the same facts in six cells; format once per agent so all
// cells stay in sync when the presentation rules change.
const rows = computed(() => agentsWithFacts(props.agents))

function agentsWithFacts(agents: AgentView[]) {
  return agents.map((agent) => ({ agent, facts: agentFacts(agent) }))
}
</script>

<template>
  <section
    class="fd-agent-panel"
    :aria-label="`${nodeId} 的 agent`"
    data-agent-panel
  >
    <div class="fd-agent-panel__toolbar">
      <label class="fd-label fd-agent-panel__bin-label">
        指定 bin（可选）
        <input
          v-model="bin"
          class="fd-input fd-agent-panel__bin"
          type="text"
          :disabled="rescanning === true"
          placeholder="留空使用编译内扫描"
          data-agent-bin-input
        >
      </label>
      <button
        class="fd-button fd-button--quiet"
        type="button"
        :disabled="rescanning === true"
        :aria-busy="rescanning === true"
        data-agent-rescan-button
        @click="submitRescan()"
      >
        {{ rescanning === true ? RESCAN_LOADING_TEXT : '重新扫描' }}
      </button>
      <span
        v-if="rescanFeedback"
        class="fd-agent-panel__status"
        role="status"
        data-agent-rescan-feedback
      >
        {{ rescanFeedback }}
      </span>
    </div>

    <div
      v-if="error"
      class="fd-error-block"
      :aria-busy="loading"
    >
      <p
        class="fd-error"
        role="alert"
      >
        {{ AGENT_READ_ERROR_PREFIX }}{{ error }}
      </p>
      <button
        class="fd-button fd-button--quiet"
        type="button"
        :disabled="loading"
        :aria-busy="loading"
        data-agent-retry-button
        @click="emit('retry')"
      >
        重试
      </button>
    </div>
    <p
      v-else-if="loading"
      class="fd-empty"
    >
      {{ LOADING_TEXT }}
    </p>
    <div
      v-else-if="agents.length === 0"
      class="fd-blank"
      data-state="agent-list-empty"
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
          <path d="M12 3v3M12 18v3M3 12h3M18 12h3M5.6 5.6l2.1 2.1M16.3 16.3l2.1 2.1M18.4 5.6l-2.1 2.1M7.7 16.3l-2.1 2.1" />
          <circle
            cx="12"
            cy="12"
            r="3.5"
          />
        </svg>
      </div>
      <h3 class="fd-blank__title">
        还没有发现 agent
      </h3>
      <p class="fd-blank__body">
        agent 由设备扫描得出。接入设备后用上方的「重新扫描」，或在「指定 bin」里填一个可执行文件的路径手动扫。
      </p>
    </div>
    <div
      v-else
      class="fd-table-wrap"
    >
      <table class="fd-table fd-agent-table">
        <thead>
          <tr>
            <th scope="col">
              归属设备
            </th>
            <th scope="col">
              agent ID
            </th>
            <th scope="col">
              状态
            </th>
            <th scope="col">
              检测到的 bin
            </th>
            <th scope="col">
              备注
            </th>
            <th scope="col">
              能力
            </th>
            <th scope="col">
              扫描时间
            </th>
            <th scope="col">
              <span class="fd-visually-hidden">操作</span>
            </th>
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="row in rows"
            :key="row.agent.scan_id"
          >
            <td class="fd-table__id">
              {{ row.agent.node_id }}
            </td>
            <td class="fd-table__id">
              {{ row.agent.agent_id }}
            </td>
            <td>
              <span
                class="fd-status"
                :class="row.facts.stateClass"
              >
                <span
                  class="fd-status-dot"
                  aria-hidden="true"
                />
                <span>{{ row.facts.stateLabel }}</span>
              </span>
              <span
                v-if="row.agent.is_custom"
                class="fd-agent-panel__badge"
              >
                手填
              </span>
            </td>
            <td class="fd-table__id">
              {{ row.facts.detectedBin }}
            </td>
            <td>{{ row.facts.note }}</td>
            <td>{{ row.facts.capabilities }}</td>
            <td class="fd-table__time">
              {{ row.facts.scannedAt }}
            </td>
            <td class="fd-agent-table__actions">
              <button
                class="fd-button fd-button--quiet"
                type="button"
                :disabled="rescanning === true"
                :aria-label="`重扫 ${row.agent.agent_id} @ ${row.agent.node_id}`"
                :data-agent-row-rescan="row.agent.scan_id"
                @click="submitRescan(row.agent)"
              >
                重扫
              </button>
            </td>
          </tr>
        </tbody>
      </table>
    </div>
  </section>
</template>
