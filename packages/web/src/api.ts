import {
  AGENT_STATE_MISSING,
  AGENT_STATE_READY,
  AGENT_STATE_UNAVAILABLE,
  AGENT_STATE_UNKNOWN,
  type AgentState,
} from './agent-state'
import {
  DEVICE_STATUS_OFFLINE,
  DEVICE_STATUS_ONLINE,
  type DeviceView,
} from './device-status'

interface DevicePayload {
  node_id: string
  fingerprint: string
  display_name: string
  status: string
  node_version?: string | null
  update_phase?: string | null
  last_heartbeat: number | null
  created_at: number
}

interface AgentPayload {
  scan_id: string
  node_id: string
  agent_id: string
  state: string
  capabilities_json: string
  note: string | null
  detected_bin: string | null
  is_custom: boolean
  scanned_at: number
}

/** Stage 1 project row from `GET /api/projects`. */
export interface ProjectView {
  project_id: string
  name: string
  shape: string
  status: string
  created_at: number
  archived_at: number | null
}

/** Stage 1 task row; both `done_when` tracks are present on the wire. */
export interface TaskView {
  task_id: string
  project_id: string
  title: string
  prompt: string
  done_when_criteria: string | null
  done_when_description: string
  allowed_node_ids_json: string
  allowed_agent_ids_json: string
  needs_human_acceptance: boolean
  state: string
  failure_reason: string | null
  created_at: number
  updated_at: number
}

/** Stage 1 execution row from `GET /api/tasks/{id}/executions`. */
export interface ExecutionView {
  execution_id: string
  task_id: string
  project_id: string
  node_id: string
  agent_id: string
  state: string
  reason: string | null
  output_json: string | null
  created_at: number
  started_at: number | null
  finished_at: number | null
}

export interface BindingView {
  binding_id: string
  project_id: string
  node_id: string
  root_path: string
  created_at: number
}

/** Request body for `POST /api/projects`; shape is one of the protocol shapes. */
export interface CreateProjectRequest {
  name: string
  shape: string
}

/** Request body for `POST /api/projects/{id}/tasks`. */
export interface CreateTaskRequest {
  title: string
  prompt: string
  done_when_criteria?: string
  done_when_description: string
  allowed_node_ids?: string[]
  allowed_agent_ids?: string[]
}

/** Agent row projection shared by the transport layer and the panel view. */
export interface AgentView {
  scan_id: string
  node_id: string
  agent_id: string
  state: AgentState
  capabilities: string[]
  note: string | null
  detected_bin: string | null
  is_custom: boolean
  scanned_at: string
}

/** Distinguishes Hub answers the UI turns into user-facing wording. */
export const HTTP_UNAUTHORIZED = 401

/** Capability-only endpoints reject unsupported agents with a plain 400. */
export const HTTP_BAD_REQUEST = 400

export const HTTP_NOT_FOUND = 404

/** Status constants stay named so callers never compare against a magic number. */
export const HTTP_CONFLICT = 409

/** A node-reported session error comes back as a 500 with a readable body. */
export const HTTP_INTERNAL_SERVER_ERROR = 500

export const INITIALIZATION_MESSAGE = '无法确认 Hub 是否已完成首次设置，请检查 Hub 服务是否可达'

/** Persistent plaintext-access warning when the Hub binds a non-loopback address. */
export const EXTERNAL_ACCESS_WARNING
  = '当前通过非回环地址访问且 Hub 未启用内置 TLS，请确认已由 HTTPS 反向代理保护'

/** Why a configured Hub shows the login form instead of first-run setup. */
export const LOGIN_HINT = '该 Hub 已设置密码，请用密码登录'

/** `/api/devices` 401: the session expired, so the UI must return to login. */
export const SESSION_EXPIRED_MESSAGE = '未登录或会话已过期'

/** A session id that the Hub no longer knows about. */
export const SESSION_NOT_FOUND_MESSAGE = '未找到该会话'

/** `/api/agents/rescan` 409: the node is not eligible to scan right now. */
export const RESCAN_CONFLICT_MESSAGE = '该节点当前不能重扫，请确认设备在线后重试'

export const RESCAN_NOT_FOUND_MESSAGE = '未找到该节点，请刷新设备列表后重试'

