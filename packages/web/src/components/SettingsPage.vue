<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import {
  RESOURCE_KINDS,
  createProfile,
  createResource,
  deleteProfile,
  deleteResource,
  fetchProfiles,
  fetchProjects,
  fetchResources,
  updateProfile,
  updateResource,
  type ProfileRequest,
  type ProfileView,
  type ProjectView,
  isProjectArchived,
  type ResourceCreate,
  type CredentialInput,
  type ResourceKind,
  type ResourceView,
} from '../api'
import { SETTINGS_SECTIONS, type SettingsSection } from '../use-app-settings'
import { LOADING_TEXT } from '../text'

interface Props {
  section?: SettingsSection
}

const props = withDefaults(defineProps<Props>(), { section: 'device' })

const emit = defineEmits<{
  (event: 'change-section', section: SettingsSection): void
}>()

const loadedResources = ref(false)
const loadedProfiles = ref(false)
const resources = ref<ResourceView[]>([])
const profiles = ref<ProfileView[]>([])
const projects = ref<ProjectView[]>([])
const resourcesLoading = ref(false)
const profilesLoading = ref(false)
let resourcesEpoch = 0
let profilesEpoch = 0
const resourcesError = ref('')
const profilesError = ref('')

const RESOURCE_LABELS: Readonly<Record<ResourceKind, string>> = {
  provider: 'provider',
  mcp: 'MCP',
  skill: 'skill',
  config: 'config',
}

const providerRows = computed(() => resources.value.filter((row) => row.kind === 'provider'))
const mcpRows = computed(() => resources.value.filter((row) => row.kind === 'mcp'))
const skillRows = computed(() => resources.value.filter((row) => row.kind === 'skill'))
const configRows = computed(() => resources.value.filter((row) => row.kind === 'config'))

const projectNames = computed(() => new Map(projects.value.map((project) => [project.project_id, project.name])))

function projectName(projectId: string): string {
  return projectNames.value.get(projectId) ?? projectId
}

function errorMessage(error: unknown, fallback: string): string {
  return error instanceof Error && error.message !== '' ? error.message : fallback
}

async function loadResources(force = false): Promise<void> {
  if (resourcesLoading.value && !force) return
  const epoch = ++resourcesEpoch
  resourcesLoading.value = true
  resourcesError.value = ''
  try {
    const rows = await Promise.all(RESOURCE_KINDS.map((kind) => fetchResources(kind)))
    if (epoch !== resourcesEpoch) return
    resources.value = rows.flat()
    loadedResources.value = true
  } catch (error) {
    if (epoch !== resourcesEpoch) return
    resources.value = []
    resourcesError.value = errorMessage(error, '读取资源库失败')
  } finally {
    if (epoch === resourcesEpoch) {
      resourcesLoading.value = false
    }
  }
}

async function loadProfiles(force = false): Promise<void> {
  if (profilesLoading.value && !force) return
  const epoch = ++profilesEpoch
  profilesLoading.value = true
  profilesError.value = ''
  try {
    const allProjects = await fetchProjects()
    if (epoch !== profilesEpoch) return
    projects.value = allProjects
    const active = allProjects.filter((project) => !isProjectArchived(project))
    const loaded = await Promise.all(active.map((project) => fetchProfiles(project.project_id)))
    if (epoch !== profilesEpoch) return
    profiles.value = loaded.flat()
    loadedProfiles.value = true
  } catch (error) {
    if (epoch !== profilesEpoch) return
    profiles.value = []
    profilesError.value = errorMessage(error, '读取环境档失败')
  } finally {
    if (epoch === profilesEpoch) {
      profilesLoading.value = false
    }
  }
}

function loadSection(section: SettingsSection, force = false): void {
  if (section === 'library') {
    if (force || !loadedResources.value) {
      void loadResources(force)
    }
    if (force || !loadedProfiles.value) {
      void loadProfiles(force)
    }
  }
}

function retryResources(): void {
  loadSection('library', true)
}

function retryProfiles(): void {
  loadSection('library', true)
}

watch(() => props.section, (section) => loadSection(section), { immediate: true })

/** Single lookup table for resource-kind field access (F47). */
const KIND_FIELDS: Record<ResourceKind, {
  id: (view: never) => string
  name: (view: never) => string
  detail: (view: never) => string
}> = {
  provider: {
    id: (view: Extract<ResourceView, { kind: 'provider' }>['view']) => view.provider_id,
    name: (view: Extract<ResourceView, { kind: 'provider' }>['view']) => view.name,
    detail: (view: Extract<ResourceView, { kind: 'provider' }>['view']) => `${view.kind} · ${view.base_url}`,
  },
  mcp: {
    id: (view: Extract<ResourceView, { kind: 'mcp' }>['view']) => view.mcp_id,
    name: (view: Extract<ResourceView, { kind: 'mcp' }>['view']) => view.name,
    detail: (view: Extract<ResourceView, { kind: 'mcp' }>['view']) => `${view.transport} · ${view.url ?? view.command ?? '—'}`,
  },
  skill: {
    id: (view: Extract<ResourceView, { kind: 'skill' }>['view']) => view.skill_id,
    name: (view: Extract<ResourceView, { kind: 'skill' }>['view']) => view.name,
    detail: (view: Extract<ResourceView, { kind: 'skill' }>['view']) => view.description,
  },
  config: {
    id: (view: Extract<ResourceView, { kind: 'config' }>['view']) => view.config_id,
    name: (view: Extract<ResourceView, { kind: 'config' }>['view']) => view.agent_kind,
    detail: (view: Extract<ResourceView, { kind: 'config' }>['view']) => `${view.format} · ${view.agent_kind}`,
  },
} as unknown as Record<ResourceKind, {
  id: (view: never) => string
  name: (view: never) => string
  detail: (view: never) => string
}>

