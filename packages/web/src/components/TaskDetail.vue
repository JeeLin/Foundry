<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import {
  isKnownMaterializationState,
  parseMaterialization,
  type UpdateTaskAllowListsRequest,
  type AgentView,
  type BindingView,
  type DiffView,
  type ExecutionView,
  type RemoteView,
  type RepoCredentialView,
  type TaskView,
} from '../api'
import { executionStateLabel, TASK_STATE_PENDING, taskStateLabel } from '../stage1-state'
import { DEVICE_STATUS_ONLINE, type DeviceView } from '../device-status'
import {
  canPushRemote,
  DIVERGENCE_DIVERGED,
  DIVERGENCE_NOTICE,
  diffDivergenceText,
  diffText,
  divergenceEnvName,
  remoteSuggestion,
  remoteHeadAction,
  type RemoteHeadAction,
} from '../code-area'

interface Props {
  task: TaskView
  executions?: ExecutionView[]
  loading?: boolean
  error?: string
  devices?: DeviceView[]
  bindings?: BindingView[]
  agents?: AgentView[]
  allowListSaving?: boolean
  remotes?: RemoteView[]
  credentials?: RepoCredentialView[]
  diff?: DiffView | null
  diffLoading?: boolean
  diffError?: string
  feedback?: string
}

const props = withDefaults(defineProps<Props>(), {
  executions: () => [],
  loading: false,
  error: undefined,
  devices: () => [],
  bindings: () => [],
  agents: () => [],
  allowListSaving: false,
  remotes: () => [],
  credentials: () => [],
  diff: null,
  diffLoading: false,
  diffError: undefined,
  feedback: undefined,
})

const emit = defineEmits<{
  (event: 'push', remoteId: string): void
  (event: 'update-allow-lists', value: UpdateTaskAllowListsRequest): void
}>()

/** The drawer shows a code block only once a branch diff exists (or errors). */
const showBranchBlock = computed(
  () => props.diff !== null || props.diffLoading || props.diffError !== undefined,
)

/** The Hub only accepts allow-list edits while the task is still pending. */
const isPending = computed(() => props.task.state === TASK_STATE_PENDING)

function parseStringList(json: string): string[] {
  try {
    const parsed: unknown = JSON.parse(json)
    return Array.isArray(parsed)
      ? parsed.filter((item): item is string => typeof item === 'string')
      : []
  } catch {
    return []
  }
}

const savedNodeIds = computed(() => parseStringList(props.task.allowed_node_ids_json))
const savedAgentIds = computed(() => parseStringList(props.task.allowed_agent_ids_json))

/** Draft selection mirrors the server row; a fresh prop (open / save / poll)
 *  always wins over an unsaved local edit, matching the create-task form. */
const draftNodeIds = ref<string[]>([])
const draftAgentIds = ref<string[]>([])

watch(
  () => [props.task.task_id, props.task.allowed_node_ids_json, props.task.allowed_agent_ids_json] as const,
  () => {
    draftNodeIds.value = [...parseStringList(props.task.allowed_node_ids_json)]
    draftAgentIds.value = [...parseStringList(props.task.allowed_agent_ids_json)]
  },
  { immediate: true },
)

/** Options reuse the create-task scope: only devices bound to this project,
 *  with the online mark, and every scanned agent id once. */
const allowNodeOptions = computed(() => {
  const boundNodeIds = new Set(
    props.bindings
      .filter((binding) => binding.project_id === props.task.project_id)
      .map((binding) => binding.node_id),
  )
  const devicesByNodeId = new Map(props.devices.map((device) => [device.node_id, device]))
  const optionIds = new Set([...boundNodeIds, ...savedNodeIds.value])
  return [...optionIds].map((nodeId) => {
    const device = devicesByNodeId.get(nodeId)
    return {
      nodeId,
      label: `${device?.display_name || nodeId}（${device?.status === DEVICE_STATUS_ONLINE ? '在线' : '离线'}）`,
    }
  })
})

const allowAgentOptions = computed(() => {
  const agentIds = [...new Set([
    ...props.agents.map((agent) => agent.agent_id),
    ...savedAgentIds.value,
  ])]
  return agentIds.map((agentId) => ({ agentId, label: agentId }))
})

function sameIdSet(left: string[], right: string[]): boolean {
  if (left.length !== right.length) {
    return false
  }
  const rightSet = new Set(right)
  return left.every((id) => rightSet.has(id))
}