/** 4xx reason surfaced when the selected agent cannot list its sessions. */
export const AGENT_SESSIONS_UNSUPPORTED_MESSAGE = '该 agent 不支持列出会话，请确认它具备 session/list 能力'

/** 4xx reason surfaced when the selected agent cannot resume an imported session. */
export const SESSION_IMPORT_UNSUPPORTED_MESSAGE = '该 agent 不支持导入会话，请确认它具备 session/list 与 session/resume 能力'

/** Where the setup token comes from; Hub prints it once on `stderr`. */
export const SETUP_TOKEN_HINT = '首次使用请输入 Hub 启动时打印的 setup token（Hub 控制台 stderr 的 “hub: initial setup token” 一行；该 token 只在首次创建时生成，重启不会更换）'

/** Second first-run hint: the same token is available from a 0600 file. */
export const SETUP_TOKEN_FILE_HINT = '首设令牌写在服务端数据目录的 setup-token.txt（权限 0600）；设置密码成功后该文件立即删除。'

export function formatDeviceTime(millis: number | null): string {
  if (millis === null) {
    return '—'
  }
  return new Date(millis).toISOString()
}

async function postSession(
  path: '/api/login' | '/api/setup',
  body: object,
  statusMessage: (status: number) => string,
): Promise<void> {
  const response = await fetch(path, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  })
  if (!response.ok) {
    throw new Error(statusMessage(response.status))
  }
}

export async function login(password: string): Promise<void> {
  await postSession(
    '/api/login',
    { password },
    (status) => (status === HTTP_UNAUTHORIZED ? '密码错误' : `登录失败：HTTP ${status}`),
  )
}

export async function setup(token: string, password: string): Promise<void> {
  await postSession(
    '/api/setup',
    { token, password },
    (status) => (status === HTTP_UNAUTHORIZED ? 'setup token 不正确' : `设置失败：HTTP ${status}`),
  )
}

/**
 * Header the Hub adds to the `401` from `GET /api/me` when a password is
 * already configured (`crates/hub/src/http.rs` `INITIALIZED_HEADER`). Absent
 * means a fresh database, so the two 401 causes stay distinguishable.
 */
export const INITIALIZED_HEADER = 'x-foundry-initialized'

/**
 * Session states `GET /api/me` can express: an existing session, a configured
 * Hub without one, and a Hub that has never been set up.
 */
export interface SessionState {
  kind: 'authenticated' | 'unauthenticated' | 'uninitialized'
  external_access: boolean
}

/** Join-token row returned by `GET /api/tokens` (never includes plaintext). */
export interface TokenView {
  token_id: string
  created_at: number
  used_at: number | null
}

export async function probeInitialized(): Promise<SessionState> {
  let response: Response
  try {
    response = await fetch('/api/me', { credentials: 'same-origin' })
  } catch {
    // A network-level rejection (normally TypeError: Failed to fetch) carries
    // no state information; report the same readable initialization guidance.
    throw new Error(INITIALIZATION_MESSAGE)
  }
  let externalAccess = false
  try {
    const body: unknown = await response.json()
    if (typeof body === 'object' && body !== null && 'external_access' in body) {
      externalAccess = (body as { external_access?: unknown }).external_access === true
    }
  } catch {
    // A malformed body carries no trustworthy access-mode flag. Fail safe and
    // surface the external-access warning instead of claiming local access.
    externalAccess = true
  }
  if (response.ok) {
    return { kind: 'authenticated', external_access: externalAccess }
  }
  if (response.status === HTTP_UNAUTHORIZED) {
    return {
      kind: response.headers.get(INITIALIZED_HEADER) === '1' ? 'unauthenticated' : 'uninitialized',
      external_access: externalAccess,
    }
  }
  throw new Error(INITIALIZATION_MESSAGE)
}