function resourceId(resource: ResourceView): string {
  return KIND_FIELDS[resource.kind].id(resource.view as never)
}

function resourceName(resource: ResourceView): string {
  return KIND_FIELDS[resource.kind].name(resource.view as never)
}

function resourceDetail(resource: ResourceView): string {
  return KIND_FIELDS[resource.kind].detail(resource.view as never)
}

function credentialFingerprint(resource: ResourceView): string {
  return resource.view.credential?.fingerprint ?? '—'
}

function boundLabel(bound: boolean): string {
  return bound ? '已绑定' : '未绑定'
}

interface ResourceFormState {
  name: string
  providerKind: string
  baseUrl: string
  defaultModel: string
  secret: string
  credentialName: string
  transport: string
  command: string
  url: string
  argsJson: string
  description: string
  filesJson: string
  builtin: boolean
  agentKind: string
  format: string
  body: string
}

interface ProfileFormState {
  projectId: string
  name: string
  agentId: string
  providerId: string
  configId: string
  mcpIds: string[]
  skillIds: string[]
  preActionsJson: string
}

function emptyResourceForm(): ResourceFormState {
  return {
    name: '',
    providerKind: '',
    baseUrl: '',
    defaultModel: '',
    secret: '',
    credentialName: '',
    transport: '',
    command: '',
    url: '',
    argsJson: '',
    description: '',
    filesJson: '',
    builtin: false,
    agentKind: '',
    format: '',
    body: '',
  }
}

function emptyProfileForm(): ProfileFormState {
  return {
    projectId: '',
    name: '',
    agentId: '',
    providerId: '',
    configId: '',
    mcpIds: [],
    skillIds: [],
    preActionsJson: '',
  }
}

const resourceDrawerOpen = ref(false)
const resourceKind = ref<ResourceKind>('provider')
const resourceForm = ref<ResourceFormState>(emptyResourceForm())
const resourceFormError = ref('')
const resourceSaving = ref(false)
const resourceActionError = ref('')
const resourceEditingId = ref<string | null>(null)
const pendingDeleteResourceId = ref('')

const profileDrawerOpen = ref(false)
const profileEditingId = ref<string | null>(null)
const profileForm = ref<ProfileFormState>(emptyProfileForm())
const profileFormError = ref('')
const profileSaving = ref(false)
const profileActionError = ref('')
const pendingDeleteProfileId = ref('')

const activeProjects = computed(() => projects.value.filter((project) => !isProjectArchived(project)))

/** Shared drawer opening: set editing identity + form, clear the form
 *  error and open. The caller clears its own action error and keeps any
 *  drawer-specific follow-up (resource kind, profile project lazy-load). */
function beginDrawer<T>(
  refs: { open: { value: boolean }, editingId: { value: string | null }, form: { value: T }, setError: (e: string) => void },
  editingId: string | null,
  form: T,
): void {
  refs.editingId.value = editingId
  refs.form.value = form
  refs.setError('')
  refs.open.value = true
}

function beginResourceDrawer(kind: ResourceKind, editingId: string | null, form: ResourceFormState): void {
  resourceKind.value = kind
  beginDrawer(
    { open: resourceDrawerOpen, editingId: resourceEditingId, form: resourceForm, setError: (e) => { resourceFormError.value = e } },
    editingId,
    form,
  )
  resourceActionError.value = ''
}

function openResourceDrawer(kind: ResourceKind = 'provider'): void {
  beginResourceDrawer(kind, null, emptyResourceForm())
}

/** Shared drawer teardown: close + clear the editing identity. Form and
 *  error reset stay per-drawer because the two forms differ in shape. */
function closeDrawer(open: { value: boolean }, editingId: { value: string | null }): void {
  open.value = false
  editingId.value = null
}

function closeResourceDrawer(): void {
  closeDrawer(resourceDrawerOpen, resourceEditingId)
  resourceForm.value = emptyResourceForm()
  resourceFormError.value = ''
}

