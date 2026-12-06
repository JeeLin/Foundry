import { mount } from '@vue/test-utils'
import { createServer, request as httpRequest, type IncomingMessage, type Server } from 'node:http'
import { afterAll, afterEach, describe, expect, it, vi } from 'vitest'
import {
  assignTask,
  cancelSession,
  changePassword,
  createProject,
  createSession,
  createTask,
  createToken,
  EXTERNAL_ACCESS_WARNING,
  fetchAgents,
  fetchBindings,
  fetchDevices,
  fetchExecutions,
  fetchProjects,
  fetchSessionEvents,
  fetchSessions,
  fetchTasks,
  fetchTokens,
  retryTask,
  formatDeviceTime,
  HTTP_CONFLICT,
  INITIALIZATION_MESSAGE,
  INITIALIZED_HEADER,
  login,
  LOGIN_HINT,
  logout,
  probeInitialized,
  renameDevice,
  rescanAgents,
  RESCAN_CONFLICT_MESSAGE,
  RESCAN_NOT_FOUND_MESSAGE,
  revokeToken,
  SESSION_EXPIRED_MESSAGE,
  SESSION_NOT_FOUND_MESSAGE,
  sendPrompt,
  setup,
  SETUP_TOKEN_FILE_HINT,
  SETUP_TOKEN_HINT,
} from './api'
import {
  AGENT_STATE_MISSING,
  AGENT_STATE_READY,
  AGENT_STATE_UNAVAILABLE,
  AGENT_STATE_UNKNOWN,
} from './agent-state'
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

function expectNoBodyPostRequest(fetchMock: ReturnType<typeof vi.fn>, path: string): void {
  expect(fetchMock.mock.calls.at(0)?.at(0)).toBe(path)
  expect((fetchMock.mock.calls.at(0)?.at(1) ?? {}) as RequestInit).toEqual({
    method: 'POST',
    credentials: 'same-origin',
  })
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

  it('also points to the 0600 setup-token file that setup removes', () => {
    expect(SETUP_TOKEN_FILE_HINT).toBe(
      '首设令牌写在服务端数据目录的 setup-token.txt（权限 0600）；设置密码成功后该文件立即删除。',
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
    { name: 'a live session', status: 200, ok: true, initialized: null, externalAccess: false, expected: 'authenticated' },
    { name: 'a configured hub without a session', status: 401, ok: false, initialized: '1', externalAccess: true, expected: 'unauthenticated' },
    { name: 'a fresh database', status: 401, ok: false, initialized: null, externalAccess: false, expected: 'uninitialized' },
    { name: 'a configured hub whose flag is not `1`', status: 401, ok: false, initialized: '0', externalAccess: true, expected: 'uninitialized' },
  ])('maps a session probe to $expected for $name', async ({ status, ok, initialized, externalAccess, expected }) => {
    const headers = new Headers()
    if (initialized !== null) {
      headers.set(INITIALIZED_HEADER, initialized)
    }
    const fetchMock = vi.fn(async () => ({
      ok,
      status,
      headers,
      json: async () => ({ external_access: externalAccess }),
    }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(probeInitialized()).resolves.toEqual({ kind: expected, external_access: externalAccess })
    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe('/api/me')
    expect((fetchMock.mock.calls.at(0)?.at(1) ?? {}) as RequestInit).toEqual({
      credentials: 'same-origin',
    })
  })

  it('reads the exact header the hub writes on an initialized 401', () => {
    expect(INITIALIZED_HEADER).toBe('x-foundry-initialized')
  })

  it('reports an unreadable probe without guessing an initialization state', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => ({
      ok: false,
      status: 503,
      headers: new Headers(),
      json: async () => ({ external_access: false }),
    })))
    await expect(probeInitialized()).rejects.toThrow(INITIALIZATION_MESSAGE)
  })

  it('fails safe to external access when the probe body is unreadable', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => ({
      ok: true,
      status: 200,
      headers: new Headers(),
      json: async () => {
        throw new SyntaxError('empty body')
      },
    })))
    await expect(probeInitialized()).resolves.toEqual({ kind: 'authenticated', external_access: true })
  })

  it('keeps the session state but warns externally when a 401 body is malformed', async () => {
    const headers = new Headers()
    headers.set(INITIALIZED_HEADER, '1')
    vi.stubGlobal('fetch', vi.fn(async () => ({
      ok: false,
      status: 401,
      headers,
      json: async () => {
        throw new SyntaxError('empty body')
      },
    })))
    await expect(probeInitialized()).resolves.toEqual({ kind: 'unauthenticated', external_access: true })
  })

  it('reports an external binding when the flag is true', async () => {
    expect(EXTERNAL_ACCESS_WARNING).toBe(
      '当前通过非回环地址访问且 Hub 未启用内置 TLS，请确认已由 HTTPS 反向代理保护',
    )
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
            display_name: '',
            status: DEVICE_STATUS_ONLINE,
            last_heartbeat: Date.UTC(2026, 10, 28, 1, 2, 3),
            created_at: Date.UTC(2026, 10, 27, 1, 2, 3),
          },
          {
            node_id: 'node-b',
            fingerprint: 'cc:dd',
            display_name: '',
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
        display_name: '',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '2026-11-28T01:02:03.000Z',
        created_at: '2026-11-27T01:02:03.000Z',
      },
      {
        node_id: 'node-b',
        fingerprint: 'cc:dd',
        display_name: '',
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
            display_name: '',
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
        display_name: '',
        status: DEVICE_STATUS_OFFLINE,
        last_heartbeat: '2026-11-28T01:02:05.000Z',
        created_at: '2026-11-27T01:02:05.000Z',
      },
    ])

    const wrapper = mount(DeviceTable, { props: { devices, loading: false } })
    expect(wrapper.findAll('.fd-status--offline').length).toBe(1)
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

