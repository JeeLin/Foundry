import { ADMISSION_ONE_TIME } from './model'

export type ApiError = { status: number; message: string }

async function apiError(response: Response): Promise<ApiError> {
  let message = ''
  // Read the body once: after response.json() consumes it, text() can only
  // fail, so a plain-text error would degrade to a bare status code.
  const text = await response.text().catch(() => '')
  try {
    const body: unknown = JSON.parse(text)
    if (body && typeof body === 'object' && 'error' in body && typeof body.error === 'string') {
      message = body.error
    }
  } catch {
    message = text.trim()
  }
  if (!message) message = String(response.status)
  return { status: response.status, message }
}

export type AuthState = { needs_setup: boolean; authenticated: boolean }
export type AdmissionToken = { id: number; token: string; environment: string; revoked: boolean; used: boolean }
export type Resource = {
  id: number
  name: string
  address: string
  mcp: boolean
  mode: string
  fd_sensitive?: boolean
  fd_task_grants?: string
  fd_kind?: string
  fd_username?: string
  fd_credential_ref?: string
}
export type ConfigItem = { name: string; value: string; secret: boolean }
export type AgentConfig = { providers: ConfigItem[]; skills: ConfigItem[]; rules: ConfigItem[]; context: ConfigItem[] }
export type Environment = {
  name: string
  purpose: string
  admission: string
  resources: Resource[]
  config: AgentConfig
  config_version: number
  sync_status: string
  synced_at: number
  next_resource_id: number
  nodes: string[]
  agents: string[]
}
export type Project = { name: string; environment: string; archived: boolean }
export type ProjectTask = {
  id: string
  title: string
  status: string
  meta: string
  why: string
  fd_acceptance?: string
  fd_step?: string
  fd_review?: string
  fd_bugs?: string
  fd_report?: string
  fd_git_ref?: string
  fd_events?: string
  project?: string
}
export type ProjectOverview = {
  projects: Project[]
  stats: { running: number; pending_decision: number; pending_acceptance: number; recent_failed: number }
  tasks: ProjectTask[]
}
export type RuntimeAgent = { id?: string; name: string; status: string; fd_node?: string; fd_reason?: string }
export type RuntimeNode = { name: string; status: string; agents: RuntimeAgent[]; environment?: string }
export type RuntimeSession = { id: string; title: string; cwd: string; fd_node?: string; fd_agent?: string; fd_updated_at?: number }
export type RuntimeRegistry = { id: string; name: string; version: string; license?: string; distribution?: string; authMethods: string[] }
export type Notification = { id: number; kind: string; title: string; meta: string; read: boolean; taskId?: string; context?: Record<string, string> }
export type AuditRecord = { id: number; object: string; action: string; source: string; result: string; at: number }

const apiPaths = {
  projects: '/api/projects',
  environments: '/api/environments',
  sessions: '/api/sessions',
  registry: '/api/registry',
  nodeTokens: '/api/nodes/tokens',
} as const

function malformed(field: string): ApiError {
  return { status: 0, message: `无法读取运行时数据：${field} 格式不正确` }
}

function runtimeArray<T>(value: unknown, field: string): T[] {
  // An absent field can come from an older Hub and reads as empty; a present
  // field of the wrong shape is a bug and must not silently become [].
  if (value === undefined || value === null) return []
  if (!Array.isArray(value)) throw malformed(field)
  return value as T[]
}

function runtimeStats(value: unknown): ProjectOverview['stats'] {
  if (value !== undefined && value !== null && typeof value !== 'object') throw malformed('stats')
  const stats = (value && typeof value === 'object' ? value : {}) as Partial<ProjectOverview['stats']>
  return {
    running: typeof stats.running === 'number' ? stats.running : 0,
    pending_decision: typeof stats.pending_decision === 'number' ? stats.pending_decision : 0,
    pending_acceptance: typeof stats.pending_acceptance === 'number' ? stats.pending_acceptance : 0,
    recent_failed: typeof stats.recent_failed === 'number' ? stats.recent_failed : 0,
  }
}

