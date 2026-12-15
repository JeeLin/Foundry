<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import {
  isProjectArchived,
  type AgentView,
  type BindingView,
  type CreateCredentialRequest,
  type CreateRemoteRequest,
  type ExecutionView,
  type OutboxEntryView,
  type ProjectRepoView,
  type ProjectView,
  type RemoteView,
  type RepoCredentialView,
  type TaskView,
} from '../api'
import { DEVICE_STATUS_ONLINE, type DeviceView } from '../device-status'
import {
  canSubmitCredential,
  canSubmitRemote,
  credentialSummary,
  divergenceText,
  remoteSuggestion,
  shouldOfferRepoCreate,
  syncStateHint,
} from '../code-area'
import TaskBoard from './TaskBoard.vue'

interface Props {
  projects?: ProjectView[]
  bindings?: BindingView[]
  devices?: DeviceView[]
  agents?: AgentView[]
  loading?: boolean
  error?: string
  selectedProjectId?: string | null
  tasks?: TaskView[]
  executions?: ExecutionView[]
  selectedTaskId?: string | null
  repo?: ProjectRepoView | null
  remotes?: RemoteView[]
  credentials?: RepoCredentialView[]
  outbox?: OutboxEntryView[]
  codeAreaError?: string
  codeAreaFeedback?: string
}

type Mode = 'list' | 'board' | 'new-project' | 'new-task'

interface TaskDraft {
  title: string
  prompt: string
  done_when_description: string
  allowed_node_ids?: string[]
  allowed_agent_ids?: string[]
}

