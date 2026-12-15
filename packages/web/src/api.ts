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
import { PROJECT_STATUS_ARCHIVED } from './stage1-state'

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
  has_code: boolean
  status: string
  created_at: number
  archived_at: number | null
}

/**
 * Single archive judgement: `status` is the one truth. Backend flips
 * `status` and `archived_at` together on archive/restore, but only `status`
 * decides archived-ness, so every caller goes through this helper.
 */
export function isProjectArchived(project: Pick<ProjectView, 'status'>): boolean {
  return project.status === PROJECT_STATUS_ARCHIVED
}

/**
 * Stage 1 task row; acceptance is one human-readable description.
 *
 * `allowed_node_ids_json` / `allowed_agent_ids_json` mirror the hub's
 * `TaskPayload` string fields verbatim (serialized JSON arrays, `"[]"` when
 * no allow-list was set) rather than being parsed here.
 */
export interface TaskView {
  task_id: string
  project_id: string
  title: string
  prompt: string
  done_when_description: string
  allowed_node_ids_json: string
  allowed_agent_ids_json: string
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

/** Request body for `POST /api/projects`; only the code-area switch is user-owned. */
export interface CreateProjectRequest {
  name: string
  has_code: boolean
}

/** Request body for `POST /api/projects/{id}/tasks`. */
export interface CreateTaskRequest {
  title: string
  prompt: string
  done_when_description: string
  /**
   * Device allow-list for dispatch. Omit entirely to keep the hub default
   * (empty list): scheduling then refuses the task with an explicit reason
   * instead of guessing a target. Only send a non-empty selection.
   */
  allowed_node_ids?: string[]
  /** Agent allow-list for dispatch; same omit-when-empty rule as nodes. */
  allowed_agent_ids?: string[]
}

/**
 * Task draft emitted by the project page (`components/ProjectPage.vue`) and
 * consumed by the shell (`App.vue` `createNewTask`). The draft is exactly the
 * create request — the shell only omits empty allow-lists before sending —
 * so it aliases `CreateTaskRequest` instead of restating its five fields.
 */
export type TaskDraft = CreateTaskRequest

/**
 * Request body for `PATCH /api/tasks/{id}` (pending tasks only).
 * An absent key leaves that list unchanged; an explicit empty array clears
 * it; a non-empty array replaces it.
 */
export interface UpdateTaskAllowListsRequest {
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

/** The 404 message `fetchProjectRepo` raises when no repo exists yet. */
export const REPO_NOT_CREATED_MESSAGE = '仓库尚未创建'

/** The 404 message `fetchTaskDiff` raises when a task has no branch yet. */
export const TASK_NO_BRANCH_MESSAGE = '任务没有代码分支'

/** A session id that the Hub no longer knows about. */
export const SESSION_NOT_FOUND_MESSAGE = '未找到该会话'

/**
 * Mirrors the Hub's `TASK_STATE_INVALID` (`crates/hub/src/http.rs`): the 409
 * body when a non-pending task is re-targeted. This is the one comparison
 * point the UI uses to turn that conflict into a direct hint.
 */
export const TASK_STATE_INVALID_MESSAGE = '非法任务状态迁移'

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

function parseCapabilities(capabilitiesJson: string, context = 'agent capabilities'): string[] {
  let parsed: unknown
  try {
    parsed = JSON.parse(capabilitiesJson)
  } catch {
    throw new Error(`解析 ${context} 失败：capabilities 不是合法 JSON`)
  }
  if (!Array.isArray(parsed)) {
    throw new Error(`解析 ${context} 失败：capabilities 不是数组`)
  }
  if (!parsed.every((item) => typeof item === 'string')) {
    throw new Error(`解析 ${context} 失败：capabilities 含非字符串条目`)
  }
  return parsed as string[]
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

/**
 * Create a Hub-owned session and let the node start the ACP session.
 * `profileId` maps to `NewSessionRequest.profile_id` (crates/hub http.rs);
 * omit it (or pass '') for a session without an environment profile.
 */
export async function createSession(agentId: string, nodeId: string, cwd: string, profileId?: string): Promise<{ session_id: string, accepted: boolean }> {
  const body: Record<string, string> = { agent_id: agentId, node_id: nodeId, cwd }
  if (profileId !== undefined && profileId !== '') {
    body.profile_id = profileId
  }
  const response = await fetch('/api/sessions', {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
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

/**
 * One home row, exactly as the Hub aggregates it (`GET /api/home`):
 * `project_id` is the stored project id (never null on the wire) and there is
 * no last-action/wait/failure derivation server-side yet — the home page
 * renders only fields the Hub actually sends.
 */
export interface HomeCardView {
  session_id: string
  project_id: string
  title: string
  prompt: string
  done_when_description: string
  needs_human_acceptance: boolean
  state: string
  updated_at: number
}

/** One aggregated read for the home page; the server owns the state filter. */
export interface HomeView {
  pending: HomeCardView[]
  running: HomeCardView[]
  review: HomeCardView[]
  recent: HomeCardView[]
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

/** Retarget a pending task's device/agent allow-lists; the hub 409s other states. */
export async function updateTaskAllowLists(
  taskId: string,
  request: UpdateTaskAllowListsRequest,
): Promise<TaskView> {
  const response = await fetch(`/api/tasks/${encodeURIComponent(taskId)}`, {
    method: 'PATCH',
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

/** Archive without deleting; the Hub returns the archived project projection. */
export async function archiveProject(projectId: string): Promise<ProjectView> {
  const response = await fetch(`/api/projects/${encodeURIComponent(projectId)}/archive`, {
    method: 'POST',
    credentials: 'same-origin',
  })
  return writeStage1Response<ProjectView>(response)
}

/** Restore an archived project; the Hub returns the active project projection. */
export async function restoreProject(projectId: string): Promise<ProjectView> {
  const response = await fetch(`/api/projects/${encodeURIComponent(projectId)}/restore`, {
    method: 'POST',
    credentials: 'same-origin',
  })
  return writeStage1Response<ProjectView>(response)
}

/** Closed set of resource collections; every kind owns its own Hub table. */
export const RESOURCE_KINDS = ['provider', 'mcp', 'skill', 'config'] as const
export type ResourceKind = (typeof RESOURCE_KINDS)[number]

/** Only a fingerprint is ever returned; plaintext secrets stay on the Hub. */
export interface CredentialView {
  fingerprint: string
}

export interface ProviderResourceView {
  provider_id: string
  name: string
  kind: string
  base_url: string
  default_model: string | null
  credential: CredentialView | null
}

export interface McpResourceView {
  mcp_id: string
  name: string
  transport: string
  command: string | null
  args_json: string | null
  url: string | null
  env_json: string | null
  credential: CredentialView | null
}

export interface SkillResourceView {
  skill_id: string
  name: string
  description: string
  files_json: string
  builtin: boolean
  credential: CredentialView | null
}

export interface ConfigResourceView {
  config_id: string
  agent_kind: string
  format: string
  body: string
  credential: CredentialView | null
}

/** The Hub's untagged resource projection; no client-side `shape` tag exists. */
export type ResourceView
  = | { kind: 'provider', view: ProviderResourceView }
    | { kind: 'mcp', view: McpResourceView }
    | { kind: 'skill', view: SkillResourceView }
    | { kind: 'config', view: ConfigResourceView }

/** Input carrying either an existing credential id or a one-time secret. */
export interface CredentialInput {
  credential_id?: string
  secret?: string
  credential_name?: string
  credential_kind?: string
  credential_username?: string
}

export interface ProviderResourceCreate extends CredentialInput {
  name: string
  kind: string
  base_url: string
  default_model?: string
}

export interface McpResourceCreate extends CredentialInput {
  name: string
  transport: string
  command?: string
  args_json?: unknown
  url?: string
  env_json?: unknown
}

export interface SkillResourceCreate extends CredentialInput {
  name: string
  description: string
  files_json: unknown
  builtin: boolean
}

export interface ConfigResourceCreate extends CredentialInput {
  agent_kind: string
  format: string
  body: string
}

export type ResourceCreate
  = | { kind: 'provider', request: ProviderResourceCreate }
    | { kind: 'mcp', request: McpResourceCreate }
    | { kind: 'skill', request: SkillResourceCreate }
    | { kind: 'config', request: ConfigResourceCreate }

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function optionalString(value: unknown): string | undefined {
  return typeof value === 'string' ? value : undefined
}

function nullableString(value: unknown): string | null {
  return optionalString(value) ?? null
}

function stringList(value: unknown, context = '环境档字段'): string[] {
  if (!Array.isArray(value)) {
    throw new Error(`解析${context}失败：不是数组`)
  }
  if (!value.every((item) => typeof item === 'string')) {
    throw new Error(`解析${context}失败：含非字符串条目`)
  }
  return value as string[]
}

/** Fail-loud list parse: a malformed row aborts the whole list instead of vanishing. */
function parseList<T>(rows: unknown[], parse: (row: unknown) => T | null, label: string): T[] {
  const out: T[] = []
  for (const row of rows) {
    const parsed = parse(row)
    if (parsed === null) {
      throw new Error(`读取${label}失败：响应含无法识别的条目`)
    }
    out.push(parsed)
  }
  return out
}

function credentialFrom(value: unknown): CredentialView | null {
  if (!isRecord(value)) {
    return null
  }
  const fingerprint = optionalString(value.fingerprint)
  return fingerprint === undefined ? null : { fingerprint }
}

/** The untagged wire row is tagged here so no UI code guesses by field names. */
function parseResource(kind: ResourceKind, value: unknown): ResourceView | null {
  if (!isRecord(value)) {
    return null
  }
  if (kind === 'provider' && typeof value.provider_id === 'string') {
    return {
      kind,
      view: {
        provider_id: value.provider_id,
        name: optionalString(value.name) ?? '',
        kind: optionalString(value.kind) ?? '',
        base_url: optionalString(value.base_url) ?? '',
        default_model: nullableString(value.default_model),
        credential: credentialFrom(value.credential),
      },
    }
  }
  if (kind === 'mcp' && typeof value.mcp_id === 'string') {
    return {
      kind,
      view: {
        mcp_id: value.mcp_id,
        name: optionalString(value.name) ?? '',
        transport: optionalString(value.transport) ?? '',
        command: nullableString(value.command),
        args_json: nullableString(value.args_json),
        url: nullableString(value.url),
        env_json: nullableString(value.env_json),
        credential: credentialFrom(value.credential),
      },
    }
  }
  if (kind === 'skill' && typeof value.skill_id === 'string') {
    return {
      kind,
      view: {
        skill_id: value.skill_id,
        name: optionalString(value.name) ?? '',
        description: optionalString(value.description) ?? '',
        files_json: optionalString(value.files_json) ?? '',
        builtin: value.builtin === true,
        credential: credentialFrom(value.credential),
      },
    }
  }
  if (kind === 'config' && typeof value.config_id === 'string') {
    return {
      kind,
      view: {
        config_id: value.config_id,
        agent_kind: optionalString(value.agent_kind) ?? '',
        format: optionalString(value.format) ?? '',
        body: optionalString(value.body) ?? '',
        credential: credentialFrom(value.credential),
      },
    }
  }
  return null
}

const RESOURCE_NOT_FOUND: Readonly<Record<ResourceKind, string>> = {
  provider: '未找到 provider 资源',
  mcp: '未找到 MCP 资源',
  skill: '未找到 skill 资源',
  config: '未找到配置资源',
}

function requireList<T>(value: unknown, message: string): T[] {
  if (!Array.isArray(value)) {
    throw new Error(message)
  }
  return value as T[]
}

export async function fetchResources(kind: ResourceKind): Promise<ResourceView[]> {
  const response = await fetch(`/api/resources/${kind}`, { credentials: 'same-origin' })
  const payload = await readStage1Response<{ resources: unknown }>(response, RESOURCE_NOT_FOUND[kind])
  const rows = requireList<unknown>(payload.resources, `读取${kind}资源失败：响应缺少资源列表`)
  return parseList(rows, (row) => parseResource(kind, row), `${kind}资源`)
}

export async function createResource(request: ResourceCreate): Promise<ResourceView> {
  const response = await fetch(`/api/resources/${request.kind}`, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(request.request),
  })
  const payload = await writeStage1Response<unknown>(response)
  const view = parseResource(request.kind, payload)
  if (view === null) {
    throw new Error(`创建${request.kind}资源后未返回可识别的资源数据`)
  }
  return view
}

/**
 * Update an existing resource (credential re-fill lives here: `secret` is
 * optional — blank keeps the stored credential). PUT contract assumed:
 * `PUT /api/resources/{kind}/{resource_id}` with the same body shape as POST
 * create, returning the updated resource projection; 401 → session expired,
 * 404 → the kind's not-found message. Backend route is owned by the Rust line.
 */
export async function updateResource(kind: ResourceKind, resourceId: string, request: CredentialInput & Record<string, unknown>): Promise<ResourceView> {
  const response = await fetch(`/api/resources/${kind}/${encodeURIComponent(resourceId)}`, {
    method: 'PUT',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(request),
  })
  if (response.status === HTTP_UNAUTHORIZED) {
    throw new Error(SESSION_EXPIRED_MESSAGE)
  }
  if (!response.ok) {
    throw new Error(await readableHubError(response, RESOURCE_NOT_FOUND[kind]))
  }
  const payload = (await response.json()) as unknown
  const view = parseResource(kind, payload)
  if (view === null) {
    throw new Error(`更新${kind}资源后未返回可识别的资源数据`)
  }
  return view
}

export async function deleteResource(kind: ResourceKind, resourceId: string): Promise<void> {
  const response = await fetch(`/api/resources/${kind}/${encodeURIComponent(resourceId)}`, {
    method: 'DELETE',
    credentials: 'same-origin',
  })
  await requireDeleteSuccess(response, RESOURCE_NOT_FOUND[kind])
}

/** One environment profile row; only fingerprint-bearing ids are stored. */
export interface ProfileView {
  profile_id: string
  project_id: string
  name: string
  agent_id: string
  provider_id: string | null
  config_id: string | null
  pre_actions_json: string | null
  mcp_ids: string[]
  skill_ids: string[]
  created_at: number
  updated_at: number
}

export interface ProfileRequest {
  name: string
  agent_id: string
  provider_id?: string
  config_id?: string
  pre_actions_json?: string
  mcp_ids?: string[]
  skill_ids?: string[]
}

function parseProfile(value: unknown): ProfileView | null {
  if (!isRecord(value) || typeof value.profile_id !== 'string') {
    return null
  }
  return {
    profile_id: value.profile_id,
    project_id: optionalString(value.project_id) ?? '',
    name: optionalString(value.name) ?? '',
    agent_id: optionalString(value.agent_id) ?? '',
    provider_id: nullableString(value.provider_id),
    config_id: nullableString(value.config_id),
    pre_actions_json: nullableString(value.pre_actions_json),
    mcp_ids: stringList(value.mcp_ids, '环境档 mcp_ids'),
    skill_ids: stringList(value.skill_ids, '环境档 skill_ids'),
    created_at: typeof value.created_at === 'number' ? value.created_at : 0,
    updated_at: typeof value.updated_at === 'number' ? value.updated_at : 0,
  }
}

function profilesPath(projectId: string, profileId?: string): string {
  const base = `/api/projects/${encodeURIComponent(projectId)}/profiles`
  return profileId === undefined ? base : `${base}/${encodeURIComponent(profileId)}`
}

export async function fetchProfiles(projectId: string): Promise<ProfileView[]> {
  const response = await fetch(profilesPath(projectId), { credentials: 'same-origin' })
  const payload = await readStage1Response<{ profiles: unknown[] }>(response, '未找到该项目')
  return parseList(payload.profiles, parseProfile, '环境档')
}

export async function createProfile(projectId: string, request: ProfileRequest): Promise<ProfileView> {
  const response = await fetch(profilesPath(projectId), {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(request),
  })
  const payload = await writeStage1Response<unknown>(response)
  const view = parseProfile(payload)
  if (view === null) {
    throw new Error('创建环境档后未返回可识别的环境档数据')
  }
  return view
}

export async function updateProfile(projectId: string, profileId: string, request: ProfileRequest): Promise<ProfileView> {
  const response = await fetch(profilesPath(projectId, profileId), {
    method: 'PUT',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(request),
  })
  const payload = await writeStage1Response<unknown>(response)
  const view = parseProfile(payload)
  if (view === null) {
    throw new Error('更新环境档后未返回可识别的环境档数据')
  }
  return view
}

/** Body of `POST /api/sessions/{id}/promote`: file a conversation as a task. */
export interface PromoteSessionRequest {
  done_when_criteria?: string[]
  done_when_description: string
  needs_human_acceptance?: boolean
  prompt?: string
}

/**
 * Turn a conversation into a pending task in its stored project. The Hub
 * guards on session/project state; 400 carries `TASK_DONE_WHEN_REQUIRED`,
 * 404 the session-not-found message, 409 when no project is filed yet.
 */
export async function promoteSession(sessionId: string, request: PromoteSessionRequest): Promise<void> {
  const response = await fetch(`/api/sessions/${encodeURIComponent(sessionId)}/promote`, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(request),
  })
  await writeStage1Response<unknown>(response).catch((cause: unknown) => {
    if (cause instanceof Error && cause.message === SESSION_EXPIRED_MESSAGE) {
      throw cause
    }
    throw cause
  })
}

/**
 * Return a pending/review task to the conversation area. Only pending/review
 * sessions may demote (409 otherwise); missing sessions surface 404 wording.
 */
export async function demoteSession(sessionId: string): Promise<void> {
  const response = await fetch(`/api/sessions/${encodeURIComponent(sessionId)}/demote`, {
    method: 'POST',
    credentials: 'same-origin',
  })
  await writeStage1Response<unknown>(response)
}

/** Node-persisted materialization facts carried inside an execution summary. */
export interface MaterializationInfo {
  state: string | null
  message: string | null
}

const MATERIALIZATION_STATES: ReadonlySet<string> = new Set(['已生效', '已放置（未验证）', '不支持'])

/**
 * Parse `fd_materialization_state`/`fd_materialization_message` out of an
 * execution `output_json` summary. Unknown states are surfaced verbatim so
 * the UI can flag them instead of silently pretending nothing happened.
 */
export function parseMaterialization(outputJson: string | null): MaterializationInfo {
  if (outputJson === null || outputJson === '') {
    return { state: null, message: null }
  }
  let parsed: unknown
  try {
    parsed = JSON.parse(outputJson) as unknown
  } catch {
    return { state: null, message: null }
  }
  if (!isRecord(parsed)) {
    return { state: null, message: null }
  }
  const state = optionalString(parsed.fd_materialization_state) ?? null
  const message = optionalString(parsed.fd_materialization_message) ?? null
  return { state, message }
}

/** True when the node reported one of the three known materialization states. */
export function isKnownMaterializationState(state: string | null): boolean {
  return state !== null && MATERIALIZATION_STATES.has(state)
}

export async function deleteProfile(projectId: string, profileId: string): Promise<void> {
  const response = await fetch(profilesPath(projectId, profileId), {
    method: 'DELETE',
    credentials: 'same-origin',
  })
  await requireDeleteSuccess(response, '删除环境档失败')
}

/**
 * Shared tail for DELETE calls: 401 means the signed-in session expired;
 * anything else non-2xx goes through the readable Hub error with the
 * caller's not-found wording. The two call sites differ only in that
 * fallback text, so it stays a parameter.
 */
async function requireDeleteSuccess(response: Response, notFoundMessage: string): Promise<void> {
  if (response.status === HTTP_UNAUTHORIZED) {
    throw new Error(SESSION_EXPIRED_MESSAGE)
  }
  if (!response.ok) {
    throw new Error(await readableHubError(response, notFoundMessage))
  }
}

/** Project bare repo row (`GET|POST /api/projects/{id}/repo`). */
export interface ProjectRepoView {
  repo_id: string
  project_id: string
  storage_path: string
  default_branch: string
  created_at: number
}

/** Remote row; `suggestion` is the Hub's merge hint when diverged. */
export interface RemoteView {
  remote_id: string
  repo_id: string
  name: string
  url: string
  policy: string
  is_push_default: boolean
  is_pull_default: boolean
  last_fetched_sha: string | null
  divergence: string | null
  suggestion: string | null
  created_at: number
  updated_at: number
}

/** Credential metadata row; plaintext secrets never leave the Hub. */
export interface RepoCredentialView {
  credential_id: string
  repo_id: string
  kind: string
  username: string | null
  fingerprint: string
  created_at: number
}

/** One git outbox row (`GET /api/projects/{id}/outbox`). */
export interface OutboxEntryView {
  outbox_id: string
  kind: string
  project_id: string
  session_id: string | null
  execution_id: string | null
  payload_json: string
  state: string
  attempts: number
  last_error: string | null
  next_attempt_at: number | null
  idempotency_key: string
}

/** Task branch diff (`GET /api/projects/{id}/tasks/{id}/diff`). */
export interface DiffView {
  diff_text: string
  base_sha: string
  head_sha: string
  branch_name: string | null
  divergence: string | null
}

/** Fetch/push enqueue acknowledgement (`POST /api/remotes/{id}/fetch|push`). */
export interface SyncResultView {
  outbox_id: string
  state: string
}

/** Request body for `POST /api/projects/{id}/credentials`. */
export interface CreateCredentialRequest {
  kind: string
  username?: string | null
  secret: string
  remote_id?: string | null
}

/** Request body for `POST /api/projects/{id}/remotes`. */
export interface CreateRemoteRequest {
  name: string
  url: string
  policy?: string
  is_push_default: boolean
  is_pull_default: boolean
  credential_ids: string[]
}

/**
 * Read one project's repo (404 when the code area has no repo yet — the
 * caller treats that exact message as "not created").
 */
export async function fetchProjectRepo(projectId: string): Promise<ProjectRepoView> {
  const response = await fetch(`/api/projects/${encodeURIComponent(projectId)}/repo`, {
    credentials: 'same-origin',
  })
  return readStage1Response<ProjectRepoView>(response, REPO_NOT_CREATED_MESSAGE)
}

export async function createProjectRepo(projectId: string): Promise<ProjectRepoView> {
  const response = await fetch(`/api/projects/${encodeURIComponent(projectId)}/repo`, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({}),
  })
  return writeStage1Response<ProjectRepoView>(response)
}

export async function deleteProjectRepo(projectId: string): Promise<void> {
  const response = await fetch(`/api/projects/${encodeURIComponent(projectId)}/repo`, {
    method: 'DELETE',
    credentials: 'same-origin',
  })
  await requireDeleteSuccess(response, '仓库尚未创建')
}

export async function fetchCredentials(projectId: string): Promise<RepoCredentialView[]> {
  const response = await fetch(`/api/projects/${encodeURIComponent(projectId)}/credentials`, {
    credentials: 'same-origin',
  })
  return readStage1Response<RepoCredentialView[]>(response, '未找到该项目')
}

export async function createCredential(projectId: string, request: CreateCredentialRequest): Promise<RepoCredentialView> {
  const response = await fetch(`/api/projects/${encodeURIComponent(projectId)}/credentials`, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(request),
  })
  return writeStage1Response<RepoCredentialView>(response)
}

export async function deleteCredential(projectId: string, credentialId: string): Promise<void> {
  const response = await fetch(
    `/api/projects/${encodeURIComponent(projectId)}/credentials/${encodeURIComponent(credentialId)}`,
    {
      method: 'DELETE',
      credentials: 'same-origin',
    },
  )
  await requireDeleteSuccess(response, '凭证不存在')
}

export async function fetchRemotes(projectId: string): Promise<RemoteView[]> {
  const response = await fetch(`/api/projects/${encodeURIComponent(projectId)}/remotes`, {
    credentials: 'same-origin',
  })
  return readStage1Response<RemoteView[]>(response, '未找到该项目')
}

export async function createRemote(projectId: string, request: CreateRemoteRequest): Promise<RemoteView> {
  const response = await fetch(`/api/projects/${encodeURIComponent(projectId)}/remotes`, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(request),
  })
  return writeStage1Response<RemoteView>(response)
}

export async function deleteRemote(remoteId: string): Promise<void> {
  const response = await fetch(`/api/remotes/${encodeURIComponent(remoteId)}`, {
    method: 'DELETE',
    credentials: 'same-origin',
  })
  await requireDeleteSuccess(response, '远程不存在')
}

export async function fetchRemote(remoteId: string): Promise<SyncResultView> {
  const response = await fetch(`/api/remotes/${encodeURIComponent(remoteId)}/fetch`, {
    method: 'POST',
    credentials: 'same-origin',
  })
  return writeStage1Response<SyncResultView>(response)
}

export async function pushRemote(remoteId: string, branchName: string, headSha: string): Promise<SyncResultView> {
  const response = await fetch(`/api/remotes/${encodeURIComponent(remoteId)}/push`, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ branch_name: branchName, head_sha: headSha }),
  })
  return writeStage1Response<SyncResultView>(response)
}

export async function fetchOutbox(projectId: string): Promise<OutboxEntryView[]> {
  const response = await fetch(`/api/projects/${encodeURIComponent(projectId)}/outbox`, {
    credentials: 'same-origin',
  })
  return readStage1Response<OutboxEntryView[]>(response, '未找到该项目')
}

export async function requeueOutbox(projectId: string, outboxId: string): Promise<OutboxEntryView> {
  const response = await fetch(
    `/api/projects/${encodeURIComponent(projectId)}/outbox/${encodeURIComponent(outboxId)}/retry`,
    {
      method: 'POST',
      credentials: 'same-origin',
    },
  )
  return writeStage1Response<OutboxEntryView>(response)
}

export async function fetchTaskDiff(projectId: string, taskId: string): Promise<DiffView> {
  const response = await fetch(`/api/projects/${encodeURIComponent(projectId)}/tasks/${encodeURIComponent(taskId)}/diff`, {
    credentials: 'same-origin',
  })
  return readStage1Response<DiffView>(response, TASK_NO_BRANCH_MESSAGE)
}
