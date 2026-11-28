import {
  DEVICE_STATUS_OFFLINE,
  DEVICE_STATUS_ONLINE,
  type DeviceView,
} from './device-status'

interface DevicePayload {
  node_id: string
  fingerprint: string
  status: string
  last_heartbeat: number | null
  created_at: number
}

/** Distinguishes Hub answers the UI turns into user-facing wording. */
export const HTTP_UNAUTHORIZED = 401

export const INITIALIZATION_MESSAGE = '无法确认 Hub 是否已完成首次设置，请检查 Hub 服务是否可达'

/** Why a configured Hub shows the login form instead of first-run setup. */
export const LOGIN_HINT = '该 Hub 已设置密码，请用密码登录'

/** `/api/devices` 401: the session expired, so the UI must return to login. */
export const SESSION_EXPIRED_MESSAGE = '未登录或会话已过期'

/** Where the setup token comes from; Hub prints it once on `stderr`. */
export const SETUP_TOKEN_HINT = '首次使用请输入 Hub 启动时打印的 setup token（Hub 控制台 stderr 的 “hub: initial setup token” 一行；该 token 只在首次创建时生成，重启不会更换）'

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
export const INITIALIZED_HEADER = 'x-agentfleet-initialized'

/**
 * Session states `GET /api/me` can express: an existing session, a configured
 * Hub without one, and a Hub that has never been set up.
 */
export type SessionState = 'authenticated' | 'unauthenticated' | 'uninitialized'

export async function probeInitialized(): Promise<SessionState> {
  let response: Response
  try {
    response = await fetch('/api/me', { credentials: 'same-origin' })
  } catch {
    // A network-level rejection (normally TypeError: Failed to fetch) carries
    // no state information; report the same readable initialization guidance.
    throw new Error(INITIALIZATION_MESSAGE)
  }
  if (response.ok) {
    return 'authenticated'
  }
  if (response.status === HTTP_UNAUTHORIZED) {
    return response.headers.get(INITIALIZED_HEADER) === '1' ? 'unauthenticated' : 'uninitialized'
  }
  throw new Error(INITIALIZATION_MESSAGE)
}

export async function fetchDevices(): Promise<DeviceView[]> {
  const response = await fetch('/api/devices', { credentials: 'same-origin' })
  if (response.status === HTTP_UNAUTHORIZED) {
    throw new Error(SESSION_EXPIRED_MESSAGE)
  }
  if (!response.ok) {
    throw new Error(`HTTP ${response.status}`)
  }
  const payload: { devices: DevicePayload[] } = await response.json()
  return payload.devices.map((device) => ({
    node_id: device.node_id,
    fingerprint: device.fingerprint,
    status: device.status === DEVICE_STATUS_ONLINE ? DEVICE_STATUS_ONLINE : DEVICE_STATUS_OFFLINE,
    last_heartbeat: formatDeviceTime(device.last_heartbeat),
    created_at: formatDeviceTime(device.created_at),
  }))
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
