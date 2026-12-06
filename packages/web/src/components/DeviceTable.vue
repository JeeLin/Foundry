<script setup lang="ts">
import { ref } from 'vue'
import AgentTable from './AgentTable.vue'
import { DEVICE_STATUS_OFFLINE, DEVICE_STATUS_ONLINE, type DeviceView } from '../device-status'
import type { AgentView } from '../api'
import { AGENT_STATE_READY } from '../agent-state'
import { LOADING_TEXT } from '../text'

const STATUS_PRESENTATION = {
  [DEVICE_STATUS_ONLINE]: { label: '在线', className: 'fd-status--online' },
  [DEVICE_STATUS_OFFLINE]: { label: '离线', className: 'fd-status--offline' },
} as const

const IDLE_UPDATE_PHASE = { label: '', className: '' }

/** Discrete stages only: no fabricated percentages or animated progress. */
const UPDATE_PHASE_PRESENTATION: Readonly<Record<string, { label: string, className: string }>> = {
  requested: { label: '检查更新中', className: 'fd-update-phase--active' },
  downloading: { label: '下载中', className: 'fd-update-phase--active' },
  verifying: { label: '校验中', className: 'fd-update-phase--active' },
  replacing: { label: '替换中', className: 'fd-update-phase--active' },
  committed: { label: '已是最新', className: 'fd-update-phase--committed' },
  rolling_back: { label: '回滚中', className: 'fd-update-phase--rollback' },
  rolled_back: { label: '已回滚', className: 'fd-update-phase--rollback' },
  failed: { label: '更新失败', className: 'fd-update-phase--error' },
  error: { label: '错误', className: 'fd-update-phase--error' },
}

function compareVersion(left: string, right: string): number {
  const parse = (value: string) => {
    const [major = 0, minor = 0] = value.split('.').map((part) => Number.parseInt(part, 10))
    return { major, minor }
  }
  const a = parse(left)
  const b = parse(right)
  return a.major === b.major ? a.minor - b.minor : a.major - b.major
}

function versionPresentation(version?: string): { label: string, className: string, hint: string } {
  if (version === undefined || version === '') {
    return { label: '—', className: '', hint: '' }
  }
  if (compareVersion(version, '0.10.0') < 0) {
    return { label: `${version} · 建议升级`, className: 'fd-version-tag--outdated', hint: '旧版 fdnode：建议升级到当前 Hub 配套版本' }
  }
  return { label: version, className: 'fd-version-tag--current', hint: '' }
}

function updatePhasePresentation(phase?: string): { label: string, className: string } {
  if (phase === undefined || phase === 'idle') {
    return IDLE_UPDATE_PHASE
  }
  return UPDATE_PHASE_PRESENTATION[phase]
    ?? { label: `未知阶段：${phase}`, className: 'fd-update-phase--unknown' }
}

const props = defineProps<{
  devices: DeviceView[]
  loading: boolean
  error?: string
  renamingNodeId?: string | null
  renameFeedback?: string
  /** Agents for the whole Hub; each row renders only its own node_id. */
  agents?: AgentView[]
  agentsLoading?: boolean
  agentsError?: string
  expandedNodeId?: string | null
  rescanningNodeId?: string | null
  rescanFeedback?: string
}>()

/** The owner re-runs its fetches; this component never fetches on its own. */
const emit = defineEmits<{
  'retry': []
  'toggle-agents': [nodeId: string]
  'refresh-agents': [nodeId: string]
  'rescan': [{ nodeId: string, bin?: string }]
  'rename': [{ nodeId: string, displayName: string }]
  /** The empty state needs a way out; leaving it to the sidebar would be a dead end. */
  'open-join': []
}>()

const editingNodeId = ref<string | null>(null)
const draftName = ref('')

function startRename(device: DeviceView): void {
  editingNodeId.value = device.node_id
  draftName.value = device.display_name || device.node_id
}

function cancelRename(): void {
  editingNodeId.value = null
  draftName.value = ''
}

function submitRename(nodeId: string): void {
  const name = draftName.value.trim()
  if (name === '') {
    return
  }
  emit('rename', { nodeId, displayName: name })
  editingNodeId.value = null
  draftName.value = ''
}

function isExpanded(nodeId: string): boolean {
  return props.expandedNodeId === nodeId
}

function agentsFor(nodeId: string): AgentView[] {
  return props.agents?.filter((agent) => agent.node_id === nodeId) ?? []
}

/**
 * Device rows must answer "does this device have a usable agent?" without
 * opening the panel; the panel stays the place for diagnostics.
 */
function agentSummary(nodeId: string): string {
  const found = agentsFor(nodeId)
  if (found.length === 0) {
    return '—'
  }
  const ready = found.filter((agent) => agent.state === AGENT_STATE_READY).length
  return `${found.length} 个 · 可用 ${ready}`
}
</script>

