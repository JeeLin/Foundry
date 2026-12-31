export type ApiError = { status: number; message: string }

async function apiError(response: Response): Promise<ApiError> {
  const text = await response.text().catch(() => '')
  let message = ''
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

type AuthState = { needs_setup: boolean; authenticated: boolean }
export type AdmissionToken = { id: number; token: string; environment: string; revoked: boolean; used: boolean }
export type ResourceConfig = {
  port?: number
  database?: string
  path?: string
  dialect?: string
  bucket?: string
  region?: string
  endpoint?: string
  auth_mode?: string
  host_key_fingerprint?: string
  db?: number
}
export type Resource = {
  id: number
  environment: string
  name: string
  address: string
  mcp: boolean
  mode: string
  fd_sensitive: boolean
  fd_session_grants: string
  fd_kind: string
  fd_username: string
  fd_credential_hint: string
  fd_config: ResourceConfig
  fd_node: string
}
export type AvailableResource = {
  resource: Resource
  enabled: boolean
}
export type Environment = {
  name: string
  purpose: string
  admission: string
  resources: Resource[]
  available_resources: AvailableResource[]
  next_resource_id: number
  nodes: string[]
  agents: string[]
}
type RuntimeAgent = { id: string; name: string; status: string; fd_node?: string; fd_reason?: string | null }
export type RuntimeNode = {
  name: string
  fingerprint: string
  environment: string
  status: string
  last_seen: number
  agents: RuntimeAgent[]
  tags: string[]
  current: string
  os?: string
  arch?: string
  hostname?: string
  version?: string
}
export type NodeLogs = {
  node: string
  lines: string[]
  total: number
  offset: number
  limit: number
  has_more: boolean
}
export type ChatSession = {
  id: string
  title: string
  message: string
  environment: string
  agent: string
  model_provider: string
  model: string
  project_id: string
  node: string
  agent_session_id: string
  work_dir: string
  bypass: boolean
  status: string
  created_at: number
  updated_at: number
  fd_flow: string
  fd_step_current: string
  fd_step_done: number
  fd_step_total: number
  base_commit: string
  fd_work_branch: string
  fd_node_id: string
  fd_pr_url: string
  fd_transfer_to: string
  fd_merge_state: string
  fd_switch_state: string
  fd_issue_number: number
  fd_issue_url: string
  fd_issue_title: string
  archived: boolean
}
export type SessionEvent = {
  id: number
  session_id: string
  kind: string
  body: string
  tool_name: string
  tool_detail: string
  diff: string
  created_at: number
}
export type SessionStep = {
  session_id: string
  seq: number
  title: string
  status: string
  started_at: number | null
  finished_at: number | null
  attempt: number
  fd_detail: { history?: Array<{ started_at: number | null; finished_at: number | null }>; note?: string } & Record<string, unknown>
}
export type AttachmentInfo = { id: string; name: string; mime: string; size: number }
type CreatedSession = { session: ChatSession; event: SessionEvent }
type SessionInput = { agent: string; provider: string; model: string; project_id: string; node: string; environment: string }
type SessionPlan = {
  environment: string
  node: string
  candidates: string[]
  defaults: string
  project_id: string
  project_name: string
  git_repo: string
  base_branch: string
  branch_prefix: string
  can_submit: boolean
  reason: string
}
export type Provider = { name: string; endpoint: string; default_model: string; models: string[]; credential_hint: string; has_credential: boolean }
export type Skill = { name: string; body: string }
export type ProjectDefaults = { agent: string; provider: string; model: string; skills: string }
export type Project = {
  id: string
  name: string
  environments: string[]
  git_platform_id: string
  git_repo: string
  base_branch: string
  defaults: ProjectDefaults
  merge_strategy: string
  archived: boolean
  running_count?: number
  pending_count?: number
}
export type GitPlatform = { id: string; name: string; kind: string; base_url: string; clone_protocol: string; credential_hint: string }
export type GitPlatformInput = { name: string; kind: string; base_url: string; credential?: string; clone_protocol: string }
export type GitOAuthStartInput = { name: string; kind: string; base_url: string; clone_protocol: string; redirect_uri: string }
export type OAuthSetup = {
  label: string
  env_id: string
  env_secret: string
  callback_url: string
  create_url: string
  message: string
}
export type GitOAuthStart = { authorize_url: string; setup?: OAuthSetup }
export type GitIssue = { number: number; title: string; body: string; state: string; labels: string[]; url: string }
export type ProjectInput = {
  name: string
  environments: string[]
  git_platform_id?: string
  git_repo?: string
  base_branch?: string
  defaults?: ProjectDefaults
  merge_strategy?: string
}
export type Preference = { id: number; tag: string; text: string }
export type ApprovalRule = { id: number; environment: string; action: string; condition: string; enabled: boolean }
type LastSessionChoices = { agent: string; provider: string; model: string; project_id: string; node: string }
export type HubSettings = { default_environment: string; last_choices: LastSessionChoices }
export type SessionOptions = {
  agents: string[]
  environments: string[]
  providers: Provider[]
  projects: { id: string; name: string; environments: string[]; defaults_text: string; git_repo: string; base_branch: string }[]
  nodes: RuntimeNode[]
  default_environment: string
  last_choices: LastSessionChoices
  preview: SessionPlan
}
export type HandoffRequest = { project_id: string; node: string; environment: string; message?: string }
type SessionCreateRequest = {
  title?: string
  node: string
  agent: string
  message: string
  provider: string
  model: string
  project_id: string
  bypass: boolean
  environment: string
  issue_number?: number
  attachments?: string[]
}
export type RuntimeRegistry = { id: string; name: string; version: string; license?: string; distribution?: string; authMethods: string[]; description?: string; repository?: string; icon?: string }
export type Notification = { id: number; kind: string; title: string; meta: string; read: boolean; taskId?: string; context?: Record<string, string> }
export type AuditRecord = { id: number; object: string; action: string; source: string; result: string; detail: string; at: number }

const apiPaths = {
  environments: '/api/environments',
  sessions: '/api/sessions',
  sessionOptions: '/api/session-options',
  registry: '/api/registry',
  nodeTokens: '/api/nodes/tokens',
  settings: '/api/settings',
} as const

function malformed(field: string): ApiError {
  return { status: 0, message: `无法读取运行时数据：${field} 格式不正确` }
}

function runtimeArray<T>(value: unknown, field: string): T[] {
  if (!Array.isArray(value)) throw malformed(field)
  return value as T[]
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

function jsonBody<T>(method: 'POST' | 'PUT' | 'DELETE', path: string, body?: unknown): Promise<T> {
  return request<T>(path, {
    method,
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(body ?? {}),
  })
}

function segment(value: string): string {
  return encodeURIComponent(value)
}

export function getAuthState(): Promise<AuthState> {
  return request<AuthState>('/api/auth/state')
}

export type AuthPath = '/api/auth/login' | '/api/auth/setup' | '/api/auth/renew'

export function postAuth(path: AuthPath, password: string, confirm = ''): Promise<unknown> {
  return jsonBody('POST', path, { password, confirm })
}

export function logout(): Promise<void> {
  return send('/api/auth/logout', { method: 'POST' }).then(() => undefined)
}

type RuntimeData = {
  nodes: RuntimeNode[]
  sessions: ChatSession[]
  registry: RuntimeRegistry[]
  tokens: AdmissionToken[]
  notifications: Notification[]
  audit: AuditRecord[]
  environments: Environment[]
  resources: Resource[]
  sessionOptions: SessionOptions
  settings: HubSettings
}

export async function loadRuntimeData(): Promise<RuntimeData> {
  const paths = [
    '/api/nodes',
    apiPaths.sessions,
    apiPaths.registry,
    apiPaths.nodeTokens,
    '/api/notifications',
    '/api/audit',
    apiPaths.environments,
    apiPaths.sessionOptions,
    apiPaths.settings,
    '/api/resources',
  ]
  const results = await Promise.allSettled(paths.map((path) => request<unknown>(path)))
  const failures: string[] = []
  results.forEach((result, index) => {
    if (result.status === 'rejected') failures.push(`${paths[index]}（${(result.reason as Partial<ApiError> | undefined)?.message ?? ''}）`)
  })
  if (failures.length > 0) {
    const rejected = results.find((result) => result.status === 'rejected') as PromiseRejectedResult | undefined
    const wrapped = new Error(`无法读取运行时数据（${failures.join('、')}）`) as Error & { status?: number }
    if (rejected && typeof rejected.reason === 'object' && rejected.reason !== null && 'status' in rejected.reason && typeof (rejected.reason as { status: unknown }).status === 'number') {
      wrapped.status = (rejected.reason as { status: number }).status
    }
    throw wrapped
  }
  const values = results.map((result) => (result as PromiseFulfilledResult<unknown>).value)
  return {
    nodes: runtimeArray<RuntimeNode>(values[0], 'nodes'),
    sessions: runtimeArray<ChatSession>(values[1], 'sessions'),
    registry: runtimeArray<RuntimeRegistry>(values[2], 'registry'),
    tokens: runtimeArray<AdmissionToken>(values[3], 'tokens'),
    notifications: runtimeArray<Notification>(values[4], 'notifications'),
    audit: runtimeArray<AuditRecord>(values[5], 'audit'),
    environments: runtimeArray<Environment>(values[6], 'environments'),
    sessionOptions: values[7] as SessionOptions,
    settings: values[8] as HubSettings,
    resources: runtimeArray<Resource>(values[9], 'resources'),
  }
}

export function getSessionOptions(input: Partial<SessionInput> = {}): Promise<SessionOptions> {
  const query = new URLSearchParams()
  for (const key of ['agent', 'provider', 'model', 'project_id', 'node', 'environment'] as const) {
    const value = input[key]
    if (value && !(key === 'node' && value === '自动')) query.set(key, value)
  }
  const suffix = query.toString()
  return request<SessionOptions>(`${apiPaths.sessionOptions}${suffix ? `?${suffix}` : ''}`)
}

export function createSession(body: SessionCreateRequest): Promise<CreatedSession> {
  return jsonBody('POST', apiPaths.sessions, body)
}

export function uploadAttachment(file: File): Promise<AttachmentInfo> {
  const body = new FormData()
  body.append('file', file)
  return request<AttachmentInfo>('/api/attachments', { method: 'POST', body })
}

export function sessionEvents(id: string): Promise<SessionEvent[]> {
  return request<SessionEvent[]>(`${apiPaths.sessions}/${segment(id)}/events`)
}

export function sessionSteps(id: string): Promise<SessionStep[]> {
  return request<SessionStep[]>(`${apiPaths.sessions}/${segment(id)}/steps`)
}

export function resumeSession(sessionId: string, node: string, agent: string, message = '', attachments: string[] = []): Promise<unknown> {
  return jsonBody('POST', `${apiPaths.sessions}/resume`, { session_id: sessionId, fd_node: node, fd_agent: agent, fd_message: message, attachments })
}

export interface PermissionRequestView {
  request_id: string
  session_id: string
  title: string
  tool_name: string
  options: string[]
  status: string
  decision: string
  auto: boolean
}

export function getPermission(sessionId: string): Promise<PermissionRequestView | null> {
  return request<PermissionRequestView | null>(`/api/sessions/${segment(sessionId)}/permission`)
}

export function decidePermissionRequest(sessionId: string, decision: 'approve_once' | 'allow_session' | 'deny', requestId = ''): Promise<PermissionRequestView> {
  return jsonBody('POST', `/api/sessions/${segment(sessionId)}/permission/decision`, { decision, request_id: requestId }) as Promise<PermissionRequestView>
}

export function setSessionBypass(sessionId: string, enabled: boolean): Promise<unknown> {
  return jsonBody('POST', `/api/sessions/${segment(sessionId)}/bypass`, { enabled })
}

export function listSessions(includeArchived = false): Promise<ChatSession[]> {
  return request<ChatSession[]>(includeArchived ? `${apiPaths.sessions}?include_archived=1` : apiPaths.sessions)
}

export type ImportableSession = {
  id: string
  title: string
  node: string
  agent: string
  environment: string
  updated_at: number
}

export function listImportableSessions(): Promise<ImportableSession[]> {
  return request<ImportableSession[]>('/api/sessions/importable')
}

export function importSession(sessionId: string, node: string): Promise<ChatSession> {
  return jsonBody('POST', '/api/sessions/import', { session_id: sessionId, node })
}

export function listProjects(): Promise<Project[]> {
  return request<Project[]>('/api/projects')
}

export function listProjectIssues(id: string): Promise<GitIssue[]> {
  return request<GitIssue[]>(`/api/projects/${segment(id)}/issues`)
}

export function getProject(id: string): Promise<Project> {
  return request<Project>(`/api/projects/${segment(id)}`)
}

export function createProject(input: ProjectInput): Promise<Project> {
  return jsonBody('POST', '/api/projects', input)
}

export function updateProject(id: string, input: ProjectInput): Promise<Project> {
  return jsonBody('PUT', `/api/projects/${segment(id)}`, input)
}

export function archiveProject(id: string, confirmRunning = false): Promise<Project> {
  return jsonBody('POST', `/api/projects/${segment(id)}/archive`, { confirm_running: confirmRunning })
}

export function restoreProject(id: string): Promise<Project> {
  return jsonBody('POST', `/api/projects/${segment(id)}/restore`, {})
}

export function handoffSession(id: string, body: HandoffRequest): Promise<{ session: ChatSession; event: SessionEvent }> {
  return jsonBody('POST', `/api/sessions/${segment(id)}/handoff`, body) as Promise<{ session: ChatSession; event: SessionEvent }>
}

export function syncSessionBranch(id: string): Promise<ChatSession> {
  return jsonBody('POST', `/api/sessions/${segment(id)}/sync-branch`, {}) as Promise<ChatSession>
}

export function mergeSession(id: string, strategy?: string): Promise<ChatSession> {
  return jsonBody('POST', `/api/sessions/${segment(id)}/merge`, strategy ? { strategy } : {}) as Promise<ChatSession>
}

export function cleanupWorktree(id: string, confirmForce: boolean): Promise<ChatSession> {
  return jsonBody('POST', `/api/sessions/${segment(id)}/cleanup-worktree`, { confirm_force: confirmForce }) as Promise<ChatSession>
}

export function completeSession(id: string): Promise<ChatSession> {
  return jsonBody('POST', `/api/sessions/${segment(id)}/complete`, {}) as Promise<ChatSession>
}

export function archiveSession(id: string): Promise<ChatSession> {
  return jsonBody('POST', `/api/sessions/${segment(id)}/archive`, {}) as Promise<ChatSession>
}

export function restoreSession(id: string): Promise<ChatSession> {
  return jsonBody('POST', `/api/sessions/${segment(id)}/restore`, {}) as Promise<ChatSession>
}

export function deleteSession(id: string): Promise<unknown> {
  return jsonBody('DELETE', `/api/sessions/${segment(id)}`)
}

export function switchSessionModel(id: string, body: { model: string; provider: string }): Promise<unknown> {
  return jsonBody('POST', `/api/sessions/${segment(id)}/switch-model`, body)
}

export function switchSessionAgent(id: string, body: { agent: string; message?: string }): Promise<unknown> {
  return jsonBody('POST', `/api/sessions/${segment(id)}/switch-agent`, body)
}

export function listGitPlatforms(): Promise<GitPlatform[]> {
  return request<GitPlatform[]>('/api/git-platforms')
}

export function createGitPlatform(input: GitPlatformInput): Promise<GitPlatform> {
  return jsonBody('POST', '/api/git-platforms', input)
}

export function updateGitPlatform(id: string, input: GitPlatformInput): Promise<GitPlatform> {
  return jsonBody('PUT', `/api/git-platforms/${segment(id)}`, input)
}

export function deleteGitPlatform(id: string): Promise<unknown> {
  return jsonBody('DELETE', `/api/git-platforms/${segment(id)}`)
}

export function startGitOAuth(input: GitOAuthStartInput): Promise<GitOAuthStart> {
  return jsonBody('POST', '/api/git-platforms/oauth/start', input)
}

export function listProviders(): Promise<Provider[]> {
  return request<Provider[]>('/api/providers')
}

export function saveProvider(provider: Omit<Provider, 'has_credential' | 'credential_hint'> & { credential?: string }, previous?: string): Promise<Provider> {
  return previous
    ? jsonBody('PUT', `/api/providers/${segment(previous)}`, provider)
    : jsonBody('POST', '/api/providers', provider)
}

export function deleteProvider(name: string): Promise<unknown> {
  return jsonBody('DELETE', `/api/providers/${segment(name)}`)
}

export function listSkills(): Promise<Skill[]> {
  return request<Skill[]>('/api/skills')
}

export function saveSkill(skill: Skill, previous?: string): Promise<Skill> {
  return previous
    ? jsonBody('PUT', `/api/skills/${segment(previous)}`, skill)
    : jsonBody('POST', '/api/skills', skill)
}

export function deleteSkill(name: string): Promise<unknown> {
  return jsonBody('DELETE', `/api/skills/${segment(name)}`)
}

export function listPreferences(): Promise<Preference[]> {
  return request<Preference[]>('/api/preferences')
}

export function savePreference(preference: { tag: string; text: string }, id?: number): Promise<Preference> {
  return id ? jsonBody('PUT', `/api/preferences/${id}`, preference) : jsonBody('POST', '/api/preferences', preference)
}

export function deletePreference(id: number): Promise<unknown> {
  return jsonBody('DELETE', `/api/preferences/${id}`)
}

export function listApprovalRules(): Promise<ApprovalRule[]> {
  return request<ApprovalRule[]>('/api/approval-rules')
}

export function createEnvironment(name: string, purpose: string, admission = '一次性令牌'): Promise<Environment> {
  return jsonBody('POST', apiPaths.environments, { name, purpose, admission })
}

export function deleteEnvironment(name: string): Promise<unknown> {
  return jsonBody('DELETE', `${apiPaths.environments}/${segment(name)}`)
}

export type ResourceInput = Omit<Resource, 'id' | 'fd_sensitive' | 'fd_session_grants' | 'fd_credential_hint'> & {
  fd_credential_ref: string
}

export function addResource(resource: ResourceInput): Promise<Resource> {
  return jsonBody('POST', '/api/resources', resource)
}

export function updateResource(id: number, resource: ResourceInput): Promise<Resource> {
  return jsonBody('PUT', `/api/resources/${id}`, resource)
}

export function setAvailableResources(environment: string, resourceIds: number[]): Promise<AvailableResource[]> {
  return jsonBody('PUT', `${apiPaths.environments}/${segment(environment)}/available-resources`, { resource_ids: resourceIds })
}

export function grantSessionResource(sessionId: string, resourceId: number): Promise<Resource> {
  return jsonBody('POST', `/api/sessions/${segment(sessionId)}/resources/${resourceId}/grant`)
}

export function removeResource(id: number): Promise<unknown> {
  return jsonBody('DELETE', `/api/resources/${id}`)
}

export function updateSettings(defaultEnvironment: string): Promise<HubSettings> {
  return request<HubSettings>(apiPaths.settings, {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ default_environment: defaultEnvironment }),
  })
}