function fillResourceForm(resource: ResourceView): ResourceFormState {
  const form = emptyResourceForm()
  form.secret = ''
  form.credentialName = ''
  if (resource.kind === 'provider') {
    form.name = resource.view.name
    form.providerKind = resource.view.kind
    form.baseUrl = resource.view.base_url
    form.defaultModel = resource.view.default_model ?? ''
  } else if (resource.kind === 'mcp') {
    form.name = resource.view.name
    form.transport = resource.view.transport
    form.command = resource.view.command ?? ''
    form.url = resource.view.url ?? ''
    form.argsJson = resource.view.args_json ?? ''
  } else if (resource.kind === 'skill') {
    form.name = resource.view.name
    form.description = resource.view.description
    form.filesJson = resource.view.files_json === '' ? '' : resource.view.files_json
    form.builtin = resource.view.builtin
  } else {
    form.name = resource.view.agent_kind
    form.agentKind = resource.view.agent_kind
    form.format = resource.view.format
    form.body = resource.view.body
  }
  return form
}

function openEditResourceDrawer(resource: ResourceView): void {
  beginResourceDrawer(resource.kind, resourceId(resource), fillResourceForm(resource))
}

function selectResourceKind(kind: ResourceKind): void {
  resourceKind.value = kind
  resourceFormError.value = ''
}

function trimmed(value: string): string {
  return value.trim()
}

function parseJsonField(text: string, label: string, required: boolean): { ok: true, value: unknown } | { ok: false, message: string } {
  const value = trimmed(text)
  if (value === '') {
    return required ? { ok: false, message: `请填写${label}` } : { ok: true, value: undefined }
  }
  try {
    return { ok: true, value: JSON.parse(value) as unknown }
  } catch {
    return { ok: false, message: `${label}不是合法 JSON` }
  }
}

function buildResourceCreate(): ResourceCreate | null {
  const form = resourceForm.value
  const name = trimmed(form.name)
  if (name === '') {
    resourceFormError.value = '请填写名称'
    return null
  }
  if (resourceKind.value === 'provider') {
    const kind = trimmed(form.providerKind)
    const baseUrl = trimmed(form.baseUrl)
    if (kind === '') {
      resourceFormError.value = '请填写 provider 类型（如 openai）'
      return null
    }
    if (baseUrl === '') {
      resourceFormError.value = '请填写 base_url'
      return null
    }
    return {
      kind: 'provider',
      request: {
        name,
        kind,
        base_url: baseUrl,
        default_model: trimmed(form.defaultModel) === '' ? undefined : trimmed(form.defaultModel),
        credential_name: trimmed(form.credentialName) === '' ? undefined : trimmed(form.credentialName),
        secret: form.secret === '' ? undefined : form.secret,
      },
    }
  }
  if (resourceKind.value === 'mcp') {
    const transport = trimmed(form.transport)
    if (transport === '') {
      resourceFormError.value = '请填写 transport'
      return null
    }
    const args = parseJsonField(form.argsJson, 'args_json', false)
    if (!args.ok) {
      resourceFormError.value = args.message
      return null
    }
    return {
      kind: 'mcp',
      request: {
        name,
        transport,
        command: trimmed(form.command) === '' ? undefined : trimmed(form.command),
        url: trimmed(form.url) === '' ? undefined : trimmed(form.url),
        args_json: args.value,
        secret: form.secret === '' ? undefined : form.secret,
      },
    }
  }
  if (resourceKind.value === 'skill') {
    const description = trimmed(form.description)
    if (description === '') {
      resourceFormError.value = '请填写 description'
      return null
    }
    const files = parseJsonField(form.filesJson, 'files_json', true)
    if (!files.ok) {
      resourceFormError.value = files.message
      return null
    }
    return {
      kind: 'skill',
      request: { name, description, files_json: files.value, builtin: form.builtin },
    }
  }
  const agentKind = trimmed(form.agentKind)
  const format = trimmed(form.format)
  const body = trimmed(form.body)
  if (agentKind === '') {
    resourceFormError.value = '请填写 agent_kind'
    return null
  }
  if (format === '') {
    resourceFormError.value = '请填写 format'
    return null
  }
  if (body === '') {
    resourceFormError.value = '请填写 body'
    return null
  }
  return { kind: 'config', request: { agent_kind: agentKind, format, body } }
}

async function submitResource(): Promise<void> {
  resourceFormError.value = ''
  const create = buildResourceCreate()
  if (create === null) {
    return
  }
  resourceSaving.value = true
  try {
    if (resourceEditingId.value === null) {
      await createResource(create)
    } else {
      await updateResource(create.kind, resourceEditingId.value, create.request as unknown as CredentialInput & Record<string, unknown>)
    }
    closeResourceDrawer()
    await loadResources()
  } catch (error) {
    resourceFormError.value = errorMessage(error, resourceEditingId.value === null ? '创建资源失败' : '更新资源失败')
  } finally {
    resourceSaving.value = false
  }
}

