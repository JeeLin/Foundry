import { mount } from '@vue/test-utils'
import { createServer, request as httpRequest, type IncomingMessage, type Server } from 'node:http'
import { afterAll, afterEach, describe, expect, it, vi } from 'vitest'
import {
  changePassword,
  fetchDevices,
  formatDeviceTime,
  INITIALIZATION_MESSAGE,
  INITIALIZED_HEADER,
  login,
  LOGIN_HINT,
  logout,
  probeInitialized,
  setup,
  SETUP_TOKEN_HINT,
} from './api'
import DeviceTable from './components/DeviceTable.vue'
import { DEVICE_STATUS_OFFLINE, DEVICE_STATUS_ONLINE } from './device-status'

/** Fine-grained request assertions: each field can fail on its own. */
function expectPostRequest(
  fetchMock: ReturnType<typeof vi.fn>,
  path: string,
  body?: string,
): void {
  expect(fetchMock.mock.calls.at(0)?.at(0)).toBe(path)
  const request = (fetchMock.mock.calls.at(0)?.at(1) ?? {}) as RequestInit
  expect(request.method).toBe('POST')
  expect(request.credentials).toBe('same-origin')
  expect(request.headers).toEqual({ 'Content-Type': 'application/json' })
  if (body === undefined) {
    expect(request.body).toBeUndefined()
  } else {
    expect(request.body).toBe(body)
  }
}

describe('formatDeviceTime', () => {
  it('shows a dash for null and ISO time for a millisecond value', () => {
    expect(formatDeviceTime(null)).toBe('—')
    expect(formatDeviceTime(Date.UTC(2026, 10, 28, 1, 2, 3))).toBe('2026-11-28T01:02:03.000Z')
  })
})

describe('setup token hint', () => {
  it('names Hub stderr as the token origin', () => {
    expect(SETUP_TOKEN_HINT).toBe(
      '首次使用请输入 Hub 启动时打印的 setup token（Hub 控制台 stderr 的 “hub: initial setup token” 一行；该 token 只在首次创建时生成，重启不会更换）',
    )
  })

  it('points a configured hub at the login form instead', () => {
    expect(LOGIN_HINT).toBe('该 Hub 已设置密码，请用密码登录')
  })
})

describe('session authentication', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it.each([
    {
      name: 'login',
      call: () => login('typed-secret'),
      path: '/api/login',
      body: JSON.stringify({ password: 'typed-secret' }),
    },
    {
      name: 'setup',
      call: () => setup('printed-token', 'initial-secret'),
      path: '/api/setup',
      body: JSON.stringify({ token: 'printed-token', password: 'initial-secret' }),
    },
  ])('posts the $name credentials and resolves on success', async ({ call, path, body }) => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200 }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(call()).resolves.toBeUndefined()
    // Fine-grained assertions only: the path plus the four request fields are
    // each individually falsifiable without a duplicate whole-options match.
    expectPostRequest(fetchMock, path, body)
  })
})

describe('login/setup error responses', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it.each([
    { name: 'login 401', call: () => login('bad'), path: '/api/login', status: 401, message: '密码错误' },
    { name: 'login 5xx', call: () => login('bad'), path: '/api/login', status: 503, message: '登录失败：HTTP 503' },
    { name: 'setup 401', call: () => setup('wrong-token', 'pw'), path: '/api/setup', status: 401, message: 'setup token 不正确' },
    { name: 'setup 5xx', call: () => setup('token', 'pw'), path: '/api/setup', status: 500, message: '设置失败：HTTP 500' },
  ])('throws readable errors for $name', async ({ call, path, status, message }) => {
    const fetchMock = vi.fn(async () => ({ ok: false, status }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(call()).rejects.toThrow(message)
    const request = (fetchMock.mock.calls.at(0)?.at(1) ?? {}) as RequestInit
    expectPostRequest(fetchMock, path, typeof request.body === 'string' ? request.body : undefined)
    expect(request.body).toBeTypeOf('string')
  })
})

describe('probeInitialized', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it.each([
    { name: 'a live session', status: 200, ok: true, initialized: null, expected: 'authenticated' },
    { name: 'a configured hub without a session', status: 401, ok: false, initialized: '1', expected: 'unauthenticated' },
    { name: 'a fresh database', status: 401, ok: false, initialized: null, expected: 'uninitialized' },
    { name: 'a configured hub whose flag is not `1`', status: 401, ok: false, initialized: '0', expected: 'uninitialized' },
  ])('maps a session probe to $expected for $name', async ({ status, ok, initialized, expected }) => {
    const headers = new Headers()
    if (initialized !== null) {
      headers.set(INITIALIZED_HEADER, initialized)
    }
    const fetchMock = vi.fn(async () => ({ ok, status, headers }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(probeInitialized()).resolves.toBe(expected)
    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe('/api/me')
    expect((fetchMock.mock.calls.at(0)?.at(1) ?? {}) as RequestInit).toEqual({
      credentials: 'same-origin',
    })
  })

  it('reads the exact header the hub writes on an initialized 401', () => {
    expect(INITIALIZED_HEADER).toBe('x-agentfleet-initialized')
  })

  it('reports an unreadable probe without guessing an initialization state', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => ({ ok: false, status: 503, headers: new Headers() })))
    await expect(probeInitialized()).rejects.toThrow(INITIALIZATION_MESSAGE)
  })

  it('turns a fetch rejection into readable initialization guidance', async () => {
    const fetchMock = vi.fn().mockRejectedValueOnce(new TypeError('Failed to fetch'))
    vi.stubGlobal('fetch', fetchMock)
    await expect(probeInitialized()).rejects.toThrow(INITIALIZATION_MESSAGE)
    expect(fetchMock).toHaveBeenCalledTimes(1)
  })
})