export async function fetchDevices(): Promise<DeviceView[]> {
  const response = await fetch('/api/devices', { credentials: 'same-origin' })
  ensureAuthedResponse(response)
  const payload: { devices: DevicePayload[] } = await response.json()
  return payload.devices.map((device) => ({
    node_id: device.node_id,
    fingerprint: device.fingerprint,
    display_name: device.display_name,
    status: device.status === DEVICE_STATUS_ONLINE ? DEVICE_STATUS_ONLINE : DEVICE_STATUS_OFFLINE,
    node_version: device.node_version ?? undefined,
    update_phase: device.update_phase ?? undefined,
    last_heartbeat: formatDeviceTime(device.last_heartbeat),
    created_at: formatDeviceTime(device.created_at),
  }))
}

function normalizeAgentState(value: string): AgentState {
  switch (value) {
    case AGENT_STATE_MISSING:
      return AGENT_STATE_MISSING
    case AGENT_STATE_UNAVAILABLE:
      return AGENT_STATE_UNAVAILABLE
    case AGENT_STATE_READY:
      return AGENT_STATE_READY
    default:
      return AGENT_STATE_UNKNOWN
  }
}

function parseCapabilities(capabilitiesJson: string): string[] {
  let parsed: unknown
  try {
    parsed = JSON.parse(capabilitiesJson)
  } catch {
    return []
  }
  if (!Array.isArray(parsed)) {
    return []
  }
  return parsed.filter((item): item is string => typeof item === 'string')
}

function normalizeAgent(agent: AgentPayload): AgentView {
  return {
    scan_id: agent.scan_id,
    node_id: agent.node_id,
    agent_id: agent.agent_id,
    state: normalizeAgentState(agent.state),
    capabilities: parseCapabilities(agent.capabilities_json),
    note: agent.note,
    detected_bin: agent.detected_bin,
    is_custom: agent.is_custom,
    scanned_at: formatDeviceTime(agent.scanned_at),
  }
}

export async function fetchAgents(): Promise<AgentView[]> {
  const response = await fetch('/api/agents', { credentials: 'same-origin' })
  ensureAuthedResponse(response)
  const payload: { agents: AgentPayload[] } = await response.json()
  return payload.agents.map(normalizeAgent)
}

/** Rename a device's display label. Identity, fingerprint and heartbeat stay untouched. */
export async function renameDevice(nodeId: string, displayName: string): Promise<void> {
  const response = await fetch(`/api/devices/${encodeURIComponent(nodeId)}/name`, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ display_name: displayName }),
  })
  ensureAuthedResponse(response, {
    notFoundMessage: '未找到该设备',
    failure: (status) => `改名失败：HTTP ${status}`,
  })
}

export async function rescanAgents(nodeId: string, bin?: string): Promise<void> {
  const body = bin === undefined ? { node_id: nodeId } : { node_id: nodeId, bin }
  const response = await fetch('/api/agents/rescan', {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  })
  ensureAuthedResponse(response, {
    notFoundMessage: RESCAN_NOT_FOUND_MESSAGE,
    failure: (status) => (status === HTTP_CONFLICT ? RESCAN_CONFLICT_MESSAGE : `重扫失败：HTTP ${status}`),
  })
}

export async function logout(): Promise<void> {
  const response = await fetch('/api/logout', {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
  })
  if (!response.ok) {
    throw new Error(`退出登录失败：HTTP ${response.status}`)
  }
}

/**
 * `http.rs` currently deserializes `PasswordRequest { current_password,
 * new_password }`, so both fields are sent alongside the session cookie.
 */
export async function changePassword(currentPassword: string, newPassword: string): Promise<void> {
  const response = await fetch('/api/password', {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ current_password: currentPassword, new_password: newPassword }),
  })
  if (!response.ok) {
    throw new Error(`修改密码失败：HTTP ${response.status}`)
  }
}

/**
 * Shared status guard for authed endpoints. This is the only place that decides
 * what a 401 means, so a new endpoint cannot forget the session-expired path
 * (AGENTS.md: no second source for one rule).
 *
 * `failure` maps any remaining non-2xx status to the readable message the caller
 * wants; without it the message is a bare `HTTP <status>`.
 */
function ensureAuthedResponse(
  response: Response,
  options: { notFoundMessage?: string, failure?: (status: number) => string } = {},
): void {
  if (response.status === HTTP_UNAUTHORIZED) {
    throw new Error(SESSION_EXPIRED_MESSAGE)
  }
  if (options.notFoundMessage !== undefined && response.status === HTTP_NOT_FOUND) {
    throw new Error(options.notFoundMessage)
  }
  if (!response.ok) {
    throw new Error(options.failure === undefined ? `HTTP ${response.status}` : options.failure(response.status))
  }
}