const props = withDefaults(defineProps<Props>(), {
  projects: () => [],
  bindings: () => [],
  devices: () => [],
  agents: () => [],
  loading: false,
  error: undefined,
  selectedProjectId: null,
  tasks: () => [],
  executions: () => [],
  selectedTaskId: null,
  repo: null,
  remotes: () => [],
  credentials: () => [],
  outbox: () => [],
  codeAreaError: undefined,
  codeAreaFeedback: undefined,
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
  (event: 'create-repo'): void
  (event: 'create-credential', value: CreateCredentialRequest): void
  (event: 'create-remote', value: CreateRemoteRequest): void
  (event: 'delete-credential', credentialId: string): void
  (event: 'retry-outbox', outboxId: string): void
}>()

const mode = ref<Mode>(props.selectedProjectId !== null && props.selectedProjectId !== '' ? 'board' : 'list')
const name = ref('')
const hasCode = ref(false)
const taskTitle = ref('')
const taskPrompt = ref('')
const taskAcceptance = ref('')
const taskNodeIds = ref<string[]>([])
const taskAgentIds = ref<string[]>([])
/** Two-step archive confirmation: the first click arms, the second emits. */
const archiveConfirming = ref(false)
/** Code-area credential form; the secret leaves the page only on submit. */
const credentialKind = ref('')
const credentialUsername = ref('')
const credentialSecret = ref('')
/** Code-area remote form; credentialIds are the linked rows to select. */
const remoteName = ref('')
const remoteUrl = ref('')
const remotePolicy = ref('pull')
const remoteCredentialId = ref('')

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

const codeAreaEnabled = computed(() => selectedProject.value?.has_code === true)
const showRepoCreate = computed(() => shouldOfferRepoCreate(codeAreaEnabled.value, props.repo))

function submitCredential(): void {
  if (!canSubmitCredential(credentialKind.value, credentialSecret.value)) {
    return
  }
  emit('create-credential', {
    kind: credentialKind.value.trim(),
    username: credentialUsername.value.trim() === '' ? null : credentialUsername.value.trim(),
    secret: credentialSecret.value,
  })
  credentialKind.value = ''
  credentialUsername.value = ''
  credentialSecret.value = ''
}

function submitRemote(): void {
  if (!canSubmitRemote(remoteName.value, remoteUrl.value, remoteCredentialId.value)) {
    return
  }
  emit('create-remote', {
    name: remoteName.value.trim(),
    url: remoteUrl.value.trim(),
    policy: remotePolicy.value,
    is_push_default: false,
    is_pull_default: true,
    credential_ids: [remoteCredentialId.value],
  })
  remoteName.value = ''
  remoteUrl.value = ''
  remotePolicy.value = 'pull'
  remoteCredentialId.value = ''
}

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

/** Dispatch targets offered in the new-task form: the project's bound
 * devices (matched to live device rows for the online mark) and every
 * scanned agent. An empty selection omits the field entirely, so the hub
 * keeps its default empty list and refuses dispatch with an explicit reason. */
const taskNodeOptions = computed(() => {
  const projectId = props.selectedProjectId ?? ''
  const boundNodeIds = new Set(
    props.bindings.filter((binding) => binding.project_id === projectId).map((binding) => binding.node_id),
  )
  const devicesByNodeId = new Map(props.devices.map((device) => [device.node_id, device]))
  return [...boundNodeIds].map((nodeId) => {
    const device = devicesByNodeId.get(nodeId)
    return {
      nodeId,
      label: `${device?.display_name || nodeId}（${device?.status === DEVICE_STATUS_ONLINE ? '在线' : '离线'}）`,
    }
  })
})
const taskAgentOptions = computed(() => props.agents.map((agent) => ({
  agentId: agent.agent_id,
  label: agent.agent_id,
})))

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
  const draft: TaskDraft = {
    title: taskTitle.value.trim(),
    prompt: taskPrompt.value.trim(),
    done_when_description: taskAcceptance.value.trim(),
  }
  if (taskNodeIds.value.length > 0) {
    draft.allowed_node_ids = [...taskNodeIds.value]
  }
  if (taskAgentIds.value.length > 0) {
    draft.allowed_agent_ids = [...taskAgentIds.value]
  }
  emit('create-task', draft)
  taskTitle.value = ''
  taskPrompt.value = ''
  taskAcceptance.value = ''
  taskNodeIds.value = []
  taskAgentIds.value = []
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
  taskNodeIds.value = []
  taskAgentIds.value = []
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
    :class="{ 'fd-project--drawer-open': $slots.detail !== undefined && props.selectedTaskId !== null && props.selectedTaskId !== undefined && props.selectedTaskId !== '' }"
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
              为项目启用代码区（Hub 裸仓库与远端绑定）。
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
        <fieldset class="fd-field fd-task-allowlist">
          <legend class="fd-label">
            可执行设备（可多选）
          </legend>
          <label
            v-for="option in taskNodeOptions"
            :key="option.nodeId"
            class="fd-task-allowlist__option"
          >
            <input
              v-model="taskNodeIds"
              type="checkbox"
              :value="option.nodeId"
              :data-field="`task-node-${option.nodeId}`"
            >
            {{ option.label }}
          </label>
          <p
            v-if="taskNodeOptions.length === 0"
            class="fd-empty"
          >
            本项目尚未绑定设备
          </p>
        </fieldset>
        <fieldset class="fd-field fd-task-allowlist">
          <legend class="fd-label">
            可执行 agent（可多选）
          </legend>
          <label
            v-for="option in taskAgentOptions"
            :key="option.agentId"
            class="fd-task-allowlist__option"
          >
            <input
              v-model="taskAgentIds"
              type="checkbox"
              :value="option.agentId"
              :data-field="`task-agent-${option.agentId}`"
            >
            {{ option.label }}
          </label>
          <p
            v-if="taskAgentOptions.length === 0"
            class="fd-empty"
          >
            尚未扫描到 agent
          </p>
        </fieldset>
        <p class="fd-project__hint">
          不选设备或 agent 时不发送白名单，派发将按默认规则报错提示——请至少勾选一台可执行设备和一个 agent。
        </p>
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
      <section
        v-if="codeAreaEnabled"
        class="fd-project__section fd-project__codearea"
        data-group="code-area"
      >
        <h3 class="fd-project__section-title">
          代码区
        </h3>
        <p
          v-if="props.codeAreaError !== undefined"
          class="fd-error"
          role="alert"
          data-field="code-area-error"
        >
          {{ props.codeAreaError }}
        </p>
        <p
          v-if="props.codeAreaFeedback !== undefined"
          class="fd-state-line"
          data-field="code-area-feedback"
        >
          {{ props.codeAreaFeedback }}
        </p>
        <template v-if="showRepoCreate">
          <p class="fd-empty">
            还没有仓库。
          </p>
          <button
            class="fd-button fd-button--primary"
            type="button"
            data-action="create-repo"
            @click="emit('create-repo')"
          >
            创建仓库
          </button>
        </template>
        <template v-else-if="props.repo">
          <p class="fd-project__meta">
            <span data-field="repo-storage-path">{{ props.repo.storage_path }}</span>
            · 默认分支 <span data-field="repo-default-branch">{{ props.repo.default_branch }}</span>
          </p>
          <div
            class="fd-project__remotes"
            data-group="remotes"
          >
            <p
              v-if="props.remotes.length === 0"
              class="fd-empty"
            >
              还没有远端。
            </p>
            <article
              v-for="remote in props.remotes"
              :key="remote.remote_id"
              class="fd-card fd-project__card"
              :data-remote-id="remote.remote_id"
            >
              <div class="fd-project__card-main">
                <strong class="fd-project__name">{{ remote.name }}</strong>
                <span class="fd-project__meta">
                  {{ remote.url }} · 策略 {{ remote.policy }}
                </span>
                <span
                  v-if="divergenceText(remote) !== null"
                  class="fd-project__meta"
                >
                  {{ divergenceText(remote) }}
                </span>
                <code
                  v-if="remoteSuggestion(remote) !== null"
                  class="fd-project__meta"
                  data-field="remote-suggestion"
                >{{ remoteSuggestion(remote) }}</code>
              </div>
            </article>
          </div>
          <div
            class="fd-project__credentials"
            data-group="credentials"
          >
            <div
              v-for="credential in props.credentials"
              :key="credential.credential_id"
              class="fd-project__meta"
              :data-credential-id="credential.credential_id"
            >
              <span>{{ credentialSummary(credential) }}</span>
              <button
                class="fd-button fd-button--quiet"
                type="button"
                :data-action="`delete-credential-${credential.credential_id}`"
                @click="emit('delete-credential', credential.credential_id)"
              >
                删除
              </button>
            </div>
          </div>
          <form
            class="fd-card fd-project__form"
            data-field="create-credential"
            @submit.prevent="submitCredential"
          >
            <h4 class="fd-project__section-title">
              添加凭证
            </h4>
            <label
              class="fd-field"
              for="fd-credential-kind"
            >
              <span class="fd-label">类型</span>
              <select
                id="fd-credential-kind"
                v-model="credentialKind"
                class="fd-input"
                required
              >
                <option
                  value=""
                  disabled
                >选择类型</option>
                <option value="ssh_key">ssh_key</option>
                <option value="basic">basic</option>
                <option value="token">token</option>
              </select>
            </label>
            <label
              class="fd-field"
              for="fd-credential-username"
            >
              <span class="fd-label">用户名</span>
              <input
                id="fd-credential-username"
                v-model="credentialUsername"
                class="fd-input"
                type="text"
                placeholder="可选"
              >
            </label>
            <label
              class="fd-field"
              for="fd-credential-secret"
            >
              <span class="fd-label">私钥 / 令牌</span>
              <input
                id="fd-credential-secret"
                v-model="credentialSecret"
                class="fd-input"
                type="password"
                required
              >
            </label>
            <div class="fd-project__form-actions">
              <button
                class="fd-button fd-button--primary"
                type="submit"
                :disabled="props.loading || !canSubmitCredential(credentialKind, credentialSecret)"
              >
                保存凭证
              </button>
            </div>
          </form>
          <form
            class="fd-card fd-project__form"
            data-field="create-remote"
            @submit.prevent="submitRemote"
          >
            <h4 class="fd-project__section-title">
              绑定远端
            </h4>
            <label
              class="fd-field"
              for="fd-remote-name"
            >
              <span class="fd-label">名称</span>
              <input
                id="fd-remote-name"
                v-model="remoteName"
                class="fd-input"
                type="text"
                required
                placeholder="例如：origin"
              >
            </label>
            <label
              class="fd-field"
              for="fd-remote-url"
            >
              <span class="fd-label">地址</span>
              <input
                id="fd-remote-url"
                v-model="remoteUrl"
                class="fd-input"
                type="text"
                required
                placeholder="例如：git@example.com:acme/widgets.git"
              >
            </label>
            <label
              class="fd-field"
              for="fd-remote-policy"
            >
              <span class="fd-label">策略</span>
              <select
                id="fd-remote-policy"
                v-model="remotePolicy"
                class="fd-input"
                required
              >
                <option value="pull">pull</option>
                <option value="push">push</option>
                <option value="push_pull">push_pull</option>
              </select>
            </label>
            <label
              class="fd-field"
              for="fd-remote-credential"
            >
              <span class="fd-label">凭证</span>
              <select
                id="fd-remote-credential"
                v-model="remoteCredentialId"
                class="fd-input"
                required
              >
                <option
                  value=""
                  disabled
                >选择凭证</option>
                <option
                  v-for="credential in props.credentials"
                  :key="credential.credential_id"
                  :value="credential.credential_id"
                >
                  {{ credentialSummary(credential) }}
                </option>
              </select>
            </label>
            <div class="fd-project__form-actions">
              <button
                class="fd-button fd-button--primary"
                type="submit"
                :disabled="props.loading || !canSubmitRemote(remoteName, remoteUrl, remoteCredentialId)"
              >
                绑定远端
              </button>
            </div>
          </form>
          <div
            class="fd-project__outbox"
            data-group="outbox"
          >
            <h4 class="fd-project__section-title">
              同步队列
            </h4>
            <p
              v-if="props.outbox.length === 0"
              class="fd-empty"
            >
              队列为空。
            </p>
            <div
              v-for="entry in props.outbox"
              :key="entry.outbox_id"
              class="fd-project__meta"
              :data-outbox-id="entry.outbox_id"
            >
              <span>{{ entry.kind }} · {{ syncStateHint(entry) }}</span>
              <button
                v-if="entry.state === 'failed'"
                class="fd-button fd-button--quiet"
                type="button"
                :data-action="`retry-outbox-${entry.outbox_id}`"
                @click="emit('retry-outbox', entry.outbox_id)"
              >
                重试
              </button>
            </div>
          </div>
        </template>
      </section>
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
            <dl class="fd-project__facts">
              <div class="fd-project__fact">
                <dt class="fd-project__fact-term">
                  代码区
                </dt>
                <dd class="fd-project__fact-value">
                  <span
                    class="fd-badge"
                    :class="project.has_code ? 'fd-badge--done' : 'fd-badge--queued'"
                    data-field="code-area-badge"
                  >{{ project.has_code ? '已启用' : '未启用' }}</span>
                </dd>
              </div>
              <div class="fd-project__fact">
                <dt class="fd-project__fact-term">
                  项目 ID
                </dt>
                <dd class="fd-project__fact-value">
                  {{ project.project_id }}
                </dd>
              </div>
            </dl>
          </div>
          <dl class="fd-project__bindings fd-project__facts">
            <div class="fd-project__fact">
              <dt class="fd-project__fact-term">
                核心目录
              </dt>
              <dd
                v-if="bindingsFor(project.project_id).length === 0"
                class="fd-project__fact-value fd-project__bindings-empty"
              >
                未绑定设备
              </dd>
              <dd
                v-else
                class="fd-project__fact-value fd-project__bindings-list"
              >
                <span
                  v-for="binding in bindingsFor(project.project_id)"
                  :key="binding.binding_id"
                  data-field="binding-dir"
                >设备 {{ binding.node_id }} · {{ binding.root_path }}</span>
              </dd>
            </div>
          </dl>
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

.fd-task-allowlist {
  display: flex;
  flex-direction: column;
  gap: 6px;
  margin: 0;
  padding: 0;
  border: 0;
}

.fd-task-allowlist__option {
  display: flex;
  align-items: center;
  gap: 8px;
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
  align-items: flex-start;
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
.fd-project__fact-term,
.fd-project__bindings-empty,
.fd-project__archived {
  color: var(--fd-text-muted);
  font-size: 12px;
}

.fd-project__bindings {
  flex: 1 1 220px;
  min-width: 0;
}

.fd-project__facts {
  display: flex;
  flex-wrap: wrap;
  gap: 4px 16px;
  margin: 2px 0 0;
}

.fd-project__fact {
  display: flex;
  align-items: baseline;
  flex-wrap: wrap;
  gap: 2px 8px;
  min-width: 0;
}

.fd-project__fact-term {
  white-space: nowrap;
}

.fd-project__fact-value {
  margin: 0;
  color: var(--fd-text-body);
  font-size: 12px;
  min-width: 0;
  overflow-wrap: anywhere;
}

.fd-project__bindings-empty,
.fd-project__archived {
  margin: 2px 0;
}

.fd-project__bindings-list {
  display: flex;
  flex-direction: column;
  gap: 2px;
  margin: 0;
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
  width: min(520px, 92vw);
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

/* FD-12: while the detail drawer is open the project page reserves the
   drawer's width on the right, so the board's trailing columns sit left of
   the drawer and stay visible/reachable instead of being covered. The
   padding targets the .fd-page box (max-width: var(--fd-content-max),
   centered), so once the reserve exceeds (viewport - content-max) / 2 the
   board would keep sliding under the drawer; the margin-inline reset
   below re-anchors the page to the left edge in that case, extending the
   reservation across the whole viewport width. On narrow screens the
   drawer is near full-width, so the compensation drops to an inset shadow
   only and the board keeps its own horizontal scroll (status quo). */
.fd-project--drawer-open {
  padding-right: min(520px, 92vw);
  margin-inline: 0 auto;
  transition: padding-right 180ms ease;
}

@media (prefers-reduced-motion: reduce) {
  .fd-project--drawer-open {
    transition: none;
  }
}

@media (max-width: 1200px) {
  .fd-project--drawer-open {
    padding-right: var(--fd-space-6);
    transition: none;
  }

  .fd-task-drawer {
    box-shadow: none;
  }
}

@media (max-width: 640px) {
  .fd-task-drawer {
    width: min(520px, 92vw);
    padding: var(--fd-space-4, 16px);
  }
}

@media (max-width: 560px) {
  .fd-project__switch {
    width: 100%;
  }
}
</style>