<template>
  <section
    class="fd-card"
    aria-labelledby="fd-device-title"
  >
    <div class="fd-card__head">
      <h2
        id="fd-device-title"
        class="fd-card__title"
      >
        设备清单
      </h2>
      <p
        v-if="!error && !loading"
        class="fd-card__meta"
        data-device-count
      >
        {{ devices.length }} 台
      </p>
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
        读取设备失败：{{ error }}
      </p>
      <button
        class="fd-button fd-button--quiet"
        type="button"
        :disabled="loading"
        :aria-busy="loading"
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
    <!-- 空态不是"卡片里的一句话"：没有内容时，这一屏就是引导页本身。 -->
    <div
      v-else-if="devices.length === 0"
      class="fd-blank"
      data-state="devices-empty"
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
          <rect
            x="2.5"
            y="4.5"
            width="19"
            height="12"
            rx="2"
          />
          <path d="M8 20h8" />
        </svg>
      </div>
      <h3 class="fd-blank__title">
        还没有设备接入
      </h3>
      <p class="fd-blank__body">
        设备端装好 fdnode，用它换一枚一次性令牌连上来。连上之后这里会显示在线状态、agent 列表和最近心跳。
      </p>
      <ol class="fd-blank__steps">
        <li>在「接入设备」生成一枚令牌</li>
        <li>在设备上执行 <code>fdnode join --hub … --token …</code></li>
        <li>回到这里确认设备已在线</li>
      </ol>
      <button
        class="fd-button fd-button--primary"
        type="button"
        data-empty-join
        @click="emit('open-join')"
      >
        去接入设备
      </button>
    </div>
    <p
      v-if="renameFeedback"
      class="fd-hint"
      role="status"
    >
      {{ renameFeedback }}
    </p>
    <div
      v-if="!error && !loading && devices.length > 0"
      class="fd-table-wrap"
    >
      <table class="fd-table">
        <thead>
          <tr>
            <th scope="col">
              设备
            </th>
            <th scope="col">
              状态
            </th>
            <th scope="col">
              版本
            </th>
            <th scope="col">
              更新阶段
            </th>
            <th scope="col">
              agent
            </th>
            <th scope="col">
              最近心跳
            </th>
            <th scope="col">
              首次接入
            </th>
            <th scope="col">
              操作
            </th>
          </tr>
        </thead>
        <tbody>
          <template
            v-for="device in devices"
            :key="device.node_id"
          >
            <tr>
              <td class="fd-table__id">
                <template v-if="editingNodeId === device.node_id">
                  <input
                    v-model="draftName"
                    class="fd-input"
                    :aria-label="`设备 ${device.node_id} 的显示名`"
                    maxlength="64"
                    @keyup.enter="submitRename(device.node_id)"
                    @keyup.esc="cancelRename"
                  >
                  <button
                    class="fd-button fd-button--quiet"
                    type="button"
                    :disabled="props.renamingNodeId !== null"
                    @click="submitRename(device.node_id)"
                  >
                    保存
                  </button>
                  <button
                    class="fd-button fd-button--quiet"
                    type="button"
                    @click="cancelRename"
                  >
                    取消
                  </button>
                </template>
                <template v-else>
                  <span class="fd-device-name">
                    <strong class="fd-device-name__label">{{ device.display_name || device.node_id }}</strong>
                    <code
                      v-if="device.display_name"
                      class="fd-device-name__id"
                    >{{ device.node_id }}</code>
                  </span>
                </template>
              </td>
              <td>
                <span
                  class="fd-status"
                  :class="STATUS_PRESENTATION[device.status].className"
                >
                  <span
                    class="fd-status-dot"
                    aria-hidden="true"
                  />
                  <span>{{ STATUS_PRESENTATION[device.status].label }}</span>
                </span>
              </td>
              <td class="fd-table__version">
                <code
                  data-device-version
                  :class="versionPresentation(device.node_version).className"
                  :title="versionPresentation(device.node_version).hint"
                >{{ versionPresentation(device.node_version).label }}</code>
              </td>
              <td class="fd-table__phase">
                <span
                  v-if="updatePhasePresentation(device.update_phase).label"
                  class="fd-update-phase"
                  :class="updatePhasePresentation(device.update_phase).className"
                  data-update-phase
                >{{ updatePhasePresentation(device.update_phase).label }}</span>
              </td>
              <td
                class="fd-table__agents"
                data-device-agents
              >
                {{ agentSummary(device.node_id) }}
              </td>
              <td class="fd-table__time">
                {{ device.last_heartbeat }}
              </td>
              <td class="fd-table__time">
                {{ device.created_at }}
              </td>
              <td>
                <button
                  class="fd-button fd-button--quiet"
                  type="button"
                  :disabled="props.renamingNodeId !== null"
                  @click="startRename(device)"
                >
                  改名
                </button>
                <button
                  v-if="device.status === DEVICE_STATUS_ONLINE"
                  class="fd-button fd-button--quiet"
                  type="button"
                  :aria-expanded="isExpanded(device.node_id)"
                  :aria-controls="`fd-agents-${device.node_id}`"
                  @click="emit('toggle-agents', device.node_id)"
                >
                  {{ isExpanded(device.node_id) ? '收起 agent' : '查看 agent' }}
                </button>
              </td>
            </tr>
            <tr
              v-if="isExpanded(device.node_id)"
              class="fd-device-expand-row"
            >
              <td colspan="8">
                <div class="fd-device-update-strip">
                  <span class="fd-device-update-strip__label">node 版本 / 更新阶段</span>
                  <code
                    data-expanded-version
                    :class="versionPresentation(device.node_version).className"
                    :title="versionPresentation(device.node_version).hint"
                  >{{ versionPresentation(device.node_version).label }}</code>
                  <span
                    v-if="updatePhasePresentation(device.update_phase).label"
                    class="fd-update-phase"
                    :class="updatePhasePresentation(device.update_phase).className"
                    data-expanded-phase
                  >{{ updatePhasePresentation(device.update_phase).label }}</span>
                  <span
                    v-else
                    class="fd-device-update-strip__empty"
                    data-expanded-phase
                  >—</span>
                </div>
                <AgentTable
                  :id="`fd-agents-${device.node_id}`"
                  :agents="agentsFor(device.node_id)"
                  :loading="agentsLoading === true"
                  :error="agentsError"
                  :node-id="device.node_id"
                  :rescanning="rescanningNodeId === device.node_id"
                  :rescan-feedback="rescanFeedback"
                  @retry="emit('refresh-agents', device.node_id)"
                  @rescan="emit('rescan', $event)"
                />
              </td>
            </tr>
          </template>
        </tbody>
      </table>
    </div>
  </section>
</template>