describe('logout', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('posts to /api/logout with session credentials', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200 }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(logout()).resolves.toBeUndefined()
    expectPostRequest(fetchMock, '/api/logout')
  })

  it.each([401, 500])('reports a failed logout with HTTP %i', async (status) => {
    vi.stubGlobal('fetch', vi.fn(async () => ({ ok: false, status })))
    await expect(logout()).rejects.toThrow(`退出登录失败：HTTP ${status}`)
  })
})

describe('changePassword', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('posts both fields required by PasswordRequest plus the session cookie', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200 }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(changePassword('old', 'new')).resolves.toBeUndefined()
    expectPostRequest(
      fetchMock,
      '/api/password',
      JSON.stringify({ current_password: 'old', new_password: 'new' }),
    )
  })

  it.each([401, 500])('reports a failed password change with HTTP %i', async (status) => {
    vi.stubGlobal('fetch', vi.fn(async () => ({ ok: false, status })))
    await expect(changePassword('old', 'new')).rejects.toThrow(`修改密码失败：HTTP ${status}`)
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

    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe('/api/devices')
    expect((fetchMock.mock.calls.at(0)?.at(1) ?? {}) as RequestInit).toEqual({
      credentials: 'same-origin',
    })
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

/**
 * The mocks above pin `api.ts` request shapes, but they cannot catch a real
 * disagreement with the Hub. This suite starts a real HTTP server on an
 * ephemeral loopback port, implements the Hub header/cookie/JSON shape, and
 * stubs `fetch` with a wrapper that sends the relative API paths over that
 * socket. No request leaves the loopback interface.
 */
describe('real Hub HTTP contract', () => {
  const password = 'contract-secret'
  const expectedCookie = 'af_session=contract-session'
  const expectedSetCookie = `${expectedCookie}; HttpOnly; SameSite=Strict; Path=/; Max-Age=604800`
  let server: Server | undefined
  let origin: string
  let cookieJar: string | undefined
  let lastSetCookie: string | null = null
  let meRequests = 0
  let meCookie: string | undefined
  let loginBody: unknown
  let deviceCookie: string | undefined

  function readBody(request: IncomingMessage): Promise<string> {
    return new Promise((resolve, reject) => {
      let body = ''
      request.setEncoding('utf8')
      request.on('data', (chunk: string) => {
        body += chunk
      })
      request.once('end', () => resolve(body))
      request.once('error', reject)
    })
  }

  /** A real HTTP GET/POST that returns a normal Response to `api.ts`. */
  function httpFetch(path: string, init?: RequestInit): Promise<Response> {
    return new Promise((resolve, reject) => {
      const url = new URL(path, origin)
      const headers: Record<string, string> = {}
      new Headers(init?.headers).forEach((value, key) => {
        headers[key] = value
      })
      if (cookieJar !== undefined && headers['cookie'] === undefined) {
        headers['cookie'] = cookieJar
      }
      const request = httpRequest(
        {
          hostname: url.hostname,
          port: url.port,
          path: `${url.pathname}${url.search}`,
          method: init?.method ?? 'GET',
          headers,
        },
        (response) => {
          const chunks: Buffer[] = []
          response.on('data', (chunk: Buffer) => chunks.push(chunk))
          response.once('error', reject)
          response.once('end', () => {
            const setCookieHeader = response.headers['set-cookie']
            const setCookie = Array.isArray(setCookieHeader) ? setCookieHeader[0] : setCookieHeader
            if (setCookie !== undefined) {
              lastSetCookie = setCookie
              cookieJar = setCookie.split(';', 1)[0] ?? ''
            }
            const responseHeaders = new Headers()
            for (const [key, value] of Object.entries(response.headers)) {
              if (value === undefined) continue
              if (Array.isArray(value)) {
                for (const item of value) responseHeaders.append(key, item)
              } else {
                responseHeaders.set(key, value)
              }
            }
            resolve(
              new Response(Buffer.concat(chunks).toString('utf8'), {
                status: response.statusCode ?? 500,
                headers: responseHeaders,
              }),
            )
          })
        },
      )
      request.once('error', reject)
      if (typeof init?.body === 'string') request.write(init.body)
      request.end()
    })
  }

  afterAll(() => {
    vi.unstubAllGlobals()
    server?.closeAllConnections()
    server?.close()
  })

  it('probes, logs in, and reads devices against a real loopback Hub', async () => {
    server = createServer((request, response) => {
      void (async () => {
        const path = request.url
        if (path === '/api/me') {
          meRequests += 1
          meCookie = request.headers.cookie
          if (meCookie === expectedCookie) {
            response.writeHead(200)
            response.end()
            return
          }
          // The configured-hub 401 differs from a fresh-database 401 only by
          // this exact header, which the frontend must distinguish.
          const headers = meRequests === 2 ? { [INITIALIZED_HEADER]: '1' } : {}
          response.writeHead(401, headers)
          response.end()
          return
        }
        if (path === '/api/login' && request.method === 'POST') {
          loginBody = JSON.parse(await readBody(request)) as unknown
          response.writeHead(200, { 'Set-Cookie': expectedSetCookie })
          response.end()
          return
        }
        if (path === '/api/devices' && request.method === 'GET') {
          deviceCookie = request.headers.cookie
          if (deviceCookie !== expectedCookie) {
            response.writeHead(401)
            response.end()
            return
          }
          response.writeHead(200, { 'Content-Type': 'application/json' })
          response.end(
            JSON.stringify({
              devices: [
                {
                  node_id: 'node-contract',
                  fingerprint: 'aa:bb',
                  status: 'up',
                  last_heartbeat: Date.UTC(2026, 10, 28, 1, 2, 3),
                  created_at: Date.UTC(2026, 10, 27, 1, 2, 3),
                },
              ],
            }),
          )
          return
        }
        response.writeHead(404)
        response.end()
      })()
    })
    await new Promise<void>((resolve) => server!.listen(0, '127.0.0.1', resolve))
    const address = server!.address()
    if (address === null || typeof address === 'string') {
      throw new Error('ephemeral loopback server has no address')
    }
    origin = `http://127.0.0.1:${address.port}`
    vi.stubGlobal(
      'fetch',
      (input: string | URL | Request, init?: RequestInit): Promise<Response> => {
        if (typeof input !== 'string' || !input.startsWith('/')) {
          return Promise.reject(new Error(`unexpected fetch input: ${String(input)}`))
        }
        return httpFetch(input, init)
      },
    )

    // A fresh hub and a configured hub both answer 401; only the real header
    // makes the second one 'unauthenticated' rather than 'uninitialized'.
    await expect(probeInitialized()).resolves.toBe('uninitialized')
    await expect(probeInitialized()).resolves.toBe('unauthenticated')
    expect(meRequests).toBe(2)
    expect(meCookie).toBeUndefined()

    // The server returns the real Hub cookie attributes; the wrapper stores
    // the cookie and sends it on every following request.
    await expect(login(password)).resolves.toBeUndefined()
    expect(loginBody).toEqual({ password })
    expect(lastSetCookie).toBe(expectedSetCookie)

    await expect(probeInitialized()).resolves.toBe('authenticated')
    expect(meCookie).toBe(expectedCookie)

    const devices = await fetchDevices()
    expect(deviceCookie).toBe(expectedCookie)
    expect(devices).toEqual([
      {
        node_id: 'node-contract',
        fingerprint: 'aa:bb',
        status: DEVICE_STATUS_OFFLINE,
        last_heartbeat: '2026-11-28T01:02:03.000Z',
        created_at: '2026-11-27T01:02:03.000Z',
      },
    ])
  })
})
