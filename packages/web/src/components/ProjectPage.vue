<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { isProjectArchived, type BindingView, type ExecutionView, type ProjectView, type TaskView } from '../api'
import TaskBoard from './TaskBoard.vue'

interface Props {
  projects?: ProjectView[]
  bindings?: BindingView[]
  loading?: boolean
  error?: string
  selectedProjectId?: string | null
  tasks?: TaskView[]
  executions?: ExecutionView[]
  selectedTaskId?: string | null
}

type Mode = 'list' | 'board' | 'new-project' | 'new-task'

interface TaskDraft {
  title: string
  prompt: string
  done_when_description: string
}

const props = withDefaults(defineProps<Props>(), {
  projects: () => [],
  bindings: () => [],
  loading: false,
  error: undefined,
  selectedProjectId: null,
  tasks: () => [],
  executions: () => [],
  selectedTaskId: null,
})

const emit = defineEmits<{
  (event: 'create-project', value: { name: string, has_code: boolean }): void
  (event: 'open-task', projectId: string): void
  (event: 'select-project', projectId: string): void
  (event: 'archive-project', projectId: string): void
  (event: 'restore-project', projectId: string): void
  (event: 'new-task'): void
  (event: 'create-task', value: TaskDraft): void
  (event: 'assign', taskId: string): void
  (event: 'demote-task', taskId: string): void
  (event: 'retry', taskId: string): void
  (event: 'open-task-detail', taskId: string): void
  (event: 'close-task-detail'): void
}>()

const mode = ref<Mode>(props.selectedProjectId !== null && props.selectedProjectId !== '' ? 'board' : 'list')
const name = ref('')
const hasCode = ref(false)
const taskTitle = ref('')
const taskPrompt = ref('')
const taskAcceptance = ref('')
/** Two-step archive confirmation: the first click arms, the second emits. */
const archiveConfirming = ref(false)

watch(
  () => props.selectedProjectId,
  (projectId) => {
    archiveConfirming.value = false
    const hasSelection = projectId !== null && projectId !== ''
    if (hasSelection && (mode.value === 'list' || mode.value === 'board')) {
      mode.value = 'board'
    } else if (!hasSelection && mode.value === 'board') {
      mode.value = 'list'
    }
  },
)

function onArchiveClick(): void {
  if (!archiveConfirming.value) {
    archiveConfirming.value = true
    return
  }
  archiveConfirming.value = false
  emit('archive-project', props.selectedProjectId as string)
}

function onDrawerKeydown(event: KeyboardEvent): void {
  if (event.key === 'Escape' && props.selectedTaskId !== null && props.selectedTaskId !== '' && props.selectedTaskId !== undefined) {
    emit('close-task-detail')
  }
}

onMounted(() => {
  window.addEventListener('keydown', onDrawerKeydown)
})

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onDrawerKeydown)
})

const activeProjects = computed(() => props.projects.filter((project) => !isProjectArchived(project)))
const archivedProjects = computed(() => props.projects.filter((project) => isProjectArchived(project)))
const selectedProject = computed(() => props.projects.find((project) => project.project_id === props.selectedProjectId) ?? null)

function bindingsFor(projectId: string): BindingView[] {
  return props.bindings.filter((binding) => binding.project_id === projectId)
}

function submitProject(): void {
  const trimmed = name.value.trim()
  if (trimmed === '') {
    return
  }
  emit('create-project', { name: trimmed, has_code: hasCode.value })
  name.value = ''
  hasCode.value = false
  mode.value = 'list'
}

function submitTask(): void {
  if (taskTitle.value.trim() === '' || taskPrompt.value.trim() === '' || taskAcceptance.value.trim() === '') {
    return
  }
  emit('create-task', {
    title: taskTitle.value.trim(),
    prompt: taskPrompt.value.trim(),
    done_when_description: taskAcceptance.value.trim(),
  })
  taskTitle.value = ''
  taskPrompt.value = ''
  taskAcceptance.value = ''
  mode.value = 'board'
}

function onSwitchProject(event: Event): void {
  const target = event.target
  if (target instanceof HTMLSelectElement && target.value !== '') {
    emit('select-project', target.value)
  }
}

function openNewProject(): void {
  name.value = ''
  hasCode.value = false
  mode.value = 'new-project'
}