/// The runtime payload is the only place where untyped JSON becomes app state;
/// normalize it here so consumers can trust the types instead of re-checking
/// every field themselves.
function runtimeProjects(value: unknown): ProjectOverview {
  const overview = (value && typeof value === 'object' ? value : {}) as Partial<ProjectOverview>
  return {
    projects: runtimeArray<Project>(overview.projects, 'projects'),
    stats: runtimeStats(overview.stats),
    tasks: runtimeArray<ProjectTask>(overview.tasks, 'tasks'),
  }
}

type FetchOptions = NonNullable<Parameters<typeof fetch>[1]>

async function send(path: string, init?: FetchOptions): Promise<Response> {
  const response = await fetch(path, init)
  if (!response.ok) throw await apiError(response)
  return response
}

async function request<T>(path: string, init?: FetchOptions): Promise<T> {
  const response = await send(path, init)
  return await response.json() as T
}

function jsonBody<T>(method: 'POST' | 'PUT', path: string, body: unknown): Promise<T> {
  return request<T>(path, {
    method,
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(body),
  })
}

function segment(value: string): string {
  return encodeURIComponent(value)
}

async function requestVoid(path: string, init?: FetchOptions): Promise<void> {
  await send(path, init)
}

export function getAuthState(): Promise<AuthState> {
  return request<AuthState>('/api/auth/state')
}

export type AuthPath = '/api/auth/login' | '/api/auth/setup' | '/api/auth/renew'

export function postAuth(path: AuthPath, password: string, confirm = ''): Promise<unknown> {
  return jsonBody('POST', path, { password, confirm })
}

export function logout(): Promise<void> {
  return requestVoid('/api/auth/logout', { method: 'POST' })
}

export async function loadRuntimeData(): Promise<{
  nodes: RuntimeNode[]
  sessions: RuntimeSession[]
  registry: RuntimeRegistry[]
  tokens: AdmissionToken[]
  notifications: Notification[]
  audit: AuditRecord[]
  environments: Environment[]
  projects: ProjectOverview
}> {
  const paths = [
    '/api/nodes',
    apiPaths.sessions,
    apiPaths.registry,
    apiPaths.nodeTokens,
    '/api/notifications',
    '/api/audit',
    apiPaths.environments,
    apiPaths.projects,
  ]
  const failures: string[] = []
  const results = await Promise.all(paths.map(async (url) => {
    try {
      const response = await send(url)
      const body = await response.json() as unknown
      // An empty JSON body (Hub answer "null") is a failure of that endpoint,
      // not data: report which one so the user can tell them apart.
      if (body === null) {
        failures.push(`${url}: 响应为空`)
        return null
      }
      return body
    } catch (error) {
      const failure = error as Partial<ApiError>
      failures.push(
        typeof failure.status === 'number'
          ? `${url} ${failure.status}: ${failure.message ?? ''}`
          : `${url}: ${error instanceof SyntaxError ? '响应不是 JSON' : failure.message ?? '请求失败'}`,
      )
      return null
    }
  }))
  const [nodes, sessions, registry, tokens, notifications, audit, environments, projects] = results
  if (failures.length > 0) {
    throw { status: 0, message: `无法读取运行时数据（${failures.join('；')}）` } satisfies ApiError
  }
  return {
    nodes: runtimeArray<RuntimeNode>(nodes, 'nodes'),
    sessions: runtimeArray<RuntimeSession>(sessions, 'sessions'),
    registry: runtimeArray<RuntimeRegistry>(registry, 'registry'),
    tokens: runtimeArray<AdmissionToken>(tokens, 'tokens'),
    notifications: runtimeArray<Notification>(notifications, 'notifications'),
    audit: runtimeArray<AuditRecord>(audit, 'audit'),
    environments: runtimeArray<Environment>(environments, 'environments'),
    projects: runtimeProjects(projects),
  }
}

export function createProject(name: string, environment: string): Promise<Project> {
  return jsonBody('POST', apiPaths.projects, { name, environment })
}

export function deleteProject(name: string): Promise<unknown> {
  return request(`${apiPaths.projects}/${segment(name)}`, { method: 'DELETE' })
}

export function deleteEnvironment(name: string): Promise<unknown> {
  return request(`${apiPaths.environments}/${segment(name)}`, { method: 'DELETE' })
}

