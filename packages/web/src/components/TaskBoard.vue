<script setup lang="ts">
import type { ExecutionView, TaskView } from '../api'
import {
  TASK_STATE_DONE,
  TASK_STATE_FAILED,
  TASK_STATE_PENDING,
  TASK_STATE_QUEUED,
  TASK_STATE_REVIEW,
  TASK_STATE_RUNNING,
  executionStateLabel,
  taskStateLabel,
} from '../stage1-state'

interface Props {
  tasks?: TaskView[]
  executions?: ExecutionView[]
  projectName?: string
  loading?: boolean
  error?: string
  selectedTaskId?: string | null
}

const props = withDefaults(defineProps<Props>(), {
  tasks: () => [],
  executions: () => [],
  projectName: '',
  loading: false,
  error: undefined,
  selectedTaskId: null,
})

const emit = defineEmits<{
  (event: 'open-task', taskId: string): void
  (event: 'assign', taskId: string): void
  (event: 'retry', taskId: string): void
  (event: 'demote', taskId: string): void
}>()

const BOARD_COLUMNS = [
  {
    key: 'pending',
    label: '待办',
    states: [TASK_STATE_PENDING, TASK_STATE_QUEUED],
    collapsed: false,
  },
  { key: 'running', label: '在跑', states: [TASK_STATE_RUNNING], collapsed: false },
  { key: 'review', label: '待验收', states: [TASK_STATE_REVIEW], collapsed: false },
  { key: 'failed', label: '失败', states: [TASK_STATE_FAILED], collapsed: false },
  { key: 'done', label: '已完成（折叠）', states: [TASK_STATE_DONE], collapsed: true },
] as const

function tasksFor(states: readonly string[]): TaskView[] {
  return props.tasks.filter((task) => states.includes(task.state))
}

function latestExecutionFor(taskId: string): ExecutionView | null {
  return props.executions
    .filter((execution) => execution.task_id === taskId)
    .reduce<ExecutionView | null>((latest, execution) => {
      if (latest === null) {
        return execution
      }
      return execution.created_at > latest.created_at ? execution : latest
    }, null)
}

/** Wait time is derived only from the real `started_at` of a running execution. */
function waitSecondsFor(task: TaskView): number | null {
  const execution = latestExecutionFor(task.task_id)
  if (execution === null) {
    return null
  }
  if (typeof execution.started_at === 'number' && Number.isFinite(execution.started_at) && execution.state === TASK_STATE_RUNNING) {
    const startedAt = new Date(execution.started_at * 1000).getTime()
    if (!Number.isNaN(startedAt)) {
      return Math.max(0, Math.floor((Date.now() - startedAt) / 1000))
    }
  }
  return null
}

/** Last action reads only real ExecutionView fields: reason, then state label. */
function lastActionFor(task: TaskView): string {
  const execution = latestExecutionFor(task.task_id)
  if (execution === null) {
    return '等待中'
  }
  if (execution.reason !== null && execution.reason !== '') {
    return execution.reason
  }
  return executionStateLabel(execution.state)
}

function executionCount(taskId: string): number {
  return props.executions.filter((execution) => execution.task_id === taskId).length
}

</script>