function openNewTask(): void {
  taskTitle.value = ''
  taskPrompt.value = ''
  taskAcceptance.value = ''
  mode.value = 'new-task'
  emit('new-task')
}

function backToBoard(): void {
  mode.value = props.selectedProjectId !== null && props.selectedProjectId !== '' ? 'board' : 'list'
}
</script>

<template>
  <section
    class="fd-page fd-project"
    data-page="project-page"
  >
    <template v-if="mode === 'new-project'">
      <header class="fd-project__header">
        <h2 class="fd-project__title">
          新建项目
        </h2>
      </header>
      <form
        class="fd-card fd-project__form"
        data-field="create-project"
        @submit.prevent="submitProject"
      >
        <label
          class="fd-field"
          for="fd-project-name"
        >
          <span class="fd-label">项目名称</span>
          <input
            id="fd-project-name"
            v-model="name"
            class="fd-input"
            type="text"
            required
            maxlength="120"
            placeholder="例如：Foundry Core"
          >
        </label>
        <label
          class="fd-field fd-project__code-toggle"
          for="fd-project-has-code"
        >
          <span class="fd-label">启用代码区</span>
          <span class="fd-project__toggle-row">
            <input
              id="fd-project-has-code"
              v-model="hasCode"
              type="checkbox"
            >
            <span class="fd-project__hint">
              为项目启用代码区。代码区将在下一阶段提供。
            </span>
          </span>
        </label>
        <div class="fd-project__form-actions">
          <button
            class="fd-button fd-button--quiet"
            type="button"
            @click="backToBoard"
          >
            返回
          </button>
          <button
            class="fd-button fd-button--primary"
            type="submit"
            :disabled="props.loading"
          >
            创建项目
          </button>
        </div>
      </form>
      <p
        v-if="props.error !== undefined"
        class="fd-error"
        role="alert"
        data-field="project-error"
      >
        {{ props.error }}
      </p>
      <p
        v-else-if="props.loading"
        class="fd-state-line"
        data-state="project-loading"
      >
        正在读取项目…
      </p>
    </template>

    <template v-else-if="mode === 'new-task'">
      <header class="fd-project__header">
        <h2 class="fd-project__title">
          新建任务
        </h2>
      </header>
      <form
        class="fd-card fd-project__form"
        data-field="create-task"
        @submit.prevent="submitTask"
      >
        <label
          class="fd-field"
          for="fd-task-title"
        >
          <span class="fd-label">标题</span>
          <input
            id="fd-task-title"
            v-model="taskTitle"
            class="fd-input"
            type="text"
            required
            maxlength="200"
            placeholder="例如：修 session/resume 导入"
          >
        </label>
        <label
          class="fd-field"
          for="fd-task-prompt"
        >
          <span class="fd-label">任务内容</span>
          <textarea
            id="fd-task-prompt"
            v-model="taskPrompt"
            class="fd-input fd-textarea"
            rows="6"
            required
            placeholder="写给 agent 的具体指令"
          />
        </label>
        <label
          class="fd-field"
          for="fd-task-acceptance"
        >
          <span class="fd-label">验收说明</span>
          <textarea
            id="fd-task-acceptance"
            v-model="taskAcceptance"
            class="fd-input fd-textarea"
            rows="3"
            required
            placeholder="一句话说明什么结果算完成"
          />
        </label>
        <div class="fd-project__form-actions">
          <button
            class="fd-button fd-button--quiet"
            type="button"
            @click="backToBoard"
          >
            返回
          </button>
          <button
            class="fd-button fd-button--primary"
            type="submit"
            :disabled="props.loading"
          >
            创建任务
          </button>
        </div>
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
        正在创建任务…
      </p>
    </template>

    <template v-else-if="mode === 'board'">
      <header class="fd-project__header">
        <div class="fd-project__title-row">
          <h2 class="fd-project__title">
            {{ selectedProject?.name ?? '项目' }}
          </h2>
          <label
            class="fd-field fd-project__switch"
            for="fd-project-switch"
          >
            <span class="fd-visually-hidden">项目</span>
            <select
              id="fd-project-switch"
              class="fd-input"
              :value="props.selectedProjectId ?? ''"
              data-field="project-switch"
              @change="onSwitchProject"
            >
              <option
                value=""
                disabled
              >选择项目</option>
              <option
                v-for="project in activeProjects"
                :key="project.project_id"
                :value="project.project_id"
              >
                {{ project.name }}
              </option>
            </select>
          </label>
        </div>
        <div class="fd-project__toolbar">
          <button
            v-if="props.selectedProjectId"
            class="fd-button fd-button--quiet"
            :class="{ 'fd-button--danger': archiveConfirming }"
            type="button"
            :aria-pressed="archiveConfirming ? 'true' : 'false'"
            data-field="archive-project"
            @click="onArchiveClick"
          >
            {{ archiveConfirming ? '确认归档？' : '归档项目' }}
          </button>
          <button
            class="fd-button fd-button--quiet"
            type="button"
            data-field="new-project"
            @click="openNewProject"
          >
            新建项目
          </button>
          <button
            class="fd-button fd-button--primary"
            type="button"
            data-field="new-task"
            @click="openNewTask"
          >
            + 新建任务
          </button>
        </div>
      </header>
      <p
        v-if="props.error !== undefined"
        class="fd-error"
        role="alert"
        data-field="project-error"
      >
        {{ props.error }}
      </p>
      <p
        v-else-if="props.loading"
        class="fd-state-line"
        data-state="project-loading"
      >
        正在读取任务…
      </p>
      <TaskBoard
        :tasks="props.tasks"
        :executions="props.executions"
        :project-name="selectedProject?.name ?? ''"
        :loading="props.loading"
        :error="props.error"
        :selected-task-id="props.selectedTaskId"
        @open-task="emit('open-task-detail', $event)"
        @assign="emit('assign', $event)"
        @retry="emit('retry', $event)"
        @demote="emit('demote-task', $event)"
      />
      <template v-if="$slots.detail !== undefined && props.selectedTaskId !== null && props.selectedTaskId !== undefined">
        <div
          class="fd-task-drawer-backdrop"
          data-field="task-detail-region"
          @click.self="emit('close-task-detail')"
        >
          <aside
            class="fd-task-drawer"
            role="dialog"
            aria-modal="true"
            aria-label="任务详情"
          >
            <button
              class="fd-task-drawer__close"
              type="button"
              aria-label="关闭任务详情"
              data-action="close-task-detail"
              @click="emit('close-task-detail')"
            >
              ×
            </button>
            <slot name="detail" />
          </aside>
        </div>
      </template>
    </template>

    <template v-else>
      <header class="fd-project__header">
        <h2 class="fd-project__title">
          项目
        </h2>
        <div class="fd-project__toolbar">
          <button
            class="fd-button fd-button--quiet"
            type="button"
            data-field="new-project"
            @click="openNewProject"
          >
            新建项目
          </button>
        </div>
      </header>
      <p
        v-if="props.error !== undefined"
        class="fd-error"
        role="alert"
        data-field="project-error"
      >
        {{ props.error }}
      </p>
      <p
        v-else-if="props.loading"
        class="fd-state-line"
        data-state="project-loading"
      >
        正在读取项目…
      </p>

      <section
        class="fd-project__section"
        data-group="active-projects"
      >
        <h3 class="fd-project__section-title">
          在用
        </h3>
        <p
          v-if="activeProjects.length === 0 && !props.loading"
          class="fd-empty"
        >
          还没有项目
        </p>
        <article
          v-for="project in activeProjects"
          :key="project.project_id"
          class="fd-card fd-project__card"
          :data-project-id="project.project_id"
        >
          <div class="fd-project__card-main">
            <strong class="fd-project__name">{{ project.name }}</strong>
            <span class="fd-project__meta">
              代码区{{ project.has_code ? '已启用' : '未启用' }} · {{ project.project_id }}
            </span>
          </div>
          <div class="fd-project__bindings">
            <span class="fd-project__bindings-title">固定目录</span>
            <p
              v-if="bindingsFor(project.project_id).length === 0"
              class="fd-project__bindings-empty"
            >
              尚未绑定设备
            </p>
            <p
              v-for="binding in bindingsFor(project.project_id)"
              :key="binding.binding_id"
              class="fd-project__binding"
            >
              {{ binding.node_id }} → {{ binding.root_path }}
            </p>
          </div>
          <button
            class="fd-button fd-button--quiet"
            type="button"
            :data-open-task="project.project_id"
            @click="emit('open-task', project.project_id)"
          >
            查看任务
          </button>
        </article>
      </section>

      <section
        v-if="archivedProjects.length > 0"
        class="fd-project__section"
        data-group="archived-projects"
      >
        <h3 class="fd-project__section-title">
          已归档
        </h3>
        <div
          v-for="project in archivedProjects"
          :key="project.project_id"
          class="fd-project__archived-row"
          :data-archived-project-id="project.project_id"
        >
          <span class="fd-project__archived">
            {{ project.name }} · {{ project.project_id }}
          </span>
          <button
            class="fd-button fd-button--quiet"
            type="button"
            data-field="restore-project"
            :data-restore-project="project.project_id"
            @click="emit('restore-project', project.project_id)"
          >
            还原
          </button>
        </div>
      </section>
    </template>
  </section>
