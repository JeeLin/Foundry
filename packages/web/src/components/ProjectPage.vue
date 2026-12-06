<script setup lang="ts">
import { computed, ref } from 'vue'
import type { BindingView, ProjectView } from '../api'
import {
  PROJECT_SHAPES,
  PROJECT_SHAPE_CENTER,
  PROJECT_STATUS_ARCHIVED,
  projectShapeLabel,
} from '../stage1-state'

interface Props {
  projects?: ProjectView[]
  bindings?: BindingView[]
  loading?: boolean
  error?: string
}

const props = withDefaults(defineProps<Props>(), {
  projects: () => [],
  bindings: () => [],
  loading: false,
  error: undefined,
})

const emit = defineEmits<{
  (event: 'create-project', value: { name: string, shape: string }): void
  (event: 'open-task', projectId: string): void
}>()

const name = ref('')
const shape = ref<string>(PROJECT_SHAPE_CENTER)

const activeProjects = computed(() => props.projects.filter((project) => project.status !== PROJECT_STATUS_ARCHIVED))
const archivedProjects = computed(() => props.projects.filter((project) => project.status === PROJECT_STATUS_ARCHIVED))

function bindingsFor(projectId: string): BindingView[] {
  return props.bindings.filter((binding) => binding.project_id === projectId)
}

function submit(): void {
  const trimmed = name.value.trim()
  if (trimmed === '') {
    return
  }
  emit('create-project', { name: trimmed, shape: shape.value })
  name.value = ''
  shape.value = PROJECT_SHAPE_CENTER
}
</script>

<template>
  <section
    class="fd-page fd-page--projects"
    data-page="project-page"
  >
    <header class="fd-page__header">
      <h2 class="fd-page__title">
        项目
      </h2>
      <p class="fd-page__description">
        先建项目，再派任务。项目形态决定设备的工作目录，不在这里编进度。
      </p>
    </header>

    <form
      class="fd-card fd-project__form"
      data-field="create-project"
      @submit.prevent="submit"
    >
      <div class="fd-project__form-row">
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
            placeholder="例如：资料整理"
          >
        </label>
        <label
          class="fd-field"
          for="fd-project-shape"
        >
          <span class="fd-label">形态</span>
          <select
            id="fd-project-shape"
            v-model="shape"
            class="fd-input"
          >
            <option
              v-for="candidate in PROJECT_SHAPES"
              :key="candidate"
              :value="candidate"
            >
              {{ projectShapeLabel(candidate) }}
            </option>
          </select>
        </label>
        <button
          class="fd-button fd-button--primary fd-project__submit"
          type="submit"
          :disabled="props.loading"
        >
          新建项目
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
        还没有项目。先给第一批任务建一个归属。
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
            {{ projectShapeLabel(project.shape) }} · {{ project.project_id }}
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
      <p
        v-for="project in archivedProjects"
        :key="project.project_id"
        class="fd-project__archived"
      >
        {{ project.name }} · {{ project.project_id }}
      </p>
    </section>
  </section>
</template>