/** Surface the Hub's `{"error":"..."}` body instead of a bare status. */
async function readableHubError(response: Response, fallback: string): Promise<string> {
  try {
    const body = await response.json() as { error?: string }
    return body.error || fallback
  } catch {
    return fallback
  }
}

/** Session endpoints read the node's real error; other failures keep the status mapping. */
async function ensureSessionResponse(
  response: Response,
  options: { notFoundMessage: string, unsupportedMessage: string },
): Promise<void> {
  try {
    ensureAuthedResponse(response, {
      notFoundMessage: options.notFoundMessage,
      failure: (status) => status === HTTP_BAD_REQUEST ? options.unsupportedMessage : `HTTP ${status}`,
    })
  } catch (error) {
    if (response.status !== HTTP_INTERNAL_SERVER_ERROR) throw error
    throw new Error(await readableHubError(response, `HTTP ${response.status}`))
  }
}

export async function fetchTokens(): Promise<TokenView[]> {
  const response = await fetch('/api/tokens', { credentials: 'same-origin' })
  ensureAuthedResponse(response)
  const payload: { tokens: TokenView[] } = await response.json()
  return payload.tokens
}

/** Plaintext token is returned only here; the list endpoint never sees it. */
export async function createToken(): Promise<{ token_id: string, token: string }> {
  const response = await fetch('/api/tokens', {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
  })
  ensureAuthedResponse(response)
  const payload: { token_id: string, token: string } = await response.json()
  return { token_id: payload.token_id, token: payload.token }
}

export async function revokeToken(tokenId: string): Promise<void> {
  const response = await fetch(`/api/tokens/${encodeURIComponent(tokenId)}`, {
    method: 'DELETE',
    credentials: 'same-origin',
  })
  ensureAuthedResponse(response, { notFoundMessage: '未找到该令牌' })
}

/** ACP tool-call states; the card only ever moves forward through them. */
export const TOOL_CALL_PENDING = 'pending'
export const TOOL_CALL_IN_PROGRESS = 'in_progress'
export const TOOL_CALL_COMPLETED = 'completed'
export const TOOL_CALL_FAILED = 'failed'

export type ToolCallState
  = typeof TOOL_CALL_PENDING
    | typeof TOOL_CALL_IN_PROGRESS
    | typeof TOOL_CALL_COMPLETED
    | typeof TOOL_CALL_FAILED

/**
 * One aggregated tool call. Field names mirror ACP; the `fd_` prefix marks the
 * two timestamps we add because ACP has no duration field and the page must not
 * time the call itself (see docs/architecture/stage0-frontend.md §1.2).
 */
export interface ToolCallView {
  tool_call_id: string
  title: string
  input: string
  output: string | null
  state: ToolCallState
  fd_started_at: number | null
  fd_finished_at: number | null
}

/** Text block of a conversation event; ACP kinds we do not render keep their tag. */
export interface ConversationEvent {
  seq: number
  kind: string
  text: string
  tool_call: ToolCallView | null
  node_id?: string
  fd_started_at?: number | null
  fd_finished_at?: number | null
  payload_json?: string | null
}

/** Wire shape of one event; `text` is nullable on the wire but never in the view. */
interface SessionEventPayload {
  seq: number
  kind: string
  text: string | null
  tool_call: ToolCallView | null
  node_id?: string
  fd_started_at?: number | null
  fd_finished_at?: number | null
  payload_json?: string | null
}

/** Session row projection shared by the transport layer and the workspace view. */
export interface SessionView {
  session_id: string
  node_id: string
  agent_id: string
  created_at: number
  updated_at: number
}

/** One ACP `session/list` row, projected without reading agent-private state. */
export interface AgentSessionView {
  session_id: string
  cwd: string
}

/** Body of `POST /api/sessions/import`; `cwd` is copied from the ACP row when present. */
export interface ImportSessionRequest {
  node_id: string
  agent_id: string
  agent_session_id: string
  cwd?: string
}