async function onDeleteResource(resource: ResourceView): Promise<void> {
  const id = resourceId(resource)
  resourceActionError.value = ''
  if (pendingDeleteResourceId.value !== id) {
    pendingDeleteResourceId.value = id
    return
  }
  pendingDeleteResourceId.value = ''
  try {
    await deleteResource(resource.kind, id)
    await loadResources()
  } catch (error) {
    resourceActionError.value = errorMessage(error, '删除资源失败')
  }
}

function beginProfileDrawer(editingId: string | null, form: ProfileFormState): void {
  beginDrawer(
    { open: profileDrawerOpen, editingId: profileEditingId, form: profileForm, setError: (e) => { profileFormError.value = e } },
    editingId,
    form,
  )
  profileActionError.value = ''
  if (projects.value.length === 0) {
    void loadProfiles()
  }
}

function openProfileDrawer(): void {
  beginProfileDrawer(null, emptyProfileForm())
}

function editProfile(profile: ProfileView): void {
  beginProfileDrawer(profile.profile_id, {
    projectId: profile.project_id,
    name: profile.name,
    agentId: profile.agent_id,
    providerId: profile.provider_id ?? '',
    configId: profile.config_id ?? '',
    mcpIds: [...profile.mcp_ids],
    skillIds: [...profile.skill_ids],
    preActionsJson: profile.pre_actions_json ?? '',
  })
}

function closeProfileDrawer(): void {
  closeDrawer(profileDrawerOpen, profileEditingId)
  profileForm.value = emptyProfileForm()
  profileFormError.value = ''
}

function buildProfileRequest(): ProfileRequest | null {
  const form = profileForm.value
  if (form.projectId === '') {
    profileFormError.value = '请选择项目'
    return null
  }
  const name = trimmed(form.name)
  const agentId = trimmed(form.agentId)
  if (name === '') {
    profileFormError.value = '请填写名称'
    return null
  }
  if (agentId === '') {
    profileFormError.value = '请填写 agent_id'
    return null
  }
  const preActions = trimmed(form.preActionsJson)
  if (preActions !== '') {
    const parsed = parseJsonField(preActions, 'pre_actions_json', false)
    if (!parsed.ok) {
      profileFormError.value = 'pre_actions_json 不是合法 JSON'
      return null
    }
    if (!Array.isArray(parsed.value)) {
      profileFormError.value = 'pre_actions_json 必须是 JSON 数组'
      return null
    }
  }
  return {
    name,
    agent_id: agentId,
    provider_id: form.providerId === '' ? undefined : form.providerId,
    config_id: form.configId === '' ? undefined : form.configId,
    mcp_ids: [...form.mcpIds],
    skill_ids: [...form.skillIds],
    pre_actions_json: preActions === '' ? undefined : preActions,
  }
}

async function submitProfile(): Promise<void> {
  profileFormError.value = ''
  const request = buildProfileRequest()
  if (request === null) {
    return
  }
  profileSaving.value = true
  try {
    if (profileEditingId.value === null) {
      await createProfile(profileForm.value.projectId, request)
    } else {
      await updateProfile(profileForm.value.projectId, profileEditingId.value, request)
    }
    closeProfileDrawer()
    await loadProfiles()
  } catch (error) {
    profileFormError.value = errorMessage(error, profileEditingId.value === null ? '创建环境档失败' : '更新环境档失败')
  } finally {
    profileSaving.value = false
  }
}

async function onDeleteProfile(profile: ProfileView): Promise<void> {
  profileActionError.value = ''
  if (pendingDeleteProfileId.value !== profile.profile_id) {
    pendingDeleteProfileId.value = profile.profile_id
    return
  }
  pendingDeleteProfileId.value = ''
  try {
    await deleteProfile(profile.project_id, profile.profile_id)
    await loadProfiles()
  } catch (error) {
    profileActionError.value = errorMessage(error, '删除环境档失败')
  }
}
</script>

