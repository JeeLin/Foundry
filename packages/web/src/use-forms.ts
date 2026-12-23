import { reactive, ref, type Ref } from 'vue'
import {
  addRegistryBin,
  addResource,
  createEnvironment as createEnvironmentApi,
  createProject as createProjectApi,
  createSession as createSessionApi,
  createTask as createTaskApi,
  updateResource as updateResourceApi,
  type Environment,
  type Project,
  type ProjectTask,
  type Resource,
  type RuntimeNode,
} from './api'
import { API_FAILED } from './api-failed'
import { ADMISSION_ONE_TIME, AUTO_AGENT, DEFAULT_RESOURCE_KIND, MCP_READ_ONLY, type ViewName } from './model'
import type { AgentSession, Pane } from './use-panes'

type CallApi = <T>(call: () => Promise<T>) => Promise<T | typeof API_FAILED>
type ShowView = (view: ViewName) => void

export interface FormsDeps {
  selectedProjectName: Ref<string>
  runtimeProjects: Ref<Project[]>
  runtimeNodes: Ref<RuntimeNode[]>
  activeTask: Ref<ProjectTask | null>
  drawerOpen: Ref<boolean>
  moreOpen: Ref<boolean>
  activePane: Ref<Pane>
  nextLocalSessionId: () => string
  currentEnvironment: () => Environment | undefined
  requireEnvironment: () => Environment | null
  callApi: CallApi
  loadRuntime: () => Promise<void>
  syncRuntimeEnvironment: (environment: unknown) => void
  message: Ref<string>
  showError: (text: string) => void
  errorMessage: (error: unknown, fallback: string) => string
  show: ShowView
}

function initialFormData() {
  return { name: '', kind: 'Agent', agent: AUTO_AGENT, environment: '', purpose: '', admission: ADMISSION_ONE_TIME, project: '', meta: '', acceptance: '' }
}

function initialResourceForm() {
  return { name: '', address: '', fd_kind: DEFAULT_RESOURCE_KIND, fd_username: '', fd_credential_ref: '', mcp: true, mode: MCP_READ_ONLY, fd_sensitive: false, fd_task_grants: '' }
}

