<script setup lang="ts">
import type { ExecutionView, TaskView } from '../api'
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
        <dt>完成口径</dt>
        <dd data-field="done-when-description">
          {{ props.task.done_when_description }}
        </dd>
      </div>
      <div>
        <dt>验收脚本</dt>
        <dd data-field="done-when-criteria">
          {{ props.task.done_when_criteria?.trim() || '—' }}
        </dd>
      </div>
      <div>
        <dt>人工验收</dt>
        <dd data-field="human-acceptance">
          {{ props.task.needs_human_acceptance ? '需要' : '不需要' }}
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
      执行记录
    </h3>
    <p
      v-if="props.executions.length === 0"
      class="fd-empty"
    >
      还没有执行。
    </p>
    <article
      v-for="execution in props.executions"
      :key="execution.execution_id"
      class="fd-task-detail__execution"
      :data-execution-id="execution.execution_id"
    >
      <span class="fd-badge">{{ executionStateLabel(execution.state) }}</span>
      <span>{{ execution.node_id }} / {{ execution.agent_id }}</span>
      <span v-if="execution.reason !== null && execution.reason !== ''">{{ execution.reason }}</span>
    </article>
  </aside>
</template>
