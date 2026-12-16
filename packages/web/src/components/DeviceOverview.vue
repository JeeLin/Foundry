<script setup lang="ts">
import { ref } from 'vue'
import type { AgentView } from '../api'
import { AGENT_STATE_PRESENTATION, AGENT_STATE_READY, AGENT_STATE_UNAVAILABLE, isAgentUsable } from '../agent-state'
import { UPDATE_PHASE_PRESENTATION } from '../update-phase'
import { DEVICE_STATUS_OFFLINE, DEVICE_STATUS_ONLINE, type DeviceView } from '../device-status'
import { AGENT_LOADING_TEXT, AGENT_READ_ERROR_PREFIX, DEVICE_READ_ERROR_PREFIX, LOADING_TEXT } from '../text'

interface Props {
  devices: DeviceView[]
  loading: boolean
  error?: string
  renamingNodeId?: string | null
  renameFeedback?: string
  agents?: AgentView[]
  agentsLoading?: boolean
  agentsError?: string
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
  (event: 'open-agent-chat', agent: AgentView): void
  (event: 'rescan-all'): void
  (event: 'open-join'): void
}>()

const renameDraft = ref('')
const renameEditorNodeId = ref<string | null>(null)
const binEditorNodeId = ref<string | null>(null)
const customBin = ref('')
const agentReason = ref<string | null>(null)

const onlineCount = () => props.devices.filter((device) => device.status === DEVICE_STATUS_ONLINE).length
const offlineCount = () => props.devices.filter((device) => device.status === DEVICE_STATUS_OFFLINE).length

function statusText(device: DeviceView): string {
  return device.status === DEVICE_STATUS_ONLINE ? '在线' : '离线'
}

function versionText(device: DeviceView): string {
  if (device.node_version === undefined || device.node_version === '') {
    return '未上报'
  }
  const [major = 0, minor = 0] = device.node_version.split('.').map((part) => Number.parseInt(part, 10))
  const outdated = major < 0 || (major === 0 && minor < 10)
  return outdated ? `${device.node_version} · 建议升级` : device.node_version
}

function updatePhaseText(device: DeviceView): string {
  if (device.update_phase === undefined || device.update_phase === 'idle') {
    return ''
  }
  return UPDATE_PHASE_PRESENTATION[device.update_phase]?.label ?? `未知阶段：${device.update_phase}`
}

function heartbeatText(device: DeviceView): string {
  return device.status === DEVICE_STATUS_OFFLINE
    ? `上次心跳：${device.last_heartbeat}`
    : `${device.last_heartbeat} 心跳`
}

function agentsForNode(nodeId: string): AgentView[] {
  return props.agents.filter((agent) => agent.node_id === nodeId)
}

function expandedAgents(): AgentView[] {
  return props.agents.filter((agent) => agent.node_id === props.expandedNodeId)
}

function startRename(nodeId: string): void {
  const device = props.devices.find((item) => item.node_id === nodeId)
  renameDraft.value = device?.display_name || nodeId
  renameEditorNodeId.value = nodeId
  binEditorNodeId.value = null
}

function submitRename(nodeId: string): void {
  const name = renameDraft.value.trim()
  if (name === '') {
    return
  }
  emit('rename', { nodeId, displayName: name })
  renameDraft.value = ''
  renameEditorNodeId.value = null
}

function cancelRename(): void {
  renameDraft.value = ''
  renameEditorNodeId.value = null
}

function openBinEditor(nodeId: string): void {
  binEditorNodeId.value = nodeId
  customBin.value = ''
}

function submitCustomBin(nodeId: string): void {
  const bin = customBin.value.trim()
  emit('rescan', bin === '' ? { nodeId } : { nodeId, bin })
  // Keep the inline form open while the rescan is in flight: the submit button
  // carries the disabled/aria-busy state that proves the dispatch is pending.
}

function showAgentReason(agentId: string): void {
  agentReason.value = agentId
}
</script>

