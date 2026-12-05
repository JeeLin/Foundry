<script setup lang="ts">
import DeviceTable from './DeviceTable.vue'
import type { AgentView } from '../api'
import type { DeviceView } from '../device-status'
import { AGENT_STATE_PRESENTATION } from '../agent-state'
import { AGENT_LOADING_TEXT, AGENT_READ_ERROR_PREFIX } from '../text'

interface Props {
  devices: DeviceView[]
  loading: boolean
  error?: string
  renamingNodeId?: string | null
  renameFeedback?: string
  agents?: AgentView[]
  agentsLoading?: boolean
  agentsError?: string
  /** Defined only while a device row is expanded, so the strip has one owner. */
  expandedNodeId?: string
  rescanningNodeId?: string | null
  rescanFeedback?: string
}

const props = withDefaults(defineProps<Props>(), {
  error: undefined,
  renamingNodeId: undefined,
  renameFeedback: undefined,
  agents: () => [],
  expandedNodeId: undefined,
  agentsLoading: false,
  agentsError: undefined,
  rescanningNodeId: undefined,
  rescanFeedback: undefined,
})

const emit = defineEmits<{
  (event: 'retry'): void
  (event: 'toggle-agents', nodeId: string): void
  (event: 'refresh-agents', nodeId: string): void
  (event: 'rescan', payload: { nodeId: string, bin?: string }): void
  (event: 'rename', payload: { nodeId: string, displayName: string }): void
  (event: 'open-agent', agent: AgentView): void
  (event: 'open-join'): void
}>()

/**
 * Responsibility boundary (bug 265): this is NOT a pure forwarding shell. The
 * device table owns the device rows; this component owns the agent strip of the
 * expanded row — filtering, loading/error/empty states and the open-agent
 * handoff. Table props are forwarded with one `v-bind="$props"` (the two prop
 * shapes are identical) instead of a hand-maintained duplicate list, so the
 * only logic unique to this shell is the strip orchestration below.
 */
function expandedAgents(): AgentView[] {
  return props.agents.filter((agent) => agent.node_id === props.expandedNodeId)
}
</script>

<template>
  <section
    class="fd-page fd-page--devices"
    data-page="device-overview"
  >
    <!-- The table stays the single implementation of the device rows. -->
    <!-- Version and update phase are part of each device row (and its expanded
         strip); forwarding $props keeps this shell free of a hand-maintained
         duplicate field list. -->
    <DeviceTable
      v-bind="$props"
      @retry="emit('retry')"
      @toggle-agents="emit('toggle-agents', $event)"
      @refresh-agents="emit('refresh-agents', $event)"
      @rescan="emit('rescan', $event)"
      @rename="emit('rename', $event)"
      @open-join="emit('open-join')"
    />

    <nav
      v-if="props.expandedNodeId !== undefined"
      class="fd-agent-strip"
      :aria-label="`${props.expandedNodeId} 上的 agent`"
      data-agent-strip
    >
      <p
        v-if="props.agentsLoading"
        class="fd-state-line"
        data-state="agents-loading"
      >
        {{ AGENT_LOADING_TEXT }}
      </p>
      <p
        v-else-if="props.agentsError"
        class="fd-error"
        role="alert"
      >
        {{ AGENT_READ_ERROR_PREFIX }}{{ props.agentsError }}
      </p>
      <p
        v-else-if="expandedAgents().length === 0"
        class="fd-state-line"
        data-state="agents-empty"
      >
        这台设备上还没有发现 agent
      </p>
      <template v-else>
        <p class="fd-agent-strip__hint">
          点 agent 查看详情
        </p>
        <button
          v-for="agent in expandedAgents()"
          :key="agent.scan_id"
          class="fd-agent-strip__item"
          :class="AGENT_STATE_PRESENTATION[agent.state].className"
          type="button"
          :data-agent-id="agent.agent_id"
          @click="emit('open-agent', agent)"
        >
          <span
            class="fd-status-dot"
            aria-hidden="true"
          />
          <span class="fd-agent-strip__name">{{ agent.agent_id }}</span>
          <span
            class="fd-agent-strip__state"
            data-field="state"
          >{{ AGENT_STATE_PRESENTATION[agent.state].label }}</span>
        </button>
      </template>
    </nav>
  </section>
</template>