export function archiveProject(name: string): Promise<unknown> {
  return jsonBody('PUT', `${apiPaths.projects}/${segment(name)}/archive`, { archived: true })
}

export function renameProject(name: string, next: string): Promise<Project> {
  return jsonBody('PUT', `${apiPaths.projects}/${segment(name)}`, { name: next })
}

export function decideTask(project: string, taskId: string, decision: string, reason: string): Promise<unknown> {
  return jsonBody('POST', `${apiPaths.projects}/${segment(project)}/tasks/${segment(taskId)}/decision`, { decision, reason })
}

export function createEnvironment(name: string, purpose = '', admission = ADMISSION_ONE_TIME): Promise<Environment> {
  return jsonBody('POST', apiPaths.environments, { name, purpose, admission })
}

export function copyEnvironment(source: string, name: string): Promise<Environment> {
  return jsonBody('POST', `${apiPaths.environments}/${segment(source)}/copy`, { name })
}

export function syncEnvironment(name: string): Promise<Environment> {
  return request(`${apiPaths.environments}/${segment(name)}/sync`, { method: 'POST' })
}

export function copyEnvironmentConfig(name: string, source: string): Promise<Environment> {
  return jsonBody('POST', `${apiPaths.environments}/${segment(name)}/copy-config`, { source })
}

export function updateEnvironmentConfig(name: string, config: AgentConfig): Promise<Environment> {
  return jsonBody('PUT', `${apiPaths.environments}/${segment(name)}/agent-config`, config)
}

export function addResource(environment: string, payload: unknown): Promise<Resource> {
  return jsonBody('POST', `${apiPaths.environments}/${segment(environment)}/resources`, payload)
}

export function updateResource(environment: string, id: number, payload: unknown): Promise<Resource> {
  return jsonBody('PUT', `${apiPaths.environments}/${segment(environment)}/resources/${id}`, payload)
}

export function removeResource(environment: string, id: number): Promise<unknown> {
  return request(`${apiPaths.environments}/${segment(environment)}/resources/${id}`, { method: 'DELETE' })
}

export function createTask(project: string, title: string, meta: string, acceptance: string): Promise<ProjectTask> {
  return jsonBody('POST', `${apiPaths.projects}/${segment(project)}/tasks`, { title, meta, acceptance })
}

export function taskAction(project: string, taskId: string, action: string, values: { node?: string; meta?: string; acceptance?: string } = {}): Promise<ProjectTask> {
  return jsonBody('POST', `${apiPaths.projects}/${segment(project)}/tasks/${segment(taskId)}/action`, { action, ...values })
}

export function grantResource(environment: string, id: number, taskId: string): Promise<Resource> {
  return jsonBody('POST', `${apiPaths.environments}/${segment(environment)}/resources/${id}/grant`, { task_id: taskId })
}

export function resourceAccess(environment: string, id: number, taskId: string): Promise<{ allowed: boolean }> {
  return request(`${apiPaths.environments}/${segment(environment)}/resources/${id}/access?task=${segment(taskId)}`)
}

export function createToken(environment: string): Promise<AdmissionToken> {
  return jsonBody('POST', apiPaths.nodeTokens, { environment })
}

export function revokeToken(id: number): Promise<unknown> {
  return jsonBody('POST', `${apiPaths.nodeTokens}/revoke`, { id })
}

export function requestRegistryScan(): Promise<unknown> {
  return request(`${apiPaths.registry}/scan`, { method: 'POST' })
}

export function addRegistryBin(bin: string): Promise<unknown> {
  return jsonBody('POST', `${apiPaths.registry}/bin`, { bin })
}

export function createSession(title: string, nodeName: string, agent: string): Promise<unknown> {
  return jsonBody('POST', apiPaths.sessions, { title, node_name: nodeName, agent })
}

export function resumeSession(sessionId: string, fdNode: string, fdAgent: string): Promise<unknown> {
  return jsonBody('POST', `${apiPaths.sessions}/resume`, { session_id: sessionId, fd_node: fdNode, fd_agent: fdAgent })
}

export function readAllNotifications(): Promise<unknown> {
  return request('/api/notifications/read-all', { method: 'POST' })
}