</template>

<style scoped>
.fd-project {
  min-width: 0;
}

.fd-project__header {
  display: flex;
  flex-wrap: wrap;
  gap: 12px;
  align-items: flex-end;
  justify-content: space-between;
  margin-bottom: 16px;
}

.fd-project__title {
  margin: 0;
  font-size: 18px;
  font-weight: var(--fd-font-weight-strong);
  color: var(--fd-text);
}

.fd-project__title-row {
  display: flex;
  flex-wrap: wrap;
  gap: 8px 12px;
  align-items: center;
  min-width: 0;
}

.fd-project__toolbar {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: flex-end;
}

.fd-project__switch {
  min-width: 180px;
}

.fd-project__archived-row {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
  justify-content: space-between;
}

.fd-project__form {
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.fd-project__code-toggle .fd-project__toggle-row {
  display: flex;
  gap: 8px;
  align-items: flex-start;
}

.fd-project__hint {
  color: var(--fd-text-muted);
  font-size: 12px;
  line-height: 1.5;
}

.fd-project__form-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  justify-content: flex-end;
}

.fd-project__section {
  margin-top: 24px;
}

.fd-project__section-title {
  margin: 0 0 12px;
  font-size: 13px;
  font-weight: var(--fd-font-weight-strong);
  color: var(--fd-text);
}