describe('fetchAgents', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  const payload = {
    agents: [
      {
        scan_id: 'scan-1',
        node_id: 'node-a',
        agent_id: 'agent-ready',
        state: AGENT_STATE_READY,
        capabilities_json: '["session/list","session/resume"]',
        note: null,
        detected_bin: '/usr/bin/fdnode',
        is_custom: false,
        scanned_at: Date.UTC(2026, 10, 28, 1, 2, 3),
      },
      {
        scan_id: 'scan-2',
        node_id: 'node-a',
        agent_id: 'agent-broken-json',
        state: 'future-state',
        capabilities_json: '{not json',
        note: '手填备注',
        detected_bin: null,
        is_custom: true,
        scanned_at: Date.UTC(2026, 10, 28, 1, 2, 4),
      },
    ],
  }

  it('requests the Hub-wide list with the session cookie and normalizes every field', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200, json: async () => payload }))
    vi.stubGlobal('fetch', fetchMock)

    const agents = await fetchAgents()

    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe('/api/agents')
    expect((fetchMock.mock.calls.at(0)?.at(1) ?? {}) as RequestInit).toEqual({
      credentials: 'same-origin',
    })
    expect(agents).toEqual([
      {
        scan_id: 'scan-1',
        node_id: 'node-a',
        agent_id: 'agent-ready',
        state: AGENT_STATE_READY,
        capabilities: ['session/list', 'session/resume'],
        note: null,
        detected_bin: '/usr/bin/fdnode',
        is_custom: false,
        scanned_at: '2026-11-28T01:02:03.000Z',
      },
      {
        scan_id: 'scan-2',
        node_id: 'node-a',
        agent_id: 'agent-broken-json',
        state: AGENT_STATE_UNKNOWN,
        capabilities: [],
        note: '手填备注',
        detected_bin: null,
        is_custom: true,
        scanned_at: '2026-11-28T01:02:04.000Z',
      },
    ])
  })

  it('maps unknown states and non-string capability entries without crashing', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => ({
        ok: true,
        status: 200,
        json: async () => ({
          agents: [
            ...payload.agents.slice(0, 1),
            {
              ...payload.agents[0]!,
              scan_id: 'scan-3',
              state: AGENT_STATE_MISSING,
              capabilities_json: '["ok",7,null]',
            },
            {
              ...payload.agents[0]!,
              scan_id: 'scan-4',
              state: AGENT_STATE_UNAVAILABLE,
              capabilities_json: '{"session/list":true}',
            },
          ],
        }),
      })),
    )

    const agents = await fetchAgents()

    expect(agents[1]?.state).toBe(AGENT_STATE_MISSING)
    expect(agents[1]?.capabilities).toEqual(['ok'])
    expect(agents[2]?.state).toBe(AGENT_STATE_UNAVAILABLE)
    expect(agents[2]?.capabilities).toEqual([])
  })

  it('throws the shared session-expired message on 401', async () => {
    const fetchMock = vi.fn(async () => ({ ok: false, status: 401 }))
    vi.stubGlobal('fetch', fetchMock)
    await expect(fetchAgents()).rejects.toThrow(SESSION_EXPIRED_MESSAGE)
    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe('/api/agents')
  })

  it('throws a readable error on server failure', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => ({ ok: false, status: 503 })))
    await expect(fetchAgents()).rejects.toThrow('HTTP 503')
  })
})

