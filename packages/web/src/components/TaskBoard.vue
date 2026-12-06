<script setup lang="ts">
import { ref } from 'vue'
import type { ExecutionView, TaskView } from '../api'
import {
  TASK_STATES,
  taskStateLabel,
} from '../stage1-state'

interface Props {
  tasks?: TaskView[]
  executions?: ExecutionView[]
  projectName?: string
  loading?: boolean
  error?: string
}

const props = withDefaults(defineProps<Props>(), {
  tasks: () => [],
  executions: () => [],
  projectName: '',
  loading: false,
  error: undefined,
})

const emit = defineEmits<{
  (event: 'create-task', value: {
    title: string
    prompt: string
    done_when_description: string
    done_when_criteria: string
  }): void
  (event: 'assign', taskId: string): void
  (event: 'retry', taskId: string): void
  (event: 'open-task', taskId: string): void
}>()

const title = ref('')
const prompt = ref('')
const doneWhenDescription = ref('')
const doneWhenCriteria = ref('')

function hasCriteria(task: TaskView): boolean {
  return typeof task.done_when_criteria === 'string' && task.done_when_criteria.trim() !== ''
}

function executionsFor(taskId: string): ExecutionView[] {
  return props.executions.filter((execution) => execution.task_id === taskId)
}

function submit(): void {
  if (title.value.trim() === '' || prompt.value.trim() === '' || doneWhenDescription.value.trim() === '') {
    return
  }
  emit('create-task', {
    title: title.value.trim(),
    prompt: prompt.value.trim(),
    done_when_description: doneWhenDescription.value.trim(),
    done_when_criteria: doneWhenCriteria.value.trim(),
  })
  title.value = ''
  prompt.value = ''
  doneWhenDescription.value = ''
  doneWhenCriteria.value = ''
}
</script>

<template>
  <section
    class="fd-page fd-page--tasks"
    data-page="task-board"
  >
    <header class="fd-page__header">
      <h2 class="fd-page__title">
        {{ props.projectName !== '' ? `${props.projectName} · 任务看板` : '任务看板' }}
      </h2>
      <p class="fd-page__description">
        任务按状态推进。失败原因和验收口径直接写在卡片上，不编造百分比。
      </p>
    </header>

    <form
      class="fd-card fd-task__form"
      data-field="create-task"
      @submit.prevent="submit"
    >
      <div class="fd-task__form-row">
        <label
          class="fd-field"
          for="fd-task-title"
        >
          <span class="fd-label">任务标题</span>
          <input
            id="fd-task-title"
            v-model="title"
            class="fd-input"
            type="text"
            required
            maxlength="200"
            placeholder="例如：整理本月账单"
          >
        </label>
        <label
          class="fd-field"
          for="fd-task-done-description"
        >
          <span class="fd-label">完成口径</span>
          <input
            id="fd-task-done-description"
            v-model="doneWhenDescription"
            class="fd-input"
            type="text"
            required
            maxlength="500"
            placeholder="一句话说明什么算做完"
          >
        </label>
      </div>
      <label
        class="fd-field"
        for="fd-task-prompt"
      >
        <span class="fd-label">任务指令</span>
        <textarea
          id="fd-task-prompt"
          v-model="prompt"
          class="fd-input fd-textarea"
          rows="3"
          required
          placeholder="交给 agent 的具体指令"
        />
      </label>
      <label
        class="fd-field"
        for="fd-task-criteria"
      >
        <span class="fd-label">验收脚本（可选，填了就不需人工验收）</span>
        <input
          id="fd-task-criteria"
          v-model="doneWhenCriteria"
          class="fd-input"
          type="text"
          maxlength="500"
          placeholder="例如：bun test"
        >
      </label>
      <button
        class="fd-button fd-button--primary"
        type="submit"
        :disabled="props.loading"
      >
        新建任务
      </button>
    </form>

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
      class="fd-board"
      data-group="task-columns"
    >
      <section
        v-for="state in TASK_STATES"
        :key="state"
        class="fd-board__column"
        :data-state-column="state"
      >
        <h3 class="fd-board__title">
          {{ taskStateLabel(state) }}
          <span class="fd-board__count">{{ props.tasks.filter((task) => task.state === state).length }}</span>
        </h3>
        <article
          v-for="task in props.tasks.filter((item) => item.state === state)"
          :key="task.task_id"
          class="fd-card fd-task__card"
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
          <p class="fd-task__criteria">
            {{ task.done_when_description }}
          </p>
          <span
            v-if="task.needs_human_acceptance && !hasCriteria(task)"
            class="fd-badge fd-badge--review"
            data-field="human-acceptance"
          >需人工验收</span>
          <p
            v-if="task.failure_reason !== null && task.failure_reason !== ''"
            class="fd-task__failure"
            data-field="task-failure-reason"
          >
            {{ task.failure_reason }}
          </p>
          <div class="fd-task__card-actions">
            <button
              v-if="task.state === 'pending'"
              class="fd-button fd-button--quiet"
              type="button"
              :data-assign="task.task_id"
              @click="emit('assign', task.task_id)"
            >
              派发
            </button>
            <button
              v-if="task.state === 'failed'"
              class="fd-button fd-button--quiet"
              type="button"
              :data-retry="task.task_id"
              @click="emit('retry', task.task_id)"
            >
              重试
            </button>
            <button
              class="fd-button fd-button--quiet"
              type="button"
              :data-open-task="task.task_id"
              @click="emit('open-task', task.task_id)"
            >
              详情（{{ executionsFor(task.task_id).length }}）
            </button>
          </div>
        </article>
      </section>
    </div>
  </section>
</template>