/**
 * Session list. A 404 still resolves to an empty list for an older Hub build,
 * while every other answer goes through the shared auth/status guard.
 */
export async function fetchSessions(): Promise<SessionView[]> {
  const response = await fetch('/api/sessions', { credentials: 'same-origin' })
  if (response.status === HTTP_NOT_FOUND) {
    return []
  }
  ensureAuthedResponse(response)
  const payload: { sessions: SessionView[] } = await response.json()
  return payload.sessions
}

/**
 * History for one session. `after` is the last `seq` already rendered, so a
 * reconnect refills the gap instead of replaying everything.
 */
export async function fetchSessionEvents(sessionId: string, after = 0): Promise<ConversationEvent[]> {
  const response = await fetch(
    `/api/sessions/${encodeURIComponent(sessionId)}/events?after=${after}`,
    { credentials: 'same-origin' },
  )
  ensureAuthedResponse(response, { notFoundMessage: SESSION_NOT_FOUND_MESSAGE })
  const payload: { events: SessionEventPayload[] } = await response.json()
  return payload.events.map((event) => {
    const view: ConversationEvent = {
      seq: event.seq,
      kind: event.kind,
      // An unknown event kind keeps its raw text instead of being dropped.
      text: event.text ?? '',
      // `undefined` would make "no tool call" indistinguishable from "field
      // absent" for every consumer of ConversationEvent.
      tool_call: event.tool_call ?? null,
    }
    // Older Hubs omit the trace projection; keep those fields absent so the
    // caller can render `—` instead of inventing a value.
    if (event.node_id !== undefined) {
      view.node_id = event.node_id
    }
    if (event.fd_started_at !== undefined) {
      view.fd_started_at = event.fd_started_at
    }
    if (event.fd_finished_at !== undefined) {
      view.fd_finished_at = event.fd_finished_at
    }
    if (event.payload_json !== undefined) {
      view.payload_json = event.payload_json
    }
    return view
  })
}

/** `session/list` rows for one agent; capability failures stay readable. */
export async function fetchAgentSessions(nodeId: string, agentId: string): Promise<AgentSessionView[]> {
  const response = await fetch(
    `/api/agents/${encodeURIComponent(nodeId)}/${encodeURIComponent(agentId)}/sessions`,
    { credentials: 'same-origin' },
  )
  await ensureSessionResponse(response, {
    notFoundMessage: '未找到该 agent',
    unsupportedMessage: AGENT_SESSIONS_UNSUPPORTED_MESSAGE,
  })
  const payload: { sessions: AgentSessionView[] } = await response.json()
  return payload.sessions
}

/** Resume an ACP session through the Hub; the agent database is never read here. */
export async function importSession(request: ImportSessionRequest): Promise<SessionView> {
  const response = await fetch('/api/sessions/import', {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(request),
  })
  await ensureSessionResponse(response, {
    notFoundMessage: '未找到该 agent',
    unsupportedMessage: SESSION_IMPORT_UNSUPPORTED_MESSAGE,
  })
  return (await response.json()) as SessionView
}

/** Create a Hub-owned session and let the node start the ACP session. */
export async function createSession(agentId: string, nodeId: string, cwd: string): Promise<{ session_id: string, accepted: boolean }> {
  const response = await fetch('/api/sessions', {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ agent_id: agentId, node_id: nodeId, cwd }),
  })
  ensureAuthedResponse(response, { notFoundMessage: '未找到该 agent' })
  const payload: { session_id: string, accepted: boolean } = await response.json()
  return { session_id: payload.session_id, accepted: payload.accepted }
}

/** Queue one prompt for an existing session. */
export async function sendPrompt(sessionId: string, text: string): Promise<void> {
  const response = await fetch(`/api/sessions/${encodeURIComponent(sessionId)}/prompt`, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ text }),
  })
  ensureAuthedResponse(response, { notFoundMessage: SESSION_NOT_FOUND_MESSAGE })
}

/** Ask the node to cancel the current turn; the session itself stays open. */
export async function cancelSession(sessionId: string): Promise<void> {
  const response = await fetch(`/api/sessions/${encodeURIComponent(sessionId)}/cancel`, {
    method: 'POST',
    credentials: 'same-origin',
  })
  ensureAuthedResponse(response, { notFoundMessage: SESSION_NOT_FOUND_MESSAGE })
}

