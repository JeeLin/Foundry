<script setup lang="ts">
import { parseMaterialization, isKnownMaterializationState, type ExecutionView, type TaskView } from '../api'
import { executionStateLabel, taskStateLabel } from '../stage1-state'

interface Props {
  task: TaskView
  executions?: ExecutionView[]
  loading?: boolean
  error?: string
}

const props = withDefaults(defineProps<Props>(), {
  executions: () => [],
  loading: false,
  error: undefined,
})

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
    <div
      v-else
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