export function createToken(environment: string): Promise<AdmissionToken> {
  return jsonBody('POST', apiPaths.nodeTokens, { environment })
}

export function revokeToken(id: number): Promise<unknown> {
  return jsonBody('POST', `${apiPaths.nodeTokens}/revoke`, { id })
}

export function requestRegistryScan(): Promise<unknown> {
  return jsonBody('POST', `${apiPaths.registry}/scan`)
}

export type NodeActivityItem = {
  id: number
  kind: string
  status: string
  result: string
  created_at: number
  updated_at: number
}
export type NodeActivity = {
  node: string
  items: NodeActivityItem[]
}
export function getNodeActivity(node: string): Promise<NodeActivity> {
  return request<NodeActivity>(`/api/nodes/${segment(node)}/activity`)
}
export function getNodeLogs(name: string, offset = 0, limit = 200): Promise<NodeLogs> {
  const query = new URLSearchParams({ offset: String(offset), limit: String(limit) })
  return request<NodeLogs>(`/api/nodes/${encodeURIComponent(name)}/logs?${query.toString()}`)
}

export function refreshRegistry(): Promise<{ ok: boolean; count: number }> {
  return jsonBody('POST', `${apiPaths.registry}/refresh`)
}

export function addRegistryBin(bin: string): Promise<unknown> {
  return jsonBody('POST', `${apiPaths.registry}/bin`, { bin })
}