/**
 * Stage 1 reads and writes. Every failure carries the Hub's `error` body when
 * present, so a 409 reason reaches the page verbatim instead of `HTTP 409`.
 */
async function readStage1Response<T>(response: Response, notFoundMessage: string): Promise<T> {
  if (response.status === HTTP_UNAUTHORIZED) {
    throw new Error(SESSION_EXPIRED_MESSAGE)
  }
  if (!response.ok) {
    throw new Error(await readableHubError(response, response.status === HTTP_NOT_FOUND ? notFoundMessage : `HTTP ${response.status}`))
  }
  return (await response.json()) as T
}

async function writeStage1Response<T>(response: Response): Promise<T> {
  if (response.status === HTTP_UNAUTHORIZED) {
    throw new Error(SESSION_EXPIRED_MESSAGE)
  }
  if (!response.ok) {
    throw new Error(await readableHubError(response, `HTTP ${response.status}`))
  }
  return (await response.json()) as T
}

export interface HomeCardView {
  session_id: string
  title: string
  project_id: string | null
  project_name: string | null
  last_action: string
  wait_seconds: number | null
  failure_reason: string | null
}

export interface HomeRecentView {
  session_id: string
  label: string
  last_action: string
  updated_at: number
}

/** One aggregated read for the home page; the server owns the state filter. */
export interface HomeView {
  pending: HomeCardView[]
  running: HomeCardView[]
  review: HomeCardView[]
  recent: HomeRecentView[]
}

export async function fetchProjects(): Promise<ProjectView[]> {
  const response = await fetch('/api/projects', { credentials: 'same-origin' })
  const payload = await readStage1Response<{ projects: ProjectView[] }>(response, '未找到项目')
  return payload.projects
}

export async function fetchHome(): Promise<HomeView> {
  const response = await fetch('/api/home', { credentials: 'same-origin' })
  return readStage1Response<HomeView>(response, '未找到首页数据')
}

export async function fetchBindings(projectId: string): Promise<BindingView[]> {
  const response = await fetch(`/api/projects/${encodeURIComponent(projectId)}/bindings`, {
    credentials: 'same-origin',
  })
  const payload = await readStage1Response<{ bindings: BindingView[] }>(response, '未找到该项目')
  return payload.bindings
}

export async function createProject(request: CreateProjectRequest): Promise<ProjectView> {
  const response = await fetch('/api/projects', {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(request),
  })
  return writeStage1Response<ProjectView>(response)
}

export async function fetchTasks(projectId: string): Promise<TaskView[]> {
  const response = await fetch(`/api/projects/${encodeURIComponent(projectId)}/tasks`, {
    credentials: 'same-origin',
  })
  const payload = await readStage1Response<{ tasks: TaskView[] }>(response, '未找到该项目')
  return payload.tasks
}

export async function createTask(projectId: string, request: CreateTaskRequest): Promise<TaskView> {
  const response = await fetch(`/api/projects/${encodeURIComponent(projectId)}/tasks`, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(request),
  })
  return writeStage1Response<TaskView>(response)
}

export async function assignTask(taskId: string): Promise<string> {
  const response = await fetch(`/api/tasks/${encodeURIComponent(taskId)}/assign`, {
    method: 'POST',
    credentials: 'same-origin',
  })
  const payload = await writeStage1Response<{ execution_id: string }>(response)
  return payload.execution_id
}

export async function retryTask(taskId: string): Promise<string> {
  const response = await fetch(`/api/tasks/${encodeURIComponent(taskId)}/retry`, {
    method: 'POST',
    credentials: 'same-origin',
  })
  const payload = await writeStage1Response<{ execution_id: string }>(response)
  return payload.execution_id
}

export async function fetchExecutions(taskId: string): Promise<ExecutionView[]> {
  const response = await fetch(`/api/tasks/${encodeURIComponent(taskId)}/executions`, {
    credentials: 'same-origin',
  })
  const payload = await readStage1Response<{ executions: ExecutionView[] }>(response, '未找到该任务')
  return payload.executions
}