.fd-project__card {
  display: flex;
  flex-wrap: wrap;
  gap: 12px;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 8px;
}

.fd-project__card-main {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
}

.fd-project__name {
  color: var(--fd-text);
  font-size: 14px;
}

.fd-project__meta,
.fd-project__bindings-title,
.fd-project__binding,
.fd-project__bindings-empty,
.fd-project__archived {
  color: var(--fd-text-muted);
  font-size: 12px;
}

.fd-project__bindings {
  flex: 1 1 220px;
  min-width: 0;
}

.fd-project__bindings-title {
  display: block;
  margin-bottom: 4px;
}

.fd-project__binding,
.fd-project__bindings-empty,
.fd-project__archived {
  margin: 2px 0;
}

.fd-task-drawer-backdrop {
  position: fixed;
  inset: 0;
  z-index: 50;
  background: var(--fd-backdrop);
}

.fd-task-drawer {
  position: fixed;
  top: 0;
  right: 0;
  z-index: 51;
  box-sizing: border-box;
  width: min(520px, 100vw);
  height: 100dvh;
  overflow-y: auto;
  padding: var(--fd-space-5);
  background: var(--fd-bg);
  border-left: 1px solid var(--fd-border);
  box-shadow: var(--fd-shadow-drawer);
  min-width: 0;
}

.fd-task-drawer__close {
  position: absolute;
  top: var(--fd-space-3, 12px);
  right: var(--fd-space-3, 12px);
  width: 28px;
  height: 28px;
  padding: 0;
  color: var(--fd-text-body);
  font-family: var(--fd-font-mono, monospace);
  font-size: 18px;
  line-height: 1;
  background: transparent;
  border: 1px solid var(--fd-border);
  border-radius: 4px;
  cursor: pointer;
}

.fd-task-drawer__close:focus-visible {
  outline: 2px solid var(--fd-accent);
  outline-offset: 2px;
}

@media (max-width: 640px) {
  .fd-task-drawer {
    width: 100vw;
    border-left: none;
    padding: var(--fd-space-4, 16px);
  }
}

@media (max-width: 560px) {
  .fd-project__switch {
    width: 100%;
  }
}
</style>