export function readAllNotifications(): Promise<unknown> {
  return jsonBody('POST', '/api/notifications/read-all')
}

export type WorkbenchOpenRequest = {
  environment: string
  resource_id: number
  node?: string
  session_id?: string
}
export type WorkbenchOpenResponse = { channel_id: string; kind: string; node: string }
export type SqlQueryResult = {
  columns: string[]
  rows: unknown[][]
  affected_rows?: number
  truncated?: boolean
}
export type WorkbenchObject = {
  key: string
  name?: string
  size: number
  modified_at?: number | string | null
  is_dir: boolean
}
export type WorkbenchObjectList = { objects: WorkbenchObject[]; truncated?: boolean; next_token?: string }
export type WorkbenchRedisKeyList = { keys: string[]; truncated?: boolean }
export type WorkbenchRedisValue = { key: string; kind: string; value: unknown }

export function openWorkbenchChannel(body: WorkbenchOpenRequest): Promise<WorkbenchOpenResponse> {
  return jsonBody('POST', '/api/workbench/open', body)
}

export function workbenchSqlQuery(channelId: string, sql: string): Promise<SqlQueryResult> {
  return jsonBody('POST', '/api/workbench/sql/query', { channel_id: channelId, sql })
}

export function workbenchS3Objects(channelId: string, prefix = '', token = ''): Promise<WorkbenchObjectList> {
  const query = new URLSearchParams({ channel_id: channelId, prefix })
  if (token) query.set('token', token)
  return request<WorkbenchObjectList>(`/api/workbench/s3/objects?${query.toString()}`)
}

