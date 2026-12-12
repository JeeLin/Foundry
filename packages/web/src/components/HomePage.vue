<script lang="ts">
export function formatHomeTime(value: number): string {
  const date = new Date(value < 1_000_000_000_000 ? value * 1000 : value)
  return Number.isNaN(date.getTime()) ? '—' : date.toISOString()
}
</script>

<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { fetchProfiles, type HomeCardView, type HomeView, type ProfileView, type ProjectView } from '../api'
import {
  DRAFT_PROJECT_ID,
  parseHomeDraft,
  type HomeDraftPayload,
} from '../use-app-home'

interface Props {
  projects: ProjectView[]
  view: HomeView
  loading?: boolean
  error?: string
  feedback?: string
}

const props = withDefaults(defineProps<Props>(), {
  loading: false,
  error: undefined,
  feedback: undefined,
})

const emit = defineEmits<{
  (event: 'submit', payload: HomeDraftPayload): void
  (event: 'open-session', sessionId: string): void
  (event: 'open-new-session'): void
}>()

const projectId = ref<string>(DRAFT_PROJECT_ID)
const profileId = ref('')
const profileOptions = ref<ProfileView[]>([])
const profileLoading = ref(false)
const prompt = ref('')
const draftError = ref<string | undefined>(undefined)

const columns = computed(() => [
  { key: 'pending', label: '待办', empty: '暂无待办 — 在上面写一句话就能开始', cards: props.view.pending ?? [] },
  { key: 'running', label: '在跑', empty: '暂无在跑', cards: props.view.running ?? [] },
  { key: 'review', label: '待验收', empty: '暂无待验收', cards: props.view.review ?? [] },
])

watch(projectId, async (id) => {
  profileId.value = ''
  profileOptions.value = []
  if (id === DRAFT_PROJECT_ID) {
    return
  }
  profileLoading.value = true
  try {
    profileOptions.value = await fetchProfiles(id)
  } catch {
    profileOptions.value = []
  } finally {
    profileLoading.value = false
  }
})

function submit(): void {
  const result = parseHomeDraft(prompt.value, props.projects, projectId.value, profileId.value === '' ? undefined : profileId.value)
  if (!result.ok) {
    draftError.value = result.message
    return
  }
  draftError.value = undefined
  emit('submit', result.payload)
  prompt.value = ''
}

function projectLabel(card: HomeCardView): string {
  return props.projects.find((project) => project.project_id === card.project_id)?.name ?? '未归入项目 / 草稿'
}
</script>

<template>
  <section
    class="fd-page fd-home"
    data-testid="home-page"
  >
    <form
      class="fd-home__composer"
      data-testid="home-composer"
      @submit.prevent="submit"
    >
      <h2 class="fd-home__composer-title">
        今天要做什么
      </h2>
      <div class="fd-home__fields">
        <div class="fd-field fd-home__field">
          <label
            class="fd-label"
            for="fd-home-project"
          >
            项目
          </label>
          <select
            id="fd-home-project"
            v-model="projectId"
            class="fd-input"
          >
            <option :value="DRAFT_PROJECT_ID">
              未归入项目 / 草稿
            </option>
            <option
              v-for="project in props.projects"
              :key="project.project_id"
              :value="project.project_id"
            >
              {{ project.name }}
            </option>
          </select>
        </div>
        <div class="fd-field fd-home__field">
          <label
            class="fd-label"
            for="fd-home-profile"
          >
            环境档（可选）
          </label>
          <select
            id="fd-home-profile"
            v-model="profileId"
            class="fd-input"
            data-field="home-profile"
            :disabled="profileLoading || profileOptions.length === 0"
          >
            <option value="">
              不使用环境档
            </option>
            <option
              v-for="profile in profileOptions"
              :key="profile.profile_id"
              :value="profile.profile_id"
            >
              {{ profile.name }}
            </option>
          </select>
        </div>
        <div class="fd-field fd-home__field fd-home__field--prompt">
          <label
            class="fd-label"
            for="fd-home-prompt"
          >
            任务或对话
          </label>
          <input
            id="fd-home-prompt"
            v-model="prompt"
            class="fd-input"
            type="text"
            placeholder="写一句话，或输入 /项目名 再写要做的事"
          >
        </div>
        <div class="fd-home__actions">
          <button
            class="fd-button fd-button--primary"
            type="submit"
          >
            开始
          </button>
          <button
            id="fd-nav-conversation"
            class="fd-button fd-button--quiet"
            type="button"
            @click="emit('open-new-session')"
          >
            直接进对话
          </button>
        </div>
      </div>
      <p class="fd-home__hint">
        输入 /项目名 可指定项目；不填就进未归入项目 / 草稿。
      </p>
      <p
        v-if="draftError !== undefined"
        class="fd-error"
        role="alert"
        data-state="home-draft-error"
      >
        {{ draftError }}
      </p>
      <p
        v-else-if="props.feedback !== undefined"
        class="fd-state-line"
        data-state="home-feedback"
      >
        {{ props.feedback }}
      </p>
    </form>

    <p
      v-if="props.loading"
      class="fd-state-line"
      data-state="home-loading"
    >
      正在读取首页…
    </p>
    <p
      v-else-if="props.error !== undefined"
      class="fd-error"
      role="alert"
      data-state="home-error"
    >
      {{ props.error }}
    </p>
    <div
      v-else
      class="fd-home__columns"
    >
      <section
        v-for="column in columns"
        :key="column.key"
        class="fd-card fd-home__column"
        :data-column="column.key"
      >
        <h2 class="fd-home__column-title">
          {{ column.label }}
        </h2>
        <p
          v-if="column.cards.length === 0"
          class="fd-home__empty"
          data-state="home-column-empty"
        >
          {{ column.empty }}
        </p>
        <div
          v-else
          class="fd-home__cards"
        >
          <button
            v-for="card in column.cards"
            :key="card.session_id"
            class="fd-home__card"
            type="button"
            :data-session-id="card.session_id"
            @click="emit('open-session', card.session_id)"
          >
            <span class="fd-home__card-title">{{ card.title }}</span>
            <span class="fd-home__card-project">{{ projectLabel(card) }}</span>
            <span class="fd-home__card-meta">{{ card.prompt }}</span>
            <span
              v-if="card.done_when_description !== ''"
              class="fd-home__card-failure"
            >
              {{ card.done_when_description }}
            </span>
          </button>
        </div>
      </section>
    </div>

    <details class="fd-home__recent">
      <summary>
        最近对话
      </summary>
      <p
        v-if="(props.view.recent ?? []).length === 0"
        class="fd-home__empty"
        data-state="home-recent-empty"
      >
        暂无最近对话
      </p>
      <ul
        v-else
        class="fd-home__recent-list"
        data-testid="home-recent"
      >
        <li
          v-for="row in props.view.recent"
          :key="row.session_id"
        >
          <button
            class="fd-home__recent-row"
            type="button"
            :data-session-id="row.session_id"
            @click="emit('open-session', row.session_id)"
          >
            <span>{{ row.title }}</span>
            <span class="fd-home__card-meta">{{ row.prompt }}</span>
            <time :datetime="formatHomeTime(row.updated_at)">
              {{ formatHomeTime(row.updated_at) }}
            </time>
          </button>
        </li>
      </ul>
    </details>
  </section>
</template>