describe('renameDevice', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('posts only the display_name with an encoded node id and same-origin cookie', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200 }))
    vi.stubGlobal('fetch', fetchMock)

    await renameDevice('node a/b', '工作台')

    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe('/api/devices/node%20a%2Fb/name')
    expectPostRequest(
      fetchMock,
      '/api/devices/node%20a%2Fb/name',
      JSON.stringify({ display_name: '工作台' }),
    )
  })

  it.each([
    { status: 401, message: SESSION_EXPIRED_MESSAGE },
    { status: 404, message: '未找到该设备' },
    { status: 500, message: '改名失败：HTTP 500' },
  ])('reports HTTP $status as a readable failure', async ({ status, message }) => {
    const fetchMock = vi.fn(async () => ({ ok: false, status }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(renameDevice('node-a', '工作台')).rejects.toThrow(message)
    expect(fetchMock.mock.calls).toHaveLength(1)
  })
})

describe('rescanAgents', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('names the conflict status instead of using a bare literal', () => {
    expect(HTTP_CONFLICT).toBe(409)
  })

  it('posts the exact compiled-in rescan body with the session cookie', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true }))
    vi.stubGlobal('fetch', fetchMock)

    await rescanAgents('node-a')

    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe('/api/agents/rescan')
    expectPostRequest(fetchMock, '/api/agents/rescan', JSON.stringify({ node_id: 'node-a' }))
  })

  it('posts the exact body when a manual bin is supplied', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true }))
    vi.stubGlobal('fetch', fetchMock)

    await rescanAgents('node-b', '/opt/bin/agent')

    expectPostRequest(
      fetchMock,
      '/api/agents/rescan',
      JSON.stringify({ node_id: 'node-b', bin: '/opt/bin/agent' }),
    )
  })

  it.each([
    { status: 401, message: SESSION_EXPIRED_MESSAGE },
    { status: 404, message: RESCAN_NOT_FOUND_MESSAGE },
    { status: 409, message: RESCAN_CONFLICT_MESSAGE },
    { status: 500, message: '重扫失败：HTTP 500' },
  ])('reports HTTP $status as a readable failure', async ({ status, message }) => {
    const fetchMock = vi.fn(async () => ({ ok: false, status }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(rescanAgents('node-a')).rejects.toThrow(message)
    expect(fetchMock.mock.calls).toHaveLength(1)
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
  const expectedCookie = 'fd_session=contract-session'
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
            response.end('{}')
            return
          }
          // The configured-hub 401 differs from a fresh-database 401 only by
          // this exact header, which the frontend must distinguish.
          const headers = meRequests === 2 ? { [INITIALIZED_HEADER]: '1' } : {}
          response.writeHead(401, headers)
          response.end('{}')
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
                  display_name: '',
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
    await expect(probeInitialized()).resolves.toEqual({ kind: 'uninitialized', external_access: false })
    await expect(probeInitialized()).resolves.toEqual({ kind: 'unauthenticated', external_access: false })
    expect(meRequests).toBe(2)
    expect(meCookie).toBeUndefined()

    // The server returns the real Hub cookie attributes; the wrapper stores
    // the cookie and sends it on every following request.
    await expect(login(password)).resolves.toBeUndefined()
    expect(loginBody).toEqual({ password })
    expect(lastSetCookie).toBe(expectedSetCookie)

    await expect(probeInitialized()).resolves.toEqual({ kind: 'authenticated', external_access: false })
    expect(meCookie).toBe(expectedCookie)

    const devices = await fetchDevices()
    expect(deviceCookie).toBe(expectedCookie)
    expect(devices).toEqual([
      {
        node_id: 'node-contract',
        fingerprint: 'aa:bb',
        display_name: '',
        status: DEVICE_STATUS_OFFLINE,
        last_heartbeat: '2026-11-28T01:02:03.000Z',
        created_at: '2026-11-27T01:02:03.000Z',
      },
    ])
  })
})

