import { mount } from '@vue/test-utils'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { fetchDevices, formatDeviceTime, login, setup } from './api'
import DeviceTable from './components/DeviceTable.vue'
import { DEVICE_STATUS_OFFLINE, DEVICE_STATUS_ONLINE } from './device-status'

describe('formatDeviceTime', () => {
  it('shows a dash for null and ISO time for a millisecond value', () => {
    expect(formatDeviceTime(null)).toBe('—')
    expect(formatDeviceTime(Date.UTC(2026, 10, 28, 1, 2, 3))).toBe('2026-11-28T01:02:03.000Z')
  })
})

describe('login', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('posts the password and resolves on success', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200 }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(login('typed-secret')).resolves.toBeUndefined()
    expect(fetchMock).toHaveBeenCalledWith('/api/login', {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ password: 'typed-secret' }),
    })
  })
})

describe('setup', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('posts the setup token and password and resolves on success', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200 }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(setup('printed-token', 'initial-secret')).resolves.toBeUndefined()
    expect(fetchMock).toHaveBeenCalledWith('/api/setup', {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ token: 'printed-token', password: 'initial-secret' }),
    })
  })
})

describe('login/setup error responses', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it.each([
    { name: 'login 401', call: () => login('bad'), path: '/api/login', status: 401, message: '密码错误' },
    { name: 'login 5xx', call: () => login('bad'), path: '/api/login', status: 503, message: '登录失败：HTTP 503' },
    { name: 'setup 401', call: () => setup('wrong-token', 'pw'), path: '/api/setup', status: 401, message: '密码错误' },
    { name: 'setup 5xx', call: () => setup('token', 'pw'), path: '/api/setup', status: 500, message: '登录失败：HTTP 500' },
  ])('throws readable errors for $name', async ({ call, path, status, message }) => {
    const fetchMock = vi.fn(async () => ({ ok: false, status }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(call()).rejects.toThrow(message)
    expect(fetchMock).toHaveBeenCalledWith(path, {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'Content-Type': 'application/json' },
      body: expect.any(String),
    })
  })
})

describe('fetchDevices', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('returns normalized devices from the API', async () => {
    const fetchMock = vi.fn(async () => ({
      ok: true,
      status: 200,
      json: async () => ({
        devices: [
          {
            node_id: 'node-a',
            fingerprint: 'aa:bb',
            status: DEVICE_STATUS_ONLINE,
            last_heartbeat: Date.UTC(2026, 10, 28, 1, 2, 3),
            created_at: Date.UTC(2026, 10, 27, 1, 2, 3),
          },
          {
            node_id: 'node-b',
            fingerprint: 'cc:dd',
            status: 'unexpected',
            last_heartbeat: null,
            created_at: Date.UTC(2026, 10, 27, 1, 2, 4),
          },
        ],
      }),
    }))
    vi.stubGlobal('fetch', fetchMock)

    const devices = await fetchDevices()

    expect(fetchMock).toHaveBeenCalledWith('/api/devices', { credentials: 'same-origin' })
    expect(devices).toEqual([
      {
        node_id: 'node-a',
        fingerprint: 'aa:bb',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '2026-11-28T01:02:03.000Z',
        created_at: '2026-11-27T01:02:03.000Z',
      },
      {
        node_id: 'node-b',
        fingerprint: 'cc:dd',
        status: DEVICE_STATUS_OFFLINE,
        last_heartbeat: '—',
        created_at: '2026-11-27T01:02:04.000Z',
      },
    ])
  })

  it('normalizes a non-canonical server status such as up to offline', async () => {
    const fetchMock = vi.fn(async () => ({
      ok: true,
      status: 200,
      json: async () => ({
        devices: [
          {
            node_id: 'node-up',
            fingerprint: 'ee:ff',
            status: 'up',
            last_heartbeat: Date.UTC(2026, 10, 28, 1, 2, 5),
            created_at: Date.UTC(2026, 10, 27, 1, 2, 5),
          },
        ],
      }),
    }))
    vi.stubGlobal('fetch', fetchMock)

    const devices = await fetchDevices()

    expect(devices).toEqual([
      {
        node_id: 'node-up',
        fingerprint: 'ee:ff',
        status: DEVICE_STATUS_OFFLINE,
        last_heartbeat: '2026-11-28T01:02:05.000Z',
        created_at: '2026-11-27T01:02:05.000Z',
      },
    ])

    const wrapper = mount(DeviceTable, { props: { devices, loading: false } })
    expect(wrapper.findAll('.af-status--offline').length).toBe(1)
    expect(wrapper.text()).toContain('离线')
  })

  it('throws a readable error on 401', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => ({ ok: false, status: 401 })))
    await expect(fetchDevices()).rejects.toThrow('未登录或会话已过期')
  })

  it('throws a readable error on server failure', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => ({ ok: false, status: 500 })))
    await expect(fetchDevices()).rejects.toThrow('HTTP 500')
  })
})