<template>
  <section
    class="fd-page fd-page--devices"
    data-page="device-overview"
  >
    <header class="fd-page__header fd-page__header--devices">
      <h2 class="fd-page__title">设备</h2>
      <span
        class="fd-device-status-chip"
        data-device-status-chip
      >{{ onlineCount() }} 在线 · {{ offlineCount() }} 离线</span>
      <span style="flex:1" />
      <button
        class="fd-button fd-button--quiet"
        type="button"
        data-device-rescan-all
        :disabled="props.loading || (props.rescanningNodeId !== undefined && props.rescanningNodeId !== null)"
        @click="emit('rescan-all')"
      >重新扫描全部</button>
      <button
        type="button"
        class="fd-button fd-button--ghost"
        data-header-join
        @click="emit('open-join')"
      >＋ 接入设备</button>
    </header>

    <div
      v-if="props.error"
      class="fd-error-block"
    >
      <p
        class="fd-error"
        role="alert"
      >{{ DEVICE_READ_ERROR_PREFIX }}{{ props.error }}</p>
      <button
        class="fd-button fd-button--quiet"
        type="button"
        data-device-retry
        :disabled="props.loading"
        :aria-busy="props.loading ? 'true' : 'false'"
        @click="emit('retry')"
      >重试</button>
    </div>
    <p
      v-else-if="props.loading"
      class="fd-state-line"
    >{{ LOADING_TEXT }}</p>
    <div
      v-else-if="props.devices.length === 0"
      class="fd-blank"
      data-state="devices-empty"
    >
      <h3 class="fd-blank__title">还没有设备接入</h3>
      <button
        class="fd-button fd-button--primary"
        type="button"
        data-empty-join
        @click="emit('open-join')"
      >＋ 接入设备</button>
    </div>
    <div
      v-else
      class="fd-device-cards"
      data-device-cards
    >
      <section
        v-for="device in props.devices"
        :key="device.node_id"
        class="fd-device-card"
        :class="{ 'is-offline': device.status === DEVICE_STATUS_OFFLINE }"
        :data-device-node="device.node_id"
      >
        <div class="fd-device-card__head">
          <div>
            <strong>{{ device.display_name || device.node_id }}</strong>
            <code
              data-device-version
              :title="updatePhaseText(device)"
            >node {{ device.node_id.slice(0, 8) }} · {{ statusText(device) }} · {{ versionText(device) }}</code>
            <code
              v-if="updatePhaseText(device)"
              data-expanded-phase
            >{{ updatePhaseText(device) }}</code>
          </div>
          <span class="fd-hint">{{ heartbeatText(device) }}</span>
          <span style="flex:1" />
          <button
            class="fd-button fd-button--quiet fd-button--sm"
            type="button"
            data-device-agents-toggle
            :aria-controls="`fd-agents-${device.node_id}`"
            :aria-expanded="props.expandedNodeId === device.node_id ? 'true' : 'false'"
            @click="emit('toggle-agents', device.node_id)"
          >agent 详情</button>
          <button
            class="fd-button fd-button--quiet fd-button--sm"
            type="button"
            data-device-rename
            :disabled="props.renamingNodeId !== undefined && props.renamingNodeId !== null"
            @click="startRename(device.node_id)"
          >改名</button>
          <form
            v-if="renameEditorNodeId === device.node_id || renamingNodeId === device.node_id"
            class="fd-device-rename"
            @submit.prevent="submitRename(device.node_id)"
          >
            <input
              v-model="renameDraft"
              class="fd-input"
              aria-label="设备显示名"
              data-device-rename-input
              required
            >
            <button
              class="fd-button fd-button--primary fd-button--sm"
              type="button"
              data-device-rename-save
              @click="submitRename(device.node_id)"
            >保存</button>
            <button class="fd-button fd-button--quiet fd-button--sm" type="button" @click="cancelRename">取消</button>
          </form>
        </div>
        <p
          v-if="device.status === DEVICE_STATUS_OFFLINE"
          class="fd-hint"
        >离线设备不提供新会话；上线后重扫即可，不用重新接入（身份是密钥对）。</p>
        <div class="fd-device-agent-list">
          <template v-for="agent in agentsForNode(device.node_id)" :key="agent.scan_id">
            <div
              class="fd-device-agent-row"
              :class="AGENT_STATE_PRESENTATION[agent.state].className"
            >
              <span class="fd-agent-strip__name">{{ agent.agent_id }}</span>
              <span
                class="fd-pill"
                :class="AGENT_STATE_PRESENTATION[agent.state].className"
                data-field="state"
              >{{ agent.state === AGENT_STATE_READY ? '可用' : agent.state === AGENT_STATE_UNAVAILABLE ? '不可用' : AGENT_STATE_PRESENTATION[agent.state].label }}</span>
              <span class="fd-device-agent-caps">
                <span
                  v-for="cap in agent.capabilities"
                  :key="cap"
                  class="fd-device-agent-cap"
                >{{ cap }}</span>
                <span
                  v-if="agent.capabilities.length === 0"
                  class="fd-device-agent-cap"
                >—</span>
              </span>
              <span class="fd-hint">{{ agent.detected_bin ?? '—' }} · {{ agent.scanned_at }}</span>
              <span style="flex:1" />
              <button
                class="fd-button fd-button--quiet fd-button--sm"
                type="button"
                :data-agent-row-rescan="agent.scan_id"
                :disabled="rescanningNodeId === device.node_id"
                @click="emit('rescan', { nodeId: device.node_id })"
              >重扫</button>

              <button
                v-if="isAgentUsable(agent.state)"
                class="fd-button fd-button--primary fd-button--sm"
                type="button"
                @click="emit('open-agent-chat', agent)"
              >在此对话 →</button>
              <button
                v-else-if="agent.state === AGENT_STATE_UNAVAILABLE"
                class="fd-button fd-button--quiet fd-button--sm"
                type="button"
                @click="showAgentReason(agent.agent_id)"
              >看原因</button>
              <button
                class="fd-button fd-button--quiet fd-button--sm"
                type="button"
                data-agent-bin-editor
                :data-agent-bin-editor-node="device.node_id"
                @click="openBinEditor(device.node_id)"
              >手填 bin</button>
            </div>
            <form
              v-if="binEditorNodeId === device.node_id"
              :key="`bin-${device.node_id}`"
              class="fd-device-bin-form"
              data-field="device-bin-form"
              @submit.prevent="submitCustomBin(device.node_id)"
            >
              <input
                v-model="customBin"
                class="fd-input"
                aria-label="手填 bin 路径"
                data-agent-bin-input
                required
              >
              <button
                class="fd-button fd-button--primary fd-button--sm"
                type="button"
                data-agent-rescan-button
                :disabled="rescanningNodeId === device.node_id"
                :aria-busy="rescanningNodeId === device.node_id ? 'true' : 'false'"
                @click="submitCustomBin(device.node_id)"
              >重扫 bin</button>
            </form>
            <p
              v-if="agentReason === agent.agent_id"
              :key="`reason-${device.node_id}`"
              class="fd-hint"
              role="status"
            >最新扫描原因请到 agent 详情查看；这里不编造 stderr。</p>
          </template>
          <div
            v-if="agentsForNode(device.node_id).length === 0"
            class="fd-hint"
          >（未找到更多）</div>
        </div>
      </section>
    </div>
    <p
      v-if="renameFeedback || rescanFeedback"
      class="fd-hint"
      role="status"
      data-device-rescan-feedback
    >{{ renameFeedback ?? rescanFeedback }}</p>
    <nav
      v-if="props.expandedNodeId !== undefined"
      class="fd-agent-strip"
      :aria-label="`${props.expandedNodeId} 上的 agent`"
      data-agent-strip
      data-agent-panel
    >
      <p
        v-if="props.agentsLoading"
        class="fd-state-line"
        data-state="agents-loading"
      >
        {{ AGENT_LOADING_TEXT }}
      </p>
      <div
        v-else-if="props.agentsError"
        class="fd-error-block"
      >
        <p
          class="fd-error"
          role="alert"
        >{{ AGENT_READ_ERROR_PREFIX }}{{ props.agentsError }}</p>
        <button
          class="fd-button fd-button--quiet"
          type="button"
          data-agent-retry-button
          @click="emit('refresh-agents', props.expandedNodeId as string)"
        >重试</button>
      </div>
      <p
        v-else-if="expandedAgents().length === 0"
        class="fd-state-line"
        data-state="agents-empty"
      >
        这台设备上还没有发现 agent
      </p>
      <template v-else>
        <div class="fd-agent-strip__hint">
          <span>点 agent 查看详情</span>
          <button
            class="fd-button fd-button--quiet"
            type="button"
            data-agent-retry-button
            @click="emit('refresh-agents', props.expandedNodeId as string)"
          >
            重新读取
          </button>
        </div>
        <button
          v-for="agent in expandedAgents()"
          :key="agent.scan_id"
          class="fd-agent-strip__item"
          :class="AGENT_STATE_PRESENTATION[agent.state].className"
          type="button"
          :data-agent-id="agent.agent_id"
          data-agent-detail-button
          @click="emit('open-agent', agent)"
        >
          <span class="fd-status-dot" aria-hidden="true" />
          <span class="fd-agent-strip__name">{{ agent.agent_id }}</span>
          <span
            class="fd-agent-strip__state"
            data-field="state"
          >{{ agent.state === AGENT_STATE_READY ? '可用' : agent.state === AGENT_STATE_UNAVAILABLE ? '不可用' : AGENT_STATE_PRESENTATION[agent.state].label }}</span>
        </button>
      </template>
    </nav>
  </section>
</template>
