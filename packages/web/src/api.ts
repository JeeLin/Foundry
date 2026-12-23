export type ApiError = { status: number; message: string }

async function apiError(response: Response): Promise<ApiError> {
  let message = ''
  try {
    const body: unknown = await response.json()
    if (body && typeof body === 'object' && 'error' in body && typeof body.error === 'string') {
      message = body.error
    }
  } catch {
    message = ''
  }
  if (!message) {
    try {
      message = (await response.text()).trim()
    } catch {
      message = ''
    }
  }
  if (!message) message = String(response.status)
  return { status: response.status, message }
}

export type AuthState = { needs_setup: boolean; authenticated: boolean }
export type AdmissionToken = { id: number; token: string; revoked: boolean; used: boolean }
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
export type RuntimeNode = { name: string; status: string; agents: RuntimeAgent[] }
export type RuntimeSession = { id: string; title: string; cwd: string; fd_node?: string; fd_agent?: string; fd_status?: string }
export type RuntimeRegistry = { id: string; name: string; version: string; license?: string; distribution?: string; authMethods: string[] }
export type Notification = { id: number; kind: string; title: string; meta: string; read: boolean; taskId?: string; context?: Record<string, string> }
export type AuditRecord = { id: number; object: string; action: string; source: string; result: string; at: number }

type RequestOptions = { method?: string; headers?: Record<string, string>; body?: string }
async function request<T>(path: string, init?: RequestOptions): Promise<T> {
  const response = await fetch(path, init)
  if (!response.ok) throw await apiError(response)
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

async function requestVoid(path: string, init?: RequestOptions): Promise<void> {
  const response = await fetch(path, init)
  if (!response.ok) throw await apiError(response)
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
    '/api/sessions',
    '/api/registry',
    '/api/nodes/tokens',
    '/api/notifications',
    '/api/audit',
    '/api/environments',
    '/api/projects',
  ]
  const failures: string[] = []
  const results = await Promise.all(paths.map(async (url) => {
    const response = await fetch(url)
    if (!response.ok) {
      const error = await apiError(response)
      failures.push(`${url} ${error.status}: ${error.message}`)
      return null
    }
    try {
      return await response.json() as unknown
    } catch {
      failures.push(`${url}: 响应不是 JSON`)
      return null
    }
  }))
  const [nodes, sessions, registry, tokens, notifications, audit, environments, projects] = results
  if (failures.length > 0) {
    throw { status: 0, message: `无法读取运行时数据（${failures.join('；')}）` } satisfies ApiError
  }
  if (!nodes || !sessions || !registry || !tokens || !notifications || !audit || !environments || !projects) {
    throw { status: 0, message: '无法读取运行时数据' } satisfies ApiError
  }
  return {
    nodes: nodes as RuntimeNode[],
    sessions: sessions as RuntimeSession[],
    registry: registry as RuntimeRegistry[],
    tokens: tokens as AdmissionToken[],
    notifications: notifications as Notification[],
    audit: audit as AuditRecord[],
    environments: environments as Environment[],
    projects: projects as ProjectOverview,
  }
}

export function createProject(name: string, environment: string): Promise<Project> {
  return jsonBody('POST', '/api/projects', { name, environment })
}

export function deleteProject(name: string): Promise<unknown> {
  return request(`/api/projects/${segment(name)}`, { method: 'DELETE' })
}

export function deleteEnvironment(name: string): Promise<unknown> {
  return request(`/api/environments/${segment(name)}`, { method: 'DELETE' })
}

export function archiveProject(name: string): Promise<unknown> {
  return jsonBody('PUT', `/api/projects/${segment(name)}/archive`, { archived: true })
}

export function renameProject(name: string, next: string): Promise<Project> {
  return jsonBody('PUT', `/api/projects/${segment(name)}`, { name: next })
}

export function decideTask(project: string, taskId: string, decision: string, reason: string): Promise<unknown> {
  return jsonBody('POST', `/api/projects/${segment(project)}/tasks/${segment(taskId)}/decision`, { decision, reason })
}

export function createEnvironment(name: string, purpose = '', admission = '一次性令牌'): Promise<Environment> {
  return jsonBody('POST', '/api/environments', { name, purpose, admission })
}

export function copyEnvironment(source: string, name: string): Promise<Environment> {
  return jsonBody('POST', `/api/environments/${segment(source)}/copy`, { name })
}

export function syncEnvironment(name: string): Promise<Environment> {
  return request(`/api/environments/${segment(name)}/sync`, { method: 'POST' })
}

export function copyEnvironmentConfig(name: string, source: string): Promise<Environment> {
  return jsonBody('POST', `/api/environments/${segment(name)}/copy-config`, { source })
}

export function updateEnvironmentConfig(name: string, config: AgentConfig): Promise<Environment> {
  return jsonBody('PUT', `/api/environments/${segment(name)}/agent-config`, config)
}

export function addResource(environment: string, payload: unknown): Promise<Resource> {
  return jsonBody('POST', `/api/environments/${segment(environment)}/resources`, payload)
}

export function updateResource(environment: string, id: number, payload: unknown): Promise<Resource> {
  return jsonBody('PUT', `/api/environments/${segment(environment)}/resources/${id}`, payload)
}

export function removeResource(environment: string, id: number): Promise<unknown> {
  return request(`/api/environments/${segment(environment)}/resources/${id}`, { method: 'DELETE' })
}

export function createTask(project: string, title: string, meta: string, acceptance: string): Promise<ProjectTask> {
  return jsonBody('POST', `/api/projects/${segment(project)}/tasks`, { title, meta, acceptance })
}

export function taskAction(project: string, taskId: string, action: string, values: { node?: string; meta?: string; acceptance?: string } = {}): Promise<ProjectTask> {
  return jsonBody('POST', `/api/projects/${segment(project)}/tasks/${segment(taskId)}/action`, { action, ...values })
}

export function grantResource(environment: string, id: number, taskId: string): Promise<Resource> {
  return jsonBody('POST', `/api/environments/${segment(environment)}/resources/${id}/grant`, { task_id: taskId })
}

export function resourceAccess(environment: string, id: number, taskId: string): Promise<{ allowed: boolean }> {
  return request(`/api/environments/${segment(environment)}/resources/${id}/access?task=${segment(taskId)}`)
}

export function createToken(): Promise<AdmissionToken> {
  return request('/api/nodes/tokens', { method: 'POST' })
}

export function revokeToken(id: number): Promise<unknown> {
  return jsonBody('POST', '/api/nodes/tokens/revoke', { id })
}

export function requestRegistryScan(): Promise<unknown> {
  return request('/api/registry/scan', { method: 'POST' })
}

export function addRegistryBin(bin: string): Promise<unknown> {
  return jsonBody('POST', '/api/registry/bin', { bin })
}

export function createSession(title: string, nodeName: string, agent: string): Promise<unknown> {
  return jsonBody('POST', '/api/sessions', { title, node_name: nodeName, agent })
}

export function resumeSession(sessionId: string, fdNode: string, fdAgent: string): Promise<unknown> {
  return jsonBody('POST', '/api/sessions/resume', { session_id: sessionId, fd_node: fdNode, fd_agent: fdAgent })
}

export function readAllNotifications(): Promise<unknown> {
  return request('/api/notifications/read-all', { method: 'POST' })
}