describe('join token transport', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('lists token views with a same-origin read', async () => {
    const tokens = [
      { token_id: 'id-unused', created_at: 1000, used_at: null },
      { token_id: 'id-used', created_at: 2000, used_at: 3000 },
    ]
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200, json: async () => ({ tokens }) }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(fetchTokens()).resolves.toEqual(tokens)
    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe('/api/tokens')
    expect(fetchMock.mock.calls.at(0)?.at(1)).toEqual({ credentials: 'same-origin' })
  })

  it('posts a token creation request and returns its one-time plaintext', async () => {
    const fetchMock = vi.fn(async () => ({
      ok: true,
      status: 200,
      json: async () => ({ token_id: 'generated-id', token: 'plain-token' }),
    }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(createToken()).resolves.toEqual({ token_id: 'generated-id', token: 'plain-token' })
    expectPostRequest(fetchMock, '/api/tokens')
  })

  it('deletes the encoded token id with a same-origin request', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200 }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(revokeToken('id/with slash')).resolves.toBeUndefined()
    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe('/api/tokens/id%2Fwith%20slash')
    expect(fetchMock.mock.calls.at(0)?.at(1)).toEqual({
      method: 'DELETE',
      credentials: 'same-origin',
    })
  })

  it.each([
    { name: 'list 401', call: () => fetchTokens(), message: SESSION_EXPIRED_MESSAGE },
    { name: 'create 401', call: () => createToken(), message: SESSION_EXPIRED_MESSAGE },
    { name: 'revoke 401', call: () => revokeToken('id'), message: SESSION_EXPIRED_MESSAGE },
  ])('reports $name as session expiry', async ({ call, message }) => {
    const fetchMock = vi.fn(async () => ({ ok: false, status: 401 }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(call()).rejects.toThrow(message)
  })

  it.each([
    { name: 'list 5xx', call: () => fetchTokens(), message: 'HTTP 503' },
    { name: 'create 5xx', call: () => createToken(), message: 'HTTP 503' },
    { name: 'revoke 5xx', call: () => revokeToken('id'), message: 'HTTP 503' },
  ])('reports $name with its status', async ({ call, message }) => {
    const fetchMock = vi.fn(async () => ({ ok: false, status: 503 }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(call()).rejects.toThrow(message)
  })

  it.each([
    { name: 'list 404', call: () => fetchTokens() },
    { name: 'create 404', call: () => createToken() },
  ])('reports $name with HTTP 404 instead of the revoke-only message', async ({ call }) => {
    const fetchMock = vi.fn(async () => ({ ok: false, status: 404 }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(call()).rejects.toThrow('HTTP 404')
  })

  it('reports a missing token on revoke 404', async () => {
    const fetchMock = vi.fn(async () => ({ ok: false, status: 404 }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(revokeToken('missing')).rejects.toThrow('未找到该令牌')
  })
})

describe('session transport', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  const session = {
    session_id: 'sess-1',
    node_id: 'node-a',
    agent_id: 'agent-a',
    created_at: 1000,
    updated_at: 2000,
  }

  it('lists sessions through /api/sessions with a same-origin read', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200, json: async () => ({ sessions: [session] }) }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(fetchSessions()).resolves.toEqual([session])
    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe('/api/sessions')
    expect(fetchMock.mock.calls.at(0)?.at(1)).toEqual({ credentials: 'same-origin' })
  })

  it('requests events after the last rendered seq and normalises every event', async () => {
    const fetchMock = vi.fn(async () => ({
      ok: true,
      status: 200,
      json: async () => ({
        events: [
          { seq: 7, kind: 'agent_message', text: 'hi' },
          {
            seq: 8,
            kind: 'tool_call',
            text: null,
            tool_call: {
              tool_call_id: 'call-1',
              title: 'read_file',
              input: '{}',
              state: 'completed',
              fd_started_at: 10,
            },
          },
        ],
      }),
    }))
    vi.stubGlobal('fetch', fetchMock)

    // A finished call without timestamps must not become a fake duration.
    const events = await fetchSessionEvents('sess/1', 6)
    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe('/api/sessions/sess%2F1/events?after=6')
    expect(events).toEqual([
      { seq: 7, kind: 'agent_message', text: 'hi', tool_call: null },
      {
        seq: 8,
        kind: 'tool_call',
        text: '',
        tool_call: {
          tool_call_id: 'call-1',
          title: 'read_file',
          input: '{}',
          state: 'completed',
          fd_started_at: 10,
        },
      },
    ])
  })

  it('defaults after to zero when the caller has rendered nothing yet', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200, json: async () => ({ events: [] }) }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(fetchSessionEvents('sess-1')).resolves.toEqual([])
    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe('/api/sessions/sess-1/events?after=0')
  })

  it.each([
    { name: 'events 401', call: () => fetchSessionEvents('sess-1'), message: SESSION_EXPIRED_MESSAGE },
    { name: 'events 404', call: () => fetchSessionEvents('missing'), message: '未找到该会话' },
    { name: 'events 5xx', call: () => fetchSessionEvents('sess-1'), message: 'HTTP 500' },
    { name: 'sessions 401', call: () => fetchSessions(), message: SESSION_EXPIRED_MESSAGE },
    { name: 'sessions 5xx', call: () => fetchSessions(), message: 'HTTP 500' },
  ])('reports $name with its own message', async ({ call, message }) => {
    const status = message === '未找到该会话' ? 404 : message === SESSION_EXPIRED_MESSAGE ? 401 : 500
    const fetchMock = vi.fn(async () => ({ ok: false, status }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(call()).rejects.toThrow(message)
  })

  it('treats an older Hub 404 as an empty session list', async () => {
    const fetchMock = vi.fn(async () => ({ ok: false, status: 404 }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(fetchSessions()).resolves.toEqual([])
    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe('/api/sessions')
  })

  it('creates a session from an agent id, node id and cwd', async () => {
    const fetchMock = vi.fn(async () => ({
      ok: true,
      status: 200,
      json: async () => ({ session_id: 'sess-2', accepted: true }),
    }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(createSession('agent-a', 'node-1', '/work')).resolves.toEqual({ session_id: 'sess-2', accepted: true })
    expectPostRequest(fetchMock, '/api/sessions', '{"agent_id":"agent-a","node_id":"node-1","cwd":"/work"}')
  })

  it('queues a prompt with the wire field name', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200, json: async () => ({ accepted: true }) }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(sendPrompt('sess/1', '继续')).resolves.toBeUndefined()
    expectPostRequest(fetchMock, '/api/sessions/sess%2F1/prompt', '{"text":"继续"}')
  })

  it('cancels the current turn without a body', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200, json: async () => ({ accepted: true }) }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(cancelSession('sess/1')).resolves.toBeUndefined()
    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe('/api/sessions/sess%2F1/cancel')
    const request = (fetchMock.mock.calls.at(0)?.at(1) ?? {}) as RequestInit
    expect(request.method).toBe('POST')
    expect(request.credentials).toBe('same-origin')
    expect(request.body).toBeUndefined()
  })

  it.each([
    { name: 'create 401', call: () => createSession('agent-a', 'node-1', '/work'), message: SESSION_EXPIRED_MESSAGE, status: 401 },
    { name: 'create 404', call: () => createSession('agent-a', 'node-1', '/work'), message: '未找到该 agent', status: 404 },
    { name: 'create 5xx', call: () => createSession('agent-a', 'node-1', '/work'), message: 'HTTP 500', status: 500 },
    { name: 'prompt 401', call: () => sendPrompt('sess-1', 'hi'), message: SESSION_EXPIRED_MESSAGE, status: 401 },
    { name: 'prompt 404', call: () => sendPrompt('sess-1', 'hi'), message: SESSION_NOT_FOUND_MESSAGE, status: 404 },
    { name: 'prompt 5xx', call: () => sendPrompt('sess-1', 'hi'), message: 'HTTP 500', status: 500 },
    { name: 'cancel 401', call: () => cancelSession('sess-1'), message: SESSION_EXPIRED_MESSAGE, status: 401 },
    { name: 'cancel 404', call: () => cancelSession('sess-1'), message: SESSION_NOT_FOUND_MESSAGE, status: 404 },
    { name: 'cancel 5xx', call: () => cancelSession('sess-1'), message: 'HTTP 500', status: 500 },
  ])('reports $name with its own message', async ({ call, message, status }) => {
    const fetchMock = vi.fn(async () => ({ ok: false, status }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(call()).rejects.toThrow(message)
  })
})

const stage1Project = {
  project_id: 'proj-1', name: '资料整理', shape: 'center', status: 'active',
  created_at: 1, archived_at: null,
}
const stage1Task = {
  task_id: 'task-1', project_id: 'proj-1', title: '整理账单', prompt: '整理',
  done_when_criteria: null, done_when_description: '账单归档', allowed_node_ids_json: '[]',
  allowed_agent_ids_json: '[]', needs_human_acceptance: true, state: 'pending',
  failure_reason: null, created_at: 1, updated_at: 1,
}
const stage1Execution = {
  execution_id: 'exec-1', task_id: 'task-1', project_id: 'proj-1', node_id: 'node-a',
  agent_id: 'dsh', state: 'queued', reason: null, output_json: null,
  created_at: 1, started_at: null, finished_at: null,
}
const stage1Binding = {
  binding_id: 'bind-1', project_id: 'proj-1', node_id: 'node-a', root_path: '/srv/project', created_at: 1,
}

describe('stage 1 transport', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('reads projects, bindings, tasks and executions with same-origin requests', async () => {
    const responses = [
      { projects: [stage1Project] },
      { bindings: [stage1Binding] },
      { tasks: [stage1Task] },
      { executions: [stage1Execution] },
    ]
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200, json: async () => responses.shift() }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(fetchProjects()).resolves.toEqual([stage1Project])
    await expect(fetchBindings('proj-1')).resolves.toEqual([stage1Binding])
    await expect(fetchTasks('proj-1')).resolves.toEqual([stage1Task])
    await expect(fetchExecutions('task-1')).resolves.toEqual([stage1Execution])

    expect(fetchMock.mock.calls.map((call) => call.at(0))).toEqual([
      '/api/projects',
      '/api/projects/proj-1/bindings',
      '/api/projects/proj-1/tasks',
      '/api/tasks/task-1/executions',
    ])
    for (const call of fetchMock.mock.calls) {
      expect((call.at(1) ?? {}) as RequestInit).toEqual({ credentials: 'same-origin' })
    }
  })

  it('posts project/task creation and action bodies with the Hub shape', async () => {
    const fetchMock = vi.fn(async () => ({
      ok: true, status: 200, json: async () => ({ execution_id: 'exec-new' }),
    }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(createProject({ name: '新项目', shape: 'mirror' })).resolves.toEqual({ execution_id: 'exec-new' })
    expectPostRequest(fetchMock, '/api/projects', JSON.stringify({ name: '新项目', shape: 'mirror' }))

    fetchMock.mockClear()
    await expect(assignTask('task-1')).resolves.toBe('exec-new')
    expectNoBodyPostRequest(fetchMock, '/api/tasks/task-1/assign')

    fetchMock.mockClear()
    await expect(retryTask('task-1')).resolves.toBe('exec-new')
    expectNoBodyPostRequest(fetchMock, '/api/tasks/task-1/retry')

    fetchMock.mockClear()
    await expect(createTask('proj-1', {
      title: '整理账单', prompt: '整理', done_when_description: '归档',
      allowed_node_ids: [], allowed_agent_ids: [],
    })).resolves.toEqual({ execution_id: 'exec-new' })
    expectPostRequest(fetchMock, '/api/projects/proj-1/tasks', JSON.stringify({
      title: '整理账单', prompt: '整理', done_when_description: '归档',
      allowed_node_ids: [], allowed_agent_ids: [],
    }))
  })

  it('surfaces a 409 Hub reason verbatim instead of hiding it behind the status', async () => {
    const fetchMock = vi.fn(async () => ({
      ok: false, status: HTTP_CONFLICT, json: async () => ({ error: '任务放置冲突，请先重试失败任务' }),
    }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(assignTask('task-1')).rejects.toThrow('任务放置冲突，请先重试失败任务')
  })

  it('maps a 401 to session expiry and a 404 to its own message', async () => {
    const fetchMock = vi.fn(async () => ({ ok: false, status: 401 }))
    vi.stubGlobal('fetch', fetchMock)
    await expect(fetchProjects()).rejects.toThrow(SESSION_EXPIRED_MESSAGE)

    fetchMock.mockImplementation(async () => ({ ok: false, status: 404 }))
    await expect(fetchTasks('proj-missing')).rejects.toThrow('未找到该项目')
  })

  it('maps write 401 to session expiry and reports non-404 reads with their status', async () => {
    const fetchMock = vi.fn(async () => ({ ok: false, status: 401 }))
    vi.stubGlobal('fetch', fetchMock)
    await expect(createProject({ name: '新项目', shape: 'center' })).rejects.toThrow(SESSION_EXPIRED_MESSAGE)

    fetchMock.mockImplementation(async () => ({ ok: false, status: 500 }))
    await expect(fetchProjects()).rejects.toThrow('HTTP 500')
  })
})
