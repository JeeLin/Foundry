export type ApiError = { status: number }

export type AuthState = { needs_setup: boolean; authenticated: boolean }
export type AdmissionToken = { token: string; revoked: boolean; used: boolean }
export type Resource = {
  id: number
  name: string
  address: string
  mcp: boolean
  mode: string
  fd_sensitive?: boolean
  fd_task_grants?: string
  kind?: string
}
export type ConfigItem = { name: string; value: string; secret: boolean }
export type AgentConfig = { providers: ConfigItem[]; skills: ConfigItem[]; rules: ConfigItem[]; context: ConfigItem[] }
export type Environment = {
  name: string
  resources: Resource[]
  config: AgentConfig
  config_version: number
  sync_status: string
  synced_at: number
  next_resource_id: number
  nodes: string[]
  agents: string[]
  status?: string
  resourcesCount?: number
}
export type Project = { name: string; environment: string; archived: boolean }
export type ProjectTask = {
  id: string
  title: string
  status: string
  meta: string
  why: string
  fd_step?: string
  fd_review?: string
  fd_bugs?: string
  fd_report?: string
  fd_git_ref?: string
  fd_events?: string
}
export type ProjectOverview = {
  projects: Project[]
  stats: { running: number; pending_decision: number; pending_acceptance: number; recent_failed: number }
  tasks: ProjectTask[]
}
export type RuntimeNode = { name: string; status: string; agents: Array<{ name: string; status: string }> }
export type RuntimeSession = { id: string; title: string; cwd: string; fd_node?: string; fd_agent?: string; fd_status?: string }
export type RuntimeRegistry = { id: string; name: string; version: string; authMethods: string[] }
export type Notification = { kind: string; title: string; meta: string; read: boolean }
export type AuditRecord = { object: string; action: string; source: string; result: string }

type RequestOptions = { method?: string; headers?: Record<string, string>; body?: string }
type ApiResult<T> = T | null

async function request<T>(path: string, init?: RequestOptions): Promise<ApiResult<T>> {
  const response = await fetch(path, init)
  if (!response.ok) {
    const error: ApiError = { status: response.status }
    throw error
  }
  return await response.json() as T
}

function jsonPost<T>(path: string, body: unknown): Promise<ApiResult<T>> {
  return request<T>(path, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(body),
  })
}

function jsonPut<T>(path: string, body: unknown): Promise<ApiResult<T>> {
  return request<T>(path, {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(body),
  })
}

function segment(value: string): string {
  return encodeURIComponent(value)
}

export async function getAuthState(): Promise<AuthState> {
  const response = await fetch('/api/auth/state')
  if (!response.ok) throw { status: response.status } satisfies ApiError
  return await response.json() as AuthState
}

export function postAuth(path: '/api/auth/login' | '/api/auth/setup' | '/api/auth/renew', password: string, confirm = ''): Promise<ApiResult<unknown>> {
  return jsonPost(path, { password, confirm })
}

export function logout(): Promise<Response> {
  return fetch('/api/auth/logout', { method: 'POST' })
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
  const results = await Promise.all(paths.map(async (url) => {
    const response = await fetch(url)
    if (!response.ok) return null
    try {
      return await response.json() as unknown
    } catch {
      return null
    }
  }))
  const [nodes, sessions, registry, tokens, notifications, audit, environments, projects] = results
  if (!nodes || !sessions || !registry || !tokens || !notifications || !audit || !environments || !projects) {
    throw { status: 0 } satisfies ApiError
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

export function createProject(name: string, environment: string): Promise<ApiResult<Project>> {
  return jsonPost('/api/projects', { name, environment })
}

export function archiveProject(name: string): Promise<ApiResult<unknown>> {
  return jsonPut(`/api/projects/${segment(name)}/archive`, { archived: true })
}

export function decideTask(project: string, taskId: string, decision: string, reason: string): Promise<ApiResult<unknown>> {
  return jsonPost(`/api/projects/${segment(project)}/tasks/${segment(taskId)}/decision`, { decision, reason })
}

export function createEnvironment(name: string): Promise<ApiResult<Environment>> {
  return jsonPost('/api/environments', { name })
}

export function copyEnvironment(source: string, name: string): Promise<ApiResult<Environment>> {
  return jsonPost(`/api/environments/${segment(source)}/copy`, { name })
}

export function syncEnvironment(name: string): Promise<ApiResult<Environment>> {
  return request(`/api/environments/${segment(name)}/sync`, { method: 'POST' })
}

export function copyEnvironmentConfig(name: string, source: string): Promise<ApiResult<Environment>> {
  return jsonPost(`/api/environments/${segment(name)}/copy-config`, { source })
}

export function addResource(environment: string, payload: unknown): Promise<ApiResult<Resource>> {
  return jsonPost(`/api/environments/${segment(environment)}/resources`, payload)
}

export function updateResource(environment: string, id: number, payload: unknown): Promise<ApiResult<Resource>> {
  return jsonPut(`/api/environments/${segment(environment)}/resources/${id}`, payload)
}

export function grantResource(environment: string, id: number, taskId: string): Promise<ApiResult<Resource>> {
  return jsonPost(`/api/environments/${segment(environment)}/resources/${id}/grant`, { task_id: taskId })
}

export function resourceAccess(environment: string, id: number, taskId: string): Promise<ApiResult<{ allowed: boolean }>> {
  return request(`/api/environments/${segment(environment)}/resources/${id}/access?task=${segment(taskId)}`)
}

export function createToken(): Promise<ApiResult<AdmissionToken>> {
  return request('/api/nodes/tokens', { method: 'POST' })
}

export function revokeToken(token: string): Promise<ApiResult<unknown>> {
  return jsonPost('/api/nodes/tokens/revoke', { token })
}

export function requestRegistryScan(): Promise<ApiResult<unknown>> {
  return request('/api/registry/scan', { method: 'POST' })
}

export function addRegistryBin(bin: string): Promise<ApiResult<unknown>> {
  return jsonPost('/api/registry/bin', { bin })
}

export function createSession(title: string, nodeName: string, agent: string): Promise<ApiResult<unknown>> {
  return jsonPost('/api/sessions', { title, node_name: nodeName, agent })
}

export function resumeSession(sessionId: string, fdNode: string, fdAgent: string): Promise<ApiResult<unknown>> {
  return jsonPost('/api/sessions/resume', { session_id: sessionId, fd_node: fdNode, fd_agent: fdAgent })
}

export function readAllNotifications(): Promise<ApiResult<unknown>> {
  return request('/api/notifications/read-all', { method: 'POST' })
}
