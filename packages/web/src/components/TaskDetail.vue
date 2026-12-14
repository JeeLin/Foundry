<script setup lang="ts">
import { computed } from 'vue'
import {
  isKnownMaterializationState,
  parseMaterialization,
  type DiffView,
  type ExecutionView,
  type RemoteView,
  type RepoCredentialView,
  type TaskView,
} from '../api'
import { executionStateLabel, taskStateLabel } from '../stage1-state'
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
  remotes: () => [],
  credentials: () => [],
  diff: null,
  diffLoading: false,
  diffError: undefined,
  feedback: undefined,
})

const emit = defineEmits<{
  (event: 'push', remoteId: string): void
}>()

/** The drawer shows a code block only once a branch diff exists (or errors). */
const showBranchBlock = computed(
  () => props.diff !== null || props.diffLoading || props.diffError !== undefined,
)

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
