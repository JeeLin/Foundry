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
import { ADMISSION_ONE_TIME, AUTO_AGENT, NEEDS_ENVIRONMENT, NEEDS_PROJECT, NODE_ONLINE, resourceFields, type ViewName } from './model'
import type { Pane } from './use-panes'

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
  currentEnvironment: () => Environment | undefined
  requireEnvironment: () => Environment | null
  /// The environment a create form was opened for when that differs from the
  /// page's current environment, e.g. from that environment's rail menu.
  formEnvironment: Ref<string>
  callApi: CallApi
  loadRuntime: () => Promise<void>
  syncRuntimeEnvironment: (environment: unknown) => void
  /// Opens a resource that was just created from a pane tab in that pane.
  placedResource: (resource: Resource | undefined) => void
  message: Ref<string>
  showError: (text: string) => void
  errorMessage: (error: unknown, fallback: string) => string
  show: ShowView
}

function initialFormData() {
  return { name: '', kind: 'Agent', agent: AUTO_AGENT, environment: '', purpose: '', admission: ADMISSION_ONE_TIME, project: '', meta: '', acceptance: '' }
}

/// The create/edit form for projects, environments, resources, sessions and
/// tasks, including its single in-flight submission.
export function useForms(deps: FormsDeps) {
  const formData = reactive(initialFormData())
  const formTitles: Record<string, string> = { project: '新建项目', environment: '新建环境', bin: '手填 Agent bin', session: '新建 Agent 会话', task: '新建任务' }
  const resourceForm = reactive(resourceFields())
  const editingResource = ref<{ environment: string; id: number } | null>(null)
  const activeForm = ref('')
  const submitting = ref(false)

  function openForm(name: string): void {
    Object.assign(formData, initialFormData(), { project: deps.selectedProjectName.value || deps.runtimeProjects.value[0]?.name || '' })
    Object.assign(resourceForm, resourceFields())
    editingResource.value = null
    deps.formEnvironment.value = ''
    activeForm.value = name
    deps.moreOpen.value = false
  }

  function openResourceForm(environment: string, resource: Resource): void {
    openForm('resource')
    editingResource.value = { environment, id: resource.id }
    deps.formEnvironment.value = environment
    Object.assign(resourceForm, resourceFields(resource))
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
      // A resource is created for the environment the form was opened from --
      // the rail menu can open it for an environment other than the current
      // one -- so it never asks the user to pick again.
      const environment = deps.formEnvironment.value || deps.requireEnvironment()?.name
      if (!environment) return
      const editing = editingResource.value
      const result = editing
        ? await deps.callApi(() => updateResourceApi(editing.environment, editing.id, resourceForm))
        : await deps.callApi(() => addResource(environment, resourceForm))
      if (result === API_FAILED) return
      await deps.loadRuntime()
      closeForm()
      deps.message.value = `${editingResource.value ? '已更新' : '已创建'}：${name}`
      if (!editing && result && typeof result === 'object') deps.placedResource(result)
      return
    }
    if (activeForm.value === 'task') {
      const projectName = formData.project || deps.runtimeProjects.value[0]?.name || ''
      if (!projectName) {
        deps.message.value = NEEDS_PROJECT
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
    if (activeForm.value === 'session') {
      const environmentName = formData.environment || deps.currentEnvironment()?.name
      if (!environmentName) {
        deps.message.value = NEEDS_ENVIRONMENT
        return
      }
      // The chosen environment decides the node: a session started on a node
      // from another environment would run outside the selected one.
      const nodes = deps.runtimeNodes.value.filter((node) => node.environment === environmentName)
      const nodeName = nodes.find((node) => node.status === NODE_ONLINE)?.name ?? nodes[0]?.name ?? ''
      if (!nodeName) {
        deps.message.value = `环境 ${environmentName} 还没有接入节点`
        return
      }
      const result = await deps.callApi(() => createSessionApi(name, nodeName, formData.agent === AUTO_AGENT ? '' : formData.agent))
      if (result === API_FAILED) return
      await deps.loadRuntime()
      // No placeholder tab: the agent assigns the real session id, and a tab
      // with an invented id would dodge the already-open check and start the
      // session twice. The session shows up in the list once the node reports.
      deps.message.value = `已提交：${name} · ${environmentName}`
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
