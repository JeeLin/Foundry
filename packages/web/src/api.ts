import type { DeviceView } from './components/DeviceTable.vue'
import { DEVICE_STATUS_OFFLINE, DEVICE_STATUS_ONLINE } from './device-status'

interface DevicePayload {
  node_id: string
  fingerprint: string
  status: string
  last_heartbeat: number | null
  created_at: number
}

export function formatDeviceTime(millis: number | null): string {
  if (millis === null) {
    return '—'
  }
  return new Date(millis).toISOString()
}

async function postSession(path: '/api/login' | '/api/setup', body: object): Promise<void> {
  const response = await fetch(path, {
    method: 'POST',
    credentials: 'same-origin',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  })
  if (!response.ok) {
    throw new Error(response.status === 401 ? '密码错误' : `登录失败：HTTP ${response.status}`)
  }
}

export async function login(password: string): Promise<void> {
  await postSession('/api/login', { password })
}

export async function setup(token: string, password: string): Promise<void> {
  await postSession('/api/setup', { token, password })
}

export async function fetchDevices(): Promise<DeviceView[]> {
  const response = await fetch('/api/devices', { credentials: 'same-origin' })
  if (response.status === 401) {
    throw new Error('未登录或会话已过期')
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