export function workbenchS3DownloadUrl(channelId: string, key: string): string {
  const query = new URLSearchParams({ channel_id: channelId, key })
  return `/api/workbench/s3/download?${query.toString()}`
}

export function workbenchSftpList(channelId: string, path: string): Promise<WorkbenchObjectList> {
  return jsonBody('POST', '/api/workbench/sftp/list', { channel_id: channelId, path })
}

export function workbenchSftpDownload(channelId: string, path: string): Promise<{ data: string }> {
  return jsonBody('POST', '/api/workbench/sftp/download', { channel_id: channelId, path })
}

export function workbenchSftpUpload(channelId: string, path: string, data: string): Promise<unknown> {
  return jsonBody('POST', '/api/workbench/sftp/upload', { channel_id: channelId, path, data })
}

export function workbenchRedisKeys(channelId: string, pattern: string): Promise<WorkbenchRedisKeyList> {
  return jsonBody('POST', '/api/workbench/redis/keys', { channel_id: channelId, pattern })
}

export function workbenchRedisGet(channelId: string, key: string): Promise<WorkbenchRedisValue> {
  return jsonBody('POST', '/api/workbench/redis/get', { channel_id: channelId, key })
}

export function closeWorkbenchChannel(channelId: string): Promise<unknown> {
  return jsonBody('POST', '/api/workbench/close', { channel_id: channelId })
}

export function workbenchSshWsUrl(channelId: string): string {
  const protocol = window.location.protocol === 'https:' ? 'wss:' : 'ws:'
  return `${protocol}//${window.location.host}/api/workbench/ssh/ws?channel_id=${segment(channelId)}`
}