<template>
  <section
    class="fd-page fd-settings"
    data-testid="settings-page"
  >
    <div class="fd-settings__layout">
      <nav
        class="fd-settings__nav"
        aria-label="设置分区"
      >
        <button
          v-for="item in SETTINGS_SECTIONS"
          :id="`fd-settings-${item.key}`"
          :key="item.key"
          class="fd-settings__tab"
          type="button"
          :aria-current="props.section === item.key ? 'true' : undefined"
          @click="emit('change-section', item.key)"
        >
          {{ item.label }}
        </button>
      </nav>
      <div class="fd-settings__panel">
        <section
          v-if="props.section === 'device'"
          class="fd-settings__content"
          data-state="settings-device"
        >
          <slot name="device" />
        </section>
        <section
          v-else-if="props.section === 'agent'"
          class="fd-settings__content"
          data-state="settings-agent"
        >
          <slot name="agent" />
        </section>
        <section
          v-else
          class="fd-settings__content"
          data-state="settings-library"
        >
          <slot name="library">
            <section class="fd-card fd-settings__resource-card">
              <div class="fd-card__head fd-settings__card-head">
                <h2 class="fd-card__title">
                  资源库
                </h2>
                <p class="fd-card__meta">
                  凭证只显示指纹，原文保存在 Hub 本地
                </p>
                <button
                  class="fd-button fd-button--quiet fd-settings__head-action"
                  type="button"
                  data-field="new-resource"
                  @click="openResourceDrawer()"
                >
                  + 新增资源
                </button>
                <button
                  class="fd-button fd-button--quiet fd-settings__head-action"
                  type="button"
                  data-testid="settings-resources-retry"
                  @click="retryResources"
                >
                  重试
                </button>
              </div>
              <p
                v-if="resourcesError"
                class="fd-error"
                role="alert"
              >
                读取资源库失败：{{ resourcesError }}
              </p>
              <button
                v-if="resourcesError"
                class="fd-button fd-button--quiet"
                type="button"
                data-testid="settings-resources-retry"
                @click="retryResources"
              >
                重试
              </button>
              <p
                v-if="resourceActionError"
                class="fd-error"
                role="alert"
                data-field="resource-action-error"
              >
                {{ resourceActionError }}
              </p>
              <p
                v-else-if="resourcesLoading"
                class="fd-empty"
              >
                {{ LOADING_TEXT }}
              </p>
              <template v-else>
                <ul class="fd-settings__metrics">
                  <li class="fd-settings__metric">
                    <span class="fd-settings__metric-label">provider</span>
                    <strong class="fd-settings__metric-value">{{ providerRows.length }}</strong>
                  </li>
                  <li class="fd-settings__metric">
                    <span class="fd-settings__metric-label">MCP</span>
                    <strong class="fd-settings__metric-value">{{ mcpRows.length }}</strong>
                  </li>
                  <li class="fd-settings__metric">
                    <span class="fd-settings__metric-label">skill</span>
                    <strong class="fd-settings__metric-value">{{ skillRows.length }}</strong>
                  </li>
                  <li class="fd-settings__metric">
                    <span class="fd-settings__metric-label">config</span>
                    <strong class="fd-settings__metric-value">{{ configRows.length }}</strong>
                  </li>
                </ul>
                <div class="fd-table-wrap">
                  <table class="fd-table fd-settings__table">
                    <thead>
                      <tr>
                        <th scope="col">
                          资源 ID
                        </th>
                        <th scope="col">
                          名称
                        </th>
                        <th scope="col">
                          类型
                        </th>
                        <th scope="col">
                          详情
                        </th>
                        <th scope="col">
                          凭证指纹
                        </th>
                        <th scope="col">
                          操作
                        </th>
                      </tr>
                    </thead>
                    <tbody>
                      <tr
                        v-for="resource in resources"
                        :key="`${resource.kind}:${resourceId(resource)}`"
                        :data-resource-id="resourceId(resource)"
                      >
                        <td class="fd-table__id">
                          <code>{{ resourceId(resource) }}</code>
                        </td>
                        <td>{{ resourceName(resource) }}</td>
                        <td>{{ RESOURCE_LABELS[resource.kind] }}</td>
                        <td>{{ resourceDetail(resource) }}</td>
                        <td class="fd-table__id">
                          <code>{{ credentialFingerprint(resource) }}</code>
                        </td>
                        <td class="fd-settings__row-actions">
                          <button
                            class="fd-button fd-button--quiet"
                            type="button"
                            data-action="edit-resource"
                            :data-resource-id="resourceId(resource)"
                            @click="openEditResourceDrawer(resource)"
                          >
                            编辑 / 重填凭证
                          </button>
                          <button
                            class="fd-button fd-button--quiet fd-button--danger"
                            type="button"
                            data-action="delete-resource"
                            :data-resource-id="resourceId(resource)"
                            :data-confirming="pendingDeleteResourceId === resourceId(resource) ? 'true' : undefined"
                            @click="onDeleteResource(resource)"
                          >
                            {{ pendingDeleteResourceId === resourceId(resource) ? '确认删除' : '删除' }}
                          </button>
                          <button
                            v-if="pendingDeleteResourceId === resourceId(resource)"
                            class="fd-button fd-button--quiet"
                            type="button"
                            data-action="cancel-delete-resource"
                            @click="pendingDeleteResourceId = ''"
                          >
                            取消
                          </button>
                        </td>
                      </tr>
                    </tbody>
                  </table>
                </div>
                <p
                  v-if="resources.length === 0"
                  class="fd-empty"
                >
                  暂无资源
                </p>
              </template>
            </section>

            <section
              class="fd-card fd-settings__profile-card"
              aria-labelledby="fd-settings-profile-title"
            >
              <div class="fd-card__head fd-settings__card-head">
                <h2
                  id="fd-settings-profile-title"
                  class="fd-card__title"
                >
                  环境档
                </h2>
                <p class="fd-card__meta">
                  按项目查看
                </p>
                <button
                  class="fd-button fd-button--quiet fd-settings__head-action"
                  type="button"
                  data-field="new-profile"
                  @click="openProfileDrawer()"
                >
                  + 新增环境档
                </button>
                <button
                  class="fd-button fd-button--quiet fd-settings__head-action"
                  type="button"
                  data-testid="settings-profiles-retry"
                  @click="retryProfiles"
                >
                  重试
                </button>
              </div>
              <p
                v-if="profilesError"
                class="fd-error"
                role="alert"
              >
                读取环境档失败：{{ profilesError }}
              </p>
              <button
                v-if="profilesError"
                class="fd-button fd-button--quiet"
                type="button"
                data-testid="settings-profiles-retry"
                @click="retryProfiles"
              >
                重试
              </button>
              <button
                v-if="profilesError"
                class="fd-button fd-button--quiet"
                type="button"
                data-testid="settings-profiles-retry"
                @click="retryProfiles"
              >
                重试
              </button>
              <p
                v-if="profileActionError"
                class="fd-error"
                role="alert"
                data-field="profile-action-error"
              >
                {{ profileActionError }}
              </p>
              <p
                v-else-if="profilesLoading"
                class="fd-empty"
              >
                {{ LOADING_TEXT }}
              </p>
              <div
                v-else
                class="fd-table-wrap"
              >
                <table class="fd-table fd-settings__table">
                  <thead>
                    <tr>
                      <th scope="col">
                        项目
                      </th>
                      <th scope="col">
                        profile 名
                      </th>
                      <th scope="col">
                        MCP 数
                      </th>
                      <th scope="col">
                        skill 数
                      </th>
                      <th scope="col">
                        绑定状态
                      </th>
                      <th scope="col">
                        操作
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    <tr
                      v-for="profile in profiles"
                      :key="profile.profile_id"
                      :data-profile-id="profile.profile_id"
                    >
                      <td>{{ projectName(profile.project_id) }}</td>
                      <td class="fd-table__id">
                        {{ profile.name }}
                      </td>
                      <td>{{ profile.mcp_ids.length }}</td>
                      <td>{{ profile.skill_ids.length }}</td>
                      <td>{{ boundLabel(profile.provider_id !== null || profile.config_id !== null) }}</td>
                      <td class="fd-settings__row-actions">
                        <button
                          class="fd-button fd-button--quiet"
                          type="button"
                          data-action="edit-profile"
                          :data-profile-id="profile.profile_id"
                          @click="editProfile(profile)"
                        >
                          编辑
                        </button>
                        <button
                          class="fd-button fd-button--quiet fd-button--danger"
                          type="button"
                          data-action="delete-profile"
                          :data-profile-id="profile.profile_id"
                          :data-confirming="pendingDeleteProfileId === profile.profile_id ? 'true' : undefined"
                          @click="onDeleteProfile(profile)"
                        >
                          {{ pendingDeleteProfileId === profile.profile_id ? '确认删除' : '删除' }}
                        </button>
                        <button
                          v-if="pendingDeleteProfileId === profile.profile_id"
                          class="fd-button fd-button--quiet"
                          type="button"
                          data-action="cancel-delete-profile"
                          @click="pendingDeleteProfileId = ''"
                        >
                          取消
                        </button>
                      </td>
                    </tr>
                  </tbody>
                </table>
                <p
                  v-if="profiles.length === 0"
                  class="fd-empty"
                >
                  暂无环境档
                </p>
              </div>
            </section>
          </slot>
        </section>
      </div>
    </div>

    <div
      v-if="resourceDrawerOpen"
      class="fd-resource-drawer-backdrop"
      @click.self="closeResourceDrawer"
    >
      <aside
        class="fd-resource-drawer"
        role="dialog"
        aria-modal="true"
        aria-labelledby="fd-resource-drawer-title"
      >
        <div class="fd-card__head fd-settings__card-head">
          <h2
            id="fd-resource-drawer-title"
            class="fd-card__title"
          >
            {{ resourceEditingId === null ? '新增资源' : '编辑资源（留空 secret = 不改凭证）' }}
          </h2>
          <button
            class="fd-button fd-button--quiet"
            type="button"
            data-action="close-resource-drawer"
            @click="closeResourceDrawer"
          >
            关闭
          </button>
        </div>
        <div class="fd-tabs" role="tablist" aria-label="资源类型">
          <button
            v-for="kind in RESOURCE_KINDS"
            :key="kind"
            class="fd-tab"
            type="button"
            role="tab"
            :aria-selected="resourceKind === kind ? 'true' : 'false'"
            :data-field="`resource-kind-${kind}`"
            @click="selectResourceKind(kind)"
          >
            {{ RESOURCE_LABELS[kind] }}
          </button>
        </div>
        <form @submit.prevent="submitResource">
          <p
            v-if="resourceFormError"
            class="fd-error"
            role="alert"
            data-field="resource-form-error"
          >
            {{ resourceFormError }}
          </p>
          <template v-if="resourceKind === 'provider'">
            <div class="fd-field">
              <label class="fd-label" for="fd-resource-name">名称</label>
              <input id="fd-resource-name" v-model="resourceForm.name" class="fd-input" type="text" data-field="resource-name" />
            </div>
            <div class="fd-field">
              <label class="fd-label" for="fd-provider-kind">类型（如 openai）</label>
              <input id="fd-provider-kind" v-model="resourceForm.providerKind" class="fd-input" type="text" data-field="resource-provider-kind" />
            </div>
            <div class="fd-field">
              <label class="fd-label" for="fd-resource-base-url">base_url</label>
              <input id="fd-resource-base-url" v-model="resourceForm.baseUrl" class="fd-input" type="text" data-field="resource-base-url" />
            </div>
            <div class="fd-field">
              <label class="fd-label" for="fd-resource-default-model">default_model（可选）</label>
              <input id="fd-resource-default-model" v-model="resourceForm.defaultModel" class="fd-input" type="text" data-field="resource-default-model" />
            </div>
            <div class="fd-field">
              <label class="fd-label" for="fd-resource-credential-name">凭证名称（可选）</label>
              <input id="fd-resource-credential-name" v-model="resourceForm.credentialName" class="fd-input" type="text" data-field="resource-credential-name" />
            </div>
            <div class="fd-field">
              <label class="fd-label" for="fd-resource-secret">{{ resourceEditingId === null ? 'secret（可选，仅输入一次）' : '新 secret（可选，留空不改）' }}</label>
              <input id="fd-resource-secret" v-model="resourceForm.secret" class="fd-input" type="password" data-field="resource-secret" autocomplete="off" />
            </div>
          </template>
          <template v-else-if="resourceKind === 'mcp'">
            <div class="fd-field">
              <label class="fd-label" for="fd-resource-name">名称</label>
              <input id="fd-resource-name" v-model="resourceForm.name" class="fd-input" type="text" data-field="resource-name" />
            </div>
            <div class="fd-field">
              <label class="fd-label" for="fd-mcp-transport">transport</label>
              <input id="fd-mcp-transport" v-model="resourceForm.transport" class="fd-input" type="text" data-field="resource-transport" />
            </div>
            <div class="fd-field">
              <label class="fd-label" for="fd-mcp-command">command</label>
              <input id="fd-mcp-command" v-model="resourceForm.command" class="fd-input" type="text" data-field="resource-command" />
            </div>
            <div class="fd-field">
              <label class="fd-label" for="fd-mcp-url">url</label>
              <input id="fd-mcp-url" v-model="resourceForm.url" class="fd-input" type="text" data-field="resource-url" />
            </div>
            <div class="fd-field">
              <label class="fd-label" for="fd-mcp-args-json">args_json（可选 JSON）</label>
              <input id="fd-mcp-args-json" v-model="resourceForm.argsJson" class="fd-input" type="text" data-field="resource-args-json" />
            </div>
            <div class="fd-field">
              <label class="fd-label" for="fd-resource-secret">{{ resourceEditingId === null ? 'secret（可选，仅输入一次）' : '新 secret（可选，留空不改）' }}</label>
              <input id="fd-resource-secret" v-model="resourceForm.secret" class="fd-input" type="password" data-field="resource-secret" autocomplete="off" />
            </div>
          </template>
          <template v-else-if="resourceKind === 'skill'">
            <div class="fd-field">
              <label class="fd-label" for="fd-resource-name">名称</label>
              <input id="fd-resource-name" v-model="resourceForm.name" class="fd-input" type="text" data-field="resource-name" />
            </div>
            <div class="fd-field">
              <label class="fd-label" for="fd-skill-description">description</label>
              <input id="fd-skill-description" v-model="resourceForm.description" class="fd-input" type="text" data-field="resource-description" />
            </div>
            <div class="fd-field">
              <label class="fd-label" for="fd-skill-files-json">files_json（JSON 文本）</label>
              <textarea id="fd-skill-files-json" v-model="resourceForm.filesJson" class="fd-input fd-textarea" rows="4" data-field="resource-files-json"></textarea>
            </div>
            <div class="fd-field fd-settings__checkbox-field">
              <label class="fd-label" for="fd-skill-builtin">builtin</label>
              <input id="fd-skill-builtin" v-model="resourceForm.builtin" type="checkbox" data-field="resource-builtin" />
            </div>
          </template>
          <template v-else>
            <div class="fd-field">
              <label class="fd-label" for="fd-resource-name">名称</label>
              <input id="fd-resource-name" v-model="resourceForm.name" class="fd-input" type="text" data-field="resource-name" />
            </div>
            <div class="fd-field">
              <label class="fd-label" for="fd-config-agent-kind">agent_kind</label>
              <input id="fd-config-agent-kind" v-model="resourceForm.agentKind" class="fd-input" type="text" data-field="resource-agent-kind" />
            </div>
            <div class="fd-field">
              <label class="fd-label" for="fd-config-format">format</label>
              <input id="fd-config-format" v-model="resourceForm.format" class="fd-input" type="text" data-field="resource-format" />
            </div>
            <div class="fd-field">
              <label class="fd-label" for="fd-config-body">body</label>
              <textarea id="fd-config-body" v-model="resourceForm.body" class="fd-input fd-textarea" rows="8" data-field="resource-body"></textarea>
            </div>
          </template>
          <div class="fd-settings__drawer-actions">
            <button class="fd-button fd-button--primary" type="submit" data-field="submit-resource" :disabled="resourceSaving">
              保存资源
            </button>
            <button class="fd-button fd-button--quiet" type="button" data-action="cancel-resource-drawer" @click="closeResourceDrawer">
              取消
            </button>
          </div>
        </form>
      </aside>
    </div>

    <div
      v-if="profileDrawerOpen"
      class="fd-resource-drawer-backdrop"
      @click.self="closeProfileDrawer"
    >
      <aside
        class="fd-resource-drawer"
        role="dialog"
        aria-modal="true"
        aria-labelledby="fd-profile-drawer-title"
      >
        <div class="fd-card__head fd-settings__card-head">
          <h2
            id="fd-profile-drawer-title"
            class="fd-card__title"
          >
            {{ profileEditingId === null ? '新增环境档' : '编辑环境档' }}
          </h2>
          <button
            class="fd-button fd-button--quiet"
            type="button"
            data-action="close-profile-drawer"
            @click="closeProfileDrawer"
          >
            关闭
          </button>
        </div>
        <form @submit.prevent="submitProfile">
          <p
            v-if="profileFormError"
            class="fd-error"
            role="alert"
            data-field="profile-form-error"
          >
            {{ profileFormError }}
          </p>
          <div class="fd-field">
            <label class="fd-label" for="fd-profile-project">项目</label>
            <select
              id="fd-profile-project"
              v-model="profileForm.projectId"
              class="fd-input"
              data-field="profile-project"
              :disabled="profileEditingId !== null"
            >
              <option value="">请选择项目</option>
              <option v-for="project in activeProjects" :key="project.project_id" :value="project.project_id">
                {{ project.name }}
              </option>
            </select>
          </div>
          <div class="fd-field">
            <label class="fd-label" for="fd-profile-name">名称</label>
            <input id="fd-profile-name" v-model="profileForm.name" class="fd-input" type="text" data-field="profile-name" />
          </div>
          <div class="fd-field">
            <label class="fd-label" for="fd-profile-agent-id">agent_id</label>
            <input id="fd-profile-agent-id" v-model="profileForm.agentId" class="fd-input" type="text" data-field="profile-agent-id" />
          </div>
          <div class="fd-field">
            <label class="fd-label" for="fd-profile-provider-id">provider_id（可选）</label>
            <select id="fd-profile-provider-id" v-model="profileForm.providerId" class="fd-input" data-field="profile-provider-id">
              <option value="">不绑定</option>
              <option v-for="row in providerRows" :key="resourceId(row)" :value="resourceId(row)">
                {{ resourceName(row) }}
              </option>
            </select>
          </div>
          <div class="fd-field">
            <label class="fd-label" for="fd-profile-config-id">config_id（可选）</label>
            <select id="fd-profile-config-id" v-model="profileForm.configId" class="fd-input" data-field="profile-config-id">
              <option value="">不绑定</option>
              <option v-for="row in configRows" :key="resourceId(row)" :value="resourceId(row)">
                {{ resourceId(row) }}
              </option>
            </select>
          </div>
          <div class="fd-field">
            <label class="fd-label" for="fd-profile-mcp-ids">mcp_ids（多选）</label>
            <select id="fd-profile-mcp-ids" v-model="profileForm.mcpIds" class="fd-input" multiple data-field="profile-mcp-ids">
              <option v-for="row in mcpRows" :key="resourceId(row)" :value="resourceId(row)">
                {{ resourceName(row) }}
              </option>
            </select>
          </div>
          <div class="fd-field">
            <label class="fd-label" for="fd-profile-skill-ids">skill_ids（多选）</label>
            <select id="fd-profile-skill-ids" v-model="profileForm.skillIds" class="fd-input" multiple data-field="profile-skill-ids">
              <option v-for="row in skillRows" :key="resourceId(row)" :value="resourceId(row)">
                {{ resourceName(row) }}
              </option>
            </select>
          </div>
          <div class="fd-field">
            <label class="fd-label" for="fd-profile-pre-actions-json">pre_actions_json（可选 JSON 数组）</label>
            <textarea id="fd-profile-pre-actions-json" v-model="profileForm.preActionsJson" class="fd-input fd-textarea" rows="4" data-field="profile-pre-actions-json"></textarea>
          </div>
          <div class="fd-settings__drawer-actions">
            <button class="fd-button fd-button--primary" type="submit" data-field="submit-profile" :disabled="profileSaving">
              {{ profileEditingId === null ? '创建环境档' : '保存修改' }}
            </button>
            <button class="fd-button fd-button--quiet" type="button" data-action="cancel-profile-drawer" @click="closeProfileDrawer">
              取消
            </button>
          </div>
        </form>
      </aside>
    </div>
  </section>
</template>
