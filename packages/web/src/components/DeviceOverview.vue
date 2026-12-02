<script setup lang="ts">
import DeviceTable from './DeviceTable.vue'
import type { AgentView } from '../api'
import type { DeviceView } from '../device-status'
import { AGENT_STATE_PRESENTATION } from '../agent-state'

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

/** The expanded device's agents, filtered here once so the strip has one shape. */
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
    <DeviceTable
      :devices="props.devices"
      :loading="props.loading"
      :error="props.error"
      :renaming-node-id="props.renamingNodeId"
      :rename-feedback="props.renameFeedback"
      :agents="props.agents"
      :agents-loading="props.agentsLoading"
      :agents-error="props.agentsError"
      :expanded-node-id="props.expandedNodeId"
      :rescanning-node-id="props.rescanningNodeId"
      :rescan-feedback="props.rescanFeedback"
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
        正在读取 agent…
      </p>
      <p
        v-else-if="props.agentsError"
        class="fd-error"
        role="alert"
      >
        读取 agent 失败：{{ props.agentsError }}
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