<template>
  <section
    class="fd-project-board"
    data-page="task-board"
  >
    <header
      v-if="props.projectName !== ''"
      class="fd-project-board__header"
    >
      <h3 class="fd-project-board__title">
        {{ props.projectName }} · 任务看板
      </h3>
    </header>
    <p
      v-if="props.error !== undefined"
      class="fd-error"
      role="alert"
      data-field="task-error"
    >
      {{ props.error }}
    </p>
    <p
      v-else-if="props.loading"
      class="fd-state-line"
      data-state="task-loading"
    >
      正在读取任务…
    </p>

    <div
      class="fd-board fd-project-board__columns"
      data-group="task-columns"
    >
      <component
        :is="column.collapsed ? 'details' : 'section'"
        v-for="column in BOARD_COLUMNS"
        :key="column.key"
        class="fd-board__column fd-project-board__column"
        :class="{ 'fd-project-board__column--collapsed': column.collapsed }"
        :data-state-column="column.key"
      >
        <summary
          v-if="column.collapsed"
          class="fd-board__title"
        >
          {{ column.label }}
          <span class="fd-board__count">{{ tasksFor(column.states).length }}</span>
        </summary>
        <h3
          v-else
          class="fd-board__title"
        >
          {{ column.label }}
          <span class="fd-board__count">{{ tasksFor(column.states).length }}</span>
        </h3>
        <article
          v-for="task in tasksFor(column.states)"
          :key="task.task_id"
          class="fd-card fd-task__card fd-project-board__card"
          :class="{ 'fd-project-board__card--selected': task.task_id === props.selectedTaskId }"
          :data-task-id="task.task_id"
        >
          <div class="fd-task__card-head">
            <strong class="fd-task__title">{{ task.title }}</strong>
            <span
              class="fd-badge"
              :class="`fd-badge--${task.state}`"
              :data-task-state="task.state"
            >{{ taskStateLabel(task.state) }}</span>
          </div>
          <p
            class="fd-task__acceptance"
            data-field="human-acceptance"
          >
            {{ task.done_when_description }}
          </p>
          <div class="fd-project-board__card-meta">
            <span
              v-if="waitSecondsFor(task) !== null"
              class="fd-project-board__meta"
              data-field="task-wait-seconds"
            >等待 {{ waitSecondsFor(task) }} 秒</span>
            <span
              class="fd-project-board__meta"
              data-field="task-last-action"
            >最后动作：{{ lastActionFor(task) }}</span>
            <span
              v-if="task.failure_reason !== null && task.failure_reason !== ''"
              class="fd-project-board__failure"
              data-field="task-failure-reason"
            >{{ task.failure_reason }}</span>
          </div>
          <div class="fd-task__card-actions">
            <button
              v-if="!column.collapsed && task.state === TASK_STATE_PENDING"
              class="fd-button fd-button--quiet"
              type="button"
              :data-assign="task.task_id"
              @click="emit('assign', task.task_id)"
            >
              派发
            </button>
            <button
              v-if="!column.collapsed && task.state === TASK_STATE_FAILED"
              class="fd-button fd-button--quiet"
              type="button"
              :data-retry="task.task_id"
              @click="emit('retry', task.task_id)"
            >
              重试
            </button>
            <button
              v-if="!column.collapsed && (task.state === TASK_STATE_PENDING || task.state === TASK_STATE_REVIEW)"
              class="fd-button fd-button--quiet"
              type="button"
              :data-demote="task.task_id"
              @click="emit('demote', task.task_id)"
            >
              退回对话
            </button>
            <button
              class="fd-button fd-button--quiet"
              type="button"
              :data-open-task="task.task_id"
              @click="emit('open-task', task.task_id)"
            >
              详情（{{ executionCount(task.task_id) }}）
            </button>
          </div>
        </article>
      </component>
    </div>
  </section>
</template>

<style scoped>
.fd-project-board {
  min-width: 0;
  width: 100%;
}

.fd-project-board__header {
  margin: 0 0 8px;
}

.fd-project-board__title {
  margin: 0;
  font-size: 13px;
  font-weight: var(--fd-font-weight-strong);
  color: var(--fd-text);
}

.fd-project-board__columns {
  display: flex;
  gap: 12px;
  align-items: stretch;
  overflow-x: auto;
  padding-bottom: 8px;
  scroll-snap-type: x proximity;
}

.fd-project-board__column {
  flex: 1 1 0;
  min-width: 180px;
  min-height: 220px;
  max-height: min(70vh, 720px);
  overflow-y: auto;
  scroll-snap-align: start;
}

.fd-project-board__column--collapsed > summary {
  cursor: pointer;
}

.fd-project-board__card {
  margin-bottom: 8px;
  scroll-snap-align: start;
}

.fd-project-board__card--selected {
  border-color: var(--fd-accent);
}

.fd-task__acceptance {
  margin: 6px 0;
  color: var(--fd-text-body);
  font-size: 12px;
  line-height: 1.5;
}

.fd-project-board__card-meta {
  display: flex;
  flex-wrap: wrap;
  gap: 4px 12px;
  margin: 6px 0;
  color: var(--fd-text-muted);
  font-size: 11px;
}

.fd-project-board__meta {
  white-space: nowrap;
}

.fd-project-board__failure {
  flex-basis: 100%;
  color: var(--fd-danger);
}

@media (max-width: 900px) {
  .fd-project-board__column {
    flex: 0 0 240px;
  }
}
</style>