const allowListsDirty = computed(
  () => !sameIdSet(draftNodeIds.value, savedNodeIds.value)
    || !sameIdSet(draftAgentIds.value, savedAgentIds.value),
)

function allowListText(ids: string[]): string {
  return ids.length > 0 ? ids.join('、') : '（未设置）'
}

function submitAllowLists(): void {
  // isPending is unreachable here by construction (the save button only
  // renders in the pending group, and a disabled button cannot fire), so the
  // non-pending guard is intentionally omitted; dirty/saving guards remain.
  if (!allowListsDirty.value || props.allowListSaving) {
    return
  }
  emit('update-allow-lists', {
    allowed_node_ids: [...draftNodeIds.value],
    allowed_agent_ids: [...draftAgentIds.value],
  })
}

function pushAction(remote: RemoteView): RemoteHeadAction {
  return remoteHeadAction(remote, props.credentials.length)
}

function canPush(remote: RemoteView): boolean {
  return canPushRemote(remote) && props.diff !== null && props.diff.branch_name !== null
}

function materializationText(execution: ExecutionView): string {
  const info = parseMaterialization(execution.output_json)
  if (info.state === null) {
    return '无物化信息（该执行未记录物化结果）'
  }
  if (!isKnownMaterializationState(info.state)) {
    return `未知物化状态（${info.state}）${info.message !== null && info.message !== '' ? `：${info.message}` : ''}`
  }
  return info.message !== null && info.message !== '' ? `${info.state}：${info.message}` : info.state
}

const MATERIALIZATION_CLASS: Readonly<Record<string, string>> = {
  '已生效': 'fd-task-detail__materialization--verified',
  '已放置（未验证）': 'fd-task-detail__materialization--unverified',
  '不支持': 'fd-task-detail__materialization--unsupported',
}

function materializationClass(execution: ExecutionView): string {
  const info = parseMaterialization(execution.output_json)
  if (info.state === null) {
    return 'fd-task-detail__materialization--none'
  }
  return MATERIALIZATION_CLASS[info.state] ?? 'fd-task-detail__materialization--unsupported'
}
</script>