/// The create/edit form for projects, environments, resources, sessions and
/// tasks, including its single in-flight submission.
export function useForms(deps: FormsDeps) {
  const formData = reactive(initialFormData())
  const formTitles: Record<string, string> = { project: '新建项目', environment: '新建环境', bin: '手填 Agent bin', session: '新建 Agent 会话', task: '新建任务' }
  const resourceForm = reactive(initialResourceForm())
  const editingResource = ref<{ environment: string; id: number } | null>(null)
  const activeForm = ref('')
  const submitting = ref(false)

  function openForm(name: string): void {
    Object.assign(formData, initialFormData(), { project: deps.selectedProjectName.value || deps.runtimeProjects.value[0]?.name || '' })
    Object.assign(resourceForm, initialResourceForm())
    editingResource.value = null
    activeForm.value = name
    deps.moreOpen.value = false
  }

  function openResourceForm(environment: string, resource: Resource): void {
    openForm('resource')
    editingResource.value = { environment, id: resource.id }
    formData.environment = environment
    Object.assign(resourceForm, {
      name: resource.name,
      address: resource.address,
      fd_kind: resource.fd_kind || DEFAULT_RESOURCE_KIND,
      fd_username: resource.fd_username || '',
      fd_credential_ref: resource.fd_credential_ref || '',
      mcp: resource.mcp,
      mode: resource.mode,
      fd_sensitive: resource.fd_sensitive ?? false,
      fd_task_grants: resource.fd_task_grants ?? '',
    })
  }

  function closeForm(): void {
    activeForm.value = ''
  }

  /// One form submission is one in-flight request: the submit button is
  /// disabled while it runs, and a second call in the same tick is ignored
  /// instead of posting the same form twice.
  async function submitForm(): Promise<void> {
    if (submitting.value) return
    submitting.value = true
    try {
      await performSubmit()
    } finally {
      submitting.value = false
    }
  }

  async function performSubmit(): Promise<void> {
    const name = (activeForm.value === 'resource' ? resourceForm.name : formData.name).trim()
    if (!name) {
      deps.message.value = '请先填写名称'
      return
    }
    if (activeForm.value === 'project') {
      // Projects always belong to an environment; without one the Hub would
      // reject the POST, so ask the user to create it first.
      const environmentName = formData.environment || deps.requireEnvironment()?.name
      if (!environmentName) return
      const result = await deps.callApi(() => createProjectApi(name, environmentName))
      if (result === API_FAILED) return
      const project = result
      deps.runtimeProjects.value = [...deps.runtimeProjects.value, project]
      closeForm()
      deps.message.value = `已创建：${name}`
      return
    }
    if (activeForm.value === 'bin') {
      const result = await deps.callApi(() => addRegistryBin(name))
      if (result === API_FAILED) return
      await deps.loadRuntime()
      closeForm()
      deps.message.value = `已登记 bin：${name}`
      return
    }
    if (activeForm.value === 'environment') {
      try {
        const result = await createEnvironmentApi(name, formData.purpose.trim(), formData.admission)
        deps.syncRuntimeEnvironment(result)
        closeForm()
        deps.message.value = `已创建环境：${name}`
      } catch (error) {
        deps.showError(`操作失败：${deps.errorMessage(error, '未知错误')}`)
        // The Hub may already hold this environment (created elsewhere); reload
        // so the one the error is about becomes visible instead of staying hidden.
        await deps.loadRuntime()
      }
      return
    }
    if (activeForm.value === 'resource') {
      // Resources belong to the environment the user is working in; the form is
      // only opened from that environment, so it never asks them to pick again.
      const environment = deps.requireEnvironment()
      if (!environment) return
      const editing = editingResource.value
      const result = editing
        ? await deps.callApi(() => updateResourceApi(editing.environment, editing.id, resourceForm))
        : await deps.callApi(() => addResource(environment.name, resourceForm))
      if (result === API_FAILED) return
      await deps.loadRuntime()
      closeForm()
      deps.message.value = `${editingResource.value ? '已更新' : '已创建'}：${name}`
      return
    }
    if (activeForm.value === 'task') {
      const projectName = formData.project || deps.runtimeProjects.value[0]?.name || ''
      if (!projectName) {
        deps.message.value = '请先创建项目'
        return
      }
      const result = await deps.callApi(() => createTaskApi(projectName, name, formData.meta.trim(), formData.acceptance.trim()))
      if (result === API_FAILED) return
      await deps.loadRuntime()
      const task = result
      deps.activeTask.value = task
      closeForm()
      deps.drawerOpen.value = true
      deps.message.value = `已创建任务：${task.id}`
      return
    }
    if (activeForm.value === 'session' || activeForm.value === 'tab') {
      const environment = formData.environment || deps.currentEnvironment()?.name || '自动选择环境'
      const nodeName = deps.runtimeNodes.value[0]?.name ?? ''
      if (activeForm.value === 'session') {
        if (!nodeName) {
          deps.message.value = '请先接入节点'
          return
        }
        const result = await deps.callApi(() => createSessionApi(name, nodeName, formData.agent === AUTO_AGENT ? '' : formData.agent))
        if (result === API_FAILED) return
        await deps.loadRuntime()
      }
      const session: AgentSession = {
        id: deps.nextLocalSessionId(),
        title: name,
        context: environment,
        agent: formData.kind === 'Agent' ? formData.agent : formData.kind,
        status: '已打开',
        node: nodeName || '本机',
        kind: formData.kind,
      }
      deps.activePane.value.tabs.push(session)
      deps.activePane.value.active = deps.activePane.value.tabs.length - 1
      deps.message.value = activeForm.value === 'session' ? `已提交：${name} · ${environment}` : `已打开标签：${name}`
      closeForm()
      return
    }
  }

  async function submitFormAndOpen(): Promise<void> {
    await submitForm()
    if (!activeForm.value) deps.show('workspace')
  }

  return {
    formData,
    formTitles,
    resourceForm,
    editingResource,
    activeForm,
    submitting,
    openForm,
    openResourceForm,
    closeForm,
    submitForm,
    submitFormAndOpen,
  }
}