<template>
  <aside
    class="fd-card fd-task-detail"
    data-page="task-detail"
  >
    <header class="fd-task-detail__header">
      <strong class="fd-task-detail__title">{{ props.task.title }}</strong>
      <span
        class="fd-badge"
        :class="`fd-badge--${props.task.state}`"
        :data-task-state="props.task.state"
      >{{ taskStateLabel(props.task.state) }}</span>
    </header>
    <p class="fd-task-detail__prompt">
      {{ props.task.prompt }}
    </p>
    <dl class="fd-task-detail__facts">
      <div>
        <dt>验收说明</dt>
        <dd
          data-field="human-acceptance"
        >
          {{ props.task.done_when_description }}
        </dd>
      </div>
      <div v-if="props.task.failure_reason !== null && props.task.failure_reason !== ''">
        <dt>失败原因</dt>
        <dd
          class="fd-task-detail__failure"
          data-field="task-failure-reason"
        >
          {{ props.task.failure_reason }}
        </dd>
      </div>
    </dl>
    <h3 class="fd-task-detail__section-title">
      可执行范围（设备 / agent 白名单）
    </h3>
    <section
      v-if="isPending"
      class="fd-task-detail__allowlist-group"
      data-group="task-allowlist"
    >
      <fieldset class="fd-field fd-task-detail__allowlist">
        <legend class="fd-label">
          可执行设备（可多选）
        </legend>
        <label
          v-for="option in allowNodeOptions"
          :key="option.nodeId"
          class="fd-task-detail__allowlist-option"
        >
          <input
            v-model="draftNodeIds"
            type="checkbox"
            :value="option.nodeId"
            :data-field="`allow-node-${option.nodeId}`"
          >
          {{ option.label }}
        </label>
        <p
          v-if="allowNodeOptions.length === 0"
          class="fd-empty"
        >
          本项目尚未绑定设备
        </p>
      </fieldset>
      <fieldset class="fd-field fd-task-detail__allowlist">
        <legend class="fd-label">
          可执行 agent（可多选）
        </legend>
        <label
          v-for="option in allowAgentOptions"
          :key="option.agentId"
          class="fd-task-detail__allowlist-option"
        >
          <input
            v-model="draftAgentIds"
            type="checkbox"
            :value="option.agentId"
            :data-field="`allow-agent-${option.agentId}`"
          >
          {{ option.label }}
        </label>
        <p
          v-if="allowAgentOptions.length === 0"
          class="fd-empty"
        >
          尚未扫描到 agent
        </p>
      </fieldset>
      <div class="fd-task-detail__allowlist-actions">
        <button
          class="fd-button fd-button--primary"
          type="button"
          data-action="save-allow-lists"
          :disabled="!allowListsDirty || props.allowListSaving"
          @click="submitAllowLists"
        >
          保存白名单
        </button>
      </div>
      <p
        v-if="props.allowListSaving"
        class="fd-state-line"
        data-field="allowlist-saving"
      >
        正在保存白名单…
      </p>
    </section>
    <dl
      v-else
      class="fd-task-detail__facts"
      data-group="task-allowlist-readonly"
    >
      <div>
        <dt>可执行设备</dt>
        <dd data-field="allowed-node-readonly">
          {{ allowListText(savedNodeIds) }}
        </dd>
      </div>
      <div>
        <dt>可执行 agent</dt>
        <dd data-field="allowed-agent-readonly">
          {{ allowListText(savedAgentIds) }}
        </dd>
      </div>
    </dl>
    <p
      v-if="props.error !== undefined"
      class="fd-error"
      role="alert"
      data-field="detail-error"
    >
      {{ props.error }}
    </p>
    <p
      v-else-if="props.loading"
      class="fd-state-line"
      data-state="detail-loading"
    >
      正在读取执行记录…
    </p>
    <h3 class="fd-task-detail__section-title">
      执行 / 验收动作
    </h3>
    <p
      v-if="props.executions.length === 0"
      class="fd-empty"
    >
      还没有执行。
    </p>
    <section
      v-if="showBranchBlock"
      class="fd-task-detail__branch"
      data-group="task-branch"
    >
      <h3 class="fd-task-detail__section-title">
        代码变更
      </h3>
      <p
        v-if="props.diffLoading"
        class="fd-state-line"
        data-state="diff-loading"
      >
        正在读取 diff…
      </p>
      <p
        v-else-if="props.diffError !== undefined"
        class="fd-error"
        role="alert"
        data-field="diff-error"
      >
        {{ props.diffError }}
      </p>
      <template v-else-if="props.diff !== null">
        <dl class="fd-task-detail__facts">
          <div v-if="props.diff.branch_name !== null">
            <dt>分支</dt>
            <dd data-field="branch-name">
              {{ props.diff.branch_name }}
            </dd>
          </div>
          <div>
            <dt>基线</dt>
            <dd data-field="base-sha">
              {{ props.diff.base_sha }}
            </dd>
          </div>
          <div>
            <dt>head</dt>
            <dd data-field="head-sha">
              {{ props.diff.head_sha }}
            </dd>
          </div>
          <div v-if="diffDivergenceText(props.diff) !== null">
            <dt>分叉状态</dt>
            <dd
              class="fd-task-detail__divergence"
              data-field="diff-divergence"
            >
              {{ diffDivergenceText(props.diff) }}
            </dd>
          </div>
        </dl>
        <p
          v-if="props.diff.branch_name !== null && props.diff.divergence === DIVERGENCE_DIVERGED"
          class="fd-task-detail__divergence-hint"
          data-field="divergence-hint"
        >
          {{ DIVERGENCE_NOTICE }}。本地处理时先导出
          <code>{{ divergenceEnvName(props.diff.branch_name) }}</code>，处理完成后再推送。
        </p>
        <pre
          class="fd-task-detail__diff"
          data-field="diff-text"
        >{{ diffText(props.diff) }}</pre>
        <div
          v-if="props.remotes.length > 0"
          class="fd-task-detail__remotes"
          data-group="push-remotes"
        >
          <article
            v-for="remote in props.remotes"
            :key="remote.remote_id"
            class="fd-task-detail__remote"
            :data-remote-id="remote.remote_id"
          >
            <span>{{ remote.name }}</span>
            <span
              v-if="pushAction(remote) === 'configure'"
              class="fd-task-detail__remote-hint"
            >
              未绑定凭证，请先在项目页代码区添加凭证
            </span>
            <span
              v-else-if="pushAction(remote) === 'diverged'"
              class="fd-task-detail__remote-hint"
            >
              {{ DIVERGENCE_NOTICE }}
              <code
                v-if="remoteSuggestion(remote) !== null"
                data-field="remote-suggestion"
              >{{ remoteSuggestion(remote) }}</code>
            </span>
            <button
              v-else-if="canPush(remote)"
              class="fd-button fd-button--quiet"
              type="button"
              :data-action="`push-${remote.remote_id}`"
              @click="emit('push', remote.remote_id)"
            >
              推送分支
            </button>
          </article>
        </div>
      </template>
    </section>
    <p
      v-if="props.feedback !== undefined"
      class="fd-task-detail__diff-feedback"
      data-field="push-feedback"
    >
      {{ props.feedback }}
    </p>
    <div
      class="fd-task-detail__executions"
      data-group="executions"
    >
      <div class="fd-task-detail__execution-head">
        <span>执行</span>
        <span>设备 · agent</span>
        <span>状态</span>
        <span>原因 / 物化</span>
      </div>
      <article
        v-for="execution in props.executions"
        :key="execution.execution_id"
        class="fd-task-detail__execution"
        :data-execution-id="execution.execution_id"
      >
        <span class="fd-task-detail__execution-id">{{ execution.execution_id }}</span>
        <span>{{ execution.node_id }} / {{ execution.agent_id }}</span>
        <span class="fd-badge">{{ executionStateLabel(execution.state) }}</span>
        <span>
          <span>{{ execution.reason !== null && execution.reason !== '' ? execution.reason : '—' }}</span>
          <span
            class="fd-task-detail__materialization"
            :class="materializationClass(execution)"
            data-field="materialization"
          >{{ materializationText(execution) }}</span>
        </span>
      </article>
    </div>
  </aside>
</template>

<style scoped>
.fd-task-detail {
  min-width: 0;
}

.fd-task-detail__header {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
  justify-content: space-between;
}

.fd-task-detail__title {
  color: var(--fd-text);
  font-size: 14px;
}

.fd-task-detail__facts {
  margin: 0 0 12px;
}

.fd-task-detail__facts > div {
  margin-bottom: 10px;
}

.fd-task-detail__facts dt {
  margin-bottom: 4px;
  color: var(--fd-text-muted);
  font-size: 11px;
}

.fd-task-detail__facts dd {
  margin: 0;
  color: var(--fd-text-body);
  font-size: 12px;
  line-height: 1.6;
  white-space: pre-wrap;
}

.fd-task-detail__section-title {
  margin: 16px 0 8px;
  font-size: 13px;
  font-weight: var(--fd-font-weight-strong);
  color: var(--fd-text);
}

.fd-task-detail__allowlist-group {
  display: flex;
  flex-direction: column;
  gap: 6px;
  margin-bottom: 12px;
}

.fd-task-detail__allowlist {
  display: flex;
  flex-direction: column;
  gap: 6px;
  margin: 0;
  padding: 0;
  border: 0;
}

.fd-task-detail__allowlist-option {
  display: flex;
  align-items: center;
  gap: 8px;
}

.fd-task-detail__allowlist-actions {
  margin: 4px 0 0;
}

.fd-task-detail__execution-head,
.fd-task-detail__execution {
  display: grid;
  grid-template-columns: minmax(80px, 1fr) minmax(120px, 1.5fr) 64px minmax(80px, 1fr);
  gap: 8px;
  align-items: center;
  padding: 6px 0;
  border-bottom: 1px solid var(--fd-border);
  font-size: 11px;
}

.fd-task-detail__execution-head {
  color: var(--fd-text-muted);
}

.fd-task-detail__execution-id {
  color: var(--fd-text-muted);
}

.fd-task-detail__materialization {
  display: block;
  margin-top: 2px;
  color: var(--fd-text-muted);
}

.fd-task-detail__materialization--verified {
  color: var(--fd-success);
}

.fd-task-detail__materialization--unverified {
  color: var(--fd-warning);
}

.fd-task-detail__materialization--unsupported {
  color: var(--fd-danger);
}

@media (max-width: 560px) {
  .fd-task-detail__execution-head,
  .fd-task-detail__execution {
    grid-template-columns: 1fr 1fr;
  }
}
</style>
