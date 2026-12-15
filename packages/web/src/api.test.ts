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
  archiveProject,
  fetchAgents,
  fetchBindings,
  fetchDevices,
  fetchHome,
  fetchExecutions,
  fetchProfiles,
  fetchProjects,
  fetchResources,
  fetchSessionEvents,
  fetchSessions,
  fetchTasks,
  fetchTokens,
  createProfile,
  createResource,
  deleteProfile,
  deleteResource,
  RESOURCE_KINDS,
  updateProfile,
  updateResource,
  promoteSession,
  demoteSession,
  fetchProjectRepo,
  createProjectRepo,
  deleteProjectRepo,
  fetchCredentials,
  createCredential,
  deleteCredential,
  requeueOutbox,
  fetchRemotes,
  createRemote,
  deleteRemote,
  fetchRemote,
  pushRemote,
  fetchOutbox,
  fetchTaskDiff,
  parseMaterialization,
  isKnownMaterializationState,
  retryTask,
  restoreProject,
  updateTaskAllowLists,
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

describe('fetchHome', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('returns the home buckets from /api/home', async () => {
    // Fields mirror http.rs HomeTaskView / api.ts HomeCardView exactly:
    // session_id, project_id, title, prompt, done_when_description,
    // needs_human_acceptance, state, updated_at — no invented fields.
    const home = {
      pending: [{
        session_id: 'sess-1', project_id: 'proj-1', title: '整理账单',
        prompt: '整理本月账单并归档', done_when_description: '账单已归档',
        needs_human_acceptance: true, state: 'pending',
        updated_at: 1_800_000_000_000,
      }],
      running: [],
      review: [],
      recent: [{
        session_id: 'sess-2', project_id: 'proj-1', title: '旧会话',
        prompt: '回顾上月账单', done_when_description: '已汇总',
        needs_human_acceptance: false, state: 'done',
        updated_at: 1_800_000_000_000,
      }],
    }
    const fetchMock = vi.fn(async () => ({
      ok: true, status: 200, json: async () => home,
    }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(fetchHome()).resolves.toEqual(home)
    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe('/api/home')
    expect((fetchMock.mock.calls.at(0)?.at(1) ?? {}) as RequestInit).toEqual({
      credentials: 'same-origin',
    })
  })

  it('maps home read failures to readable errors', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => ({ ok: false, status: 401 })))
    await expect(fetchHome()).rejects.toThrow(SESSION_EXPIRED_MESSAGE)

    vi.stubGlobal('fetch', vi.fn(async () => ({ ok: false, status: 404 })))
    await expect(fetchHome()).rejects.toThrow('未找到首页数据')

    vi.stubGlobal('fetch', vi.fn(async () => ({ ok: false, status: 500 })))
    await expect(fetchHome()).rejects.toThrow('HTTP 500')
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
        capabilities_json: '[]',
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

  it('rejects non-string capability entries instead of silently dropping them', async () => {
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

    await expect(fetchAgents()).rejects.toThrow('解析 agent capabilities 失败：capabilities 含非字符串条目')

    const notArrayMock = vi.fn(async () => ({
      ok: true,
      status: 200,
      json: async () => ({
        agents: [
          {
            ...payload.agents[0]!,
            scan_id: 'scan-5',
            state: AGENT_STATE_MISSING,
            capabilities_json: '"plain"',
          },
        ],
      }),
    }))
    vi.stubGlobal('fetch', notArrayMock)
    await expect(fetchAgents()).rejects.toThrow('解析 agent capabilities 失败：capabilities 不是数组')

    const unavailableMock = vi.fn(async () => ({
      ok: true,
      status: 200,
      json: async () => ({
        agents: [
          {
            ...payload.agents[0]!,
            scan_id: 'scan-6',
            state: AGENT_STATE_UNAVAILABLE,
            capabilities_json: '["session/list"]',
          },
        ],
      }),
    }))
    vi.stubGlobal('fetch', unavailableMock)
    const unavailable = await fetchAgents()
    expect(unavailable[0]?.state).toBe(AGENT_STATE_UNAVAILABLE)

    const malformedMock = vi.fn(async () => ({
      ok: true,
      status: 200,
      json: async () => ({
        agents: [
          {
            ...payload.agents[0]!,
            scan_id: 'scan-7',
            state: AGENT_STATE_MISSING,
            capabilities_json: 'not-json{',
          },
        ],
      }),
    }))
    vi.stubGlobal('fetch', malformedMock)
    await expect(fetchAgents()).rejects.toThrow('解析 agent capabilities 失败：capabilities 不是合法 JSON')

    const nonArrayMock = vi.fn(async () => ({
      ok: true,
      status: 200,
      json: async () => ({
        agents: [
          {
            ...payload.agents[0]!,
            scan_id: 'scan-8',
            state: AGENT_STATE_MISSING,
            capabilities_json: '{"session/list":true}',
          },
        ],
      }),
    }))
    vi.stubGlobal('fetch', nonArrayMock)
    await expect(fetchAgents()).rejects.toThrow('解析 agent capabilities 失败：capabilities 不是数组')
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

    await expect(createSession('agent-a', 'node-1', '/work', 'env-1')).resolves.toEqual({ session_id: 'sess-2', accepted: true })
    expect((fetchMock.mock.calls.at(1)?.at(1) as unknown as RequestInit).body).toBe('{"agent_id":"agent-a","node_id":"node-1","cwd":"/work","profile_id":"env-1"}')

    await expect(createSession('agent-a', 'node-1', '/work', '')).resolves.toEqual({ session_id: 'sess-2', accepted: true })
    expect((fetchMock.mock.calls.at(2)?.at(1) as unknown as RequestInit).body).toBe('{"agent_id":"agent-a","node_id":"node-1","cwd":"/work"}')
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
  project_id: 'proj-1', name: '资料整理', has_code: false, status: 'active',
  created_at: 1, archived_at: null,
}
const stage1Task = {
  task_id: 'task-1', project_id: 'proj-1', title: '整理账单', prompt: '整理',
  done_when_description: '账单归档', state: 'pending',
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

    await expect(createProject({ name: '新项目', has_code: true })).resolves.toEqual({ execution_id: 'exec-new' })
    expectPostRequest(fetchMock, '/api/projects', JSON.stringify({ name: '新项目', has_code: true }))

    fetchMock.mockClear()
    await expect(assignTask('task-1')).resolves.toBe('exec-new')
    expectNoBodyPostRequest(fetchMock, '/api/tasks/task-1/assign')

    fetchMock.mockClear()
    await expect(retryTask('task-1')).resolves.toBe('exec-new')
    expectNoBodyPostRequest(fetchMock, '/api/tasks/task-1/retry')

    fetchMock.mockClear()
    await expect(createTask('proj-1', {
      title: '整理账单', prompt: '整理', done_when_description: '归档',
    })).resolves.toEqual({ execution_id: 'exec-new' })
    expectPostRequest(fetchMock, '/api/projects/proj-1/tasks', JSON.stringify({
      title: '整理账单', prompt: '整理', done_when_description: '归档',
    }))

    // FD-03: a non-empty allow-list rides along inside the create body; an
    // omitted field stays absent (empty selection sends no key at all).
    fetchMock.mockClear()
    await expect(createTask('proj-1', {
      title: '整理账单', prompt: '整理', done_when_description: '归档',
      allowed_node_ids: ['node-a'], allowed_agent_ids: ['dsh'],
    })).resolves.toEqual({ execution_id: 'exec-new' })
    expectPostRequest(fetchMock, '/api/projects/proj-1/tasks', JSON.stringify({
      title: '整理账单', prompt: '整理', done_when_description: '归档',
      allowed_node_ids: ['node-a'], allowed_agent_ids: ['dsh'],
    }))
  })

  it('patches a pending task allow-list with the Hub PATCH shape', async () => {
    const fetchMock = vi.fn(async () => ({
      ok: true, status: 200, json: async () => ({ task_id: 'task-1' }),
    }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(updateTaskAllowLists('task-1', {
      allowed_node_ids: ['node-a'], allowed_agent_ids: ['dsh'],
    })).resolves.toEqual({ task_id: 'task-1' })
    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe('/api/tasks/task-1')
    const request = (fetchMock.mock.calls.at(0)?.at(1) ?? {}) as RequestInit
    expect(request.method).toBe('PATCH')
    expect(request.credentials).toBe('same-origin')
    expect(request.headers).toEqual({ 'Content-Type': 'application/json' })
    expect(request.body).toBe(JSON.stringify({ allowed_node_ids: ['node-a'], allowed_agent_ids: ['dsh'] }))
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
    await expect(createProject({ name: '新项目', has_code: false })).rejects.toThrow(SESSION_EXPIRED_MESSAGE)

    fetchMock.mockImplementation(async () => ({ ok: false, status: 500 }))
    await expect(fetchProjects()).rejects.toThrow('HTTP 500')
  })

  it('posts archive without a body and returns the archived projection', async () => {
    const archived = { ...stage1Project, status: 'archived', archived_at: 9 }
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200, json: async () => archived }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(archiveProject('proj/1')).resolves.toEqual(archived)
    expectNoBodyPostRequest(fetchMock, '/api/projects/proj%2F1/archive')
  })

  it('posts restore without a body and returns the active projection', async () => {
    const restored = { ...stage1Project, status: 'active', archived_at: null }
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200, json: async () => restored }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(restoreProject('proj/1')).resolves.toEqual(restored)
    expectNoBodyPostRequest(fetchMock, '/api/projects/proj%2F1/restore')
  })
})

describe('code area transport', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  const repo = {
    repo_id: 'repo-1', project_id: 'proj-1', storage_path: '/srv/repos/repo-1',
    default_branch: 'main', created_at: 1,
  }
  const remote = {
    remote_id: 'remote-1', repo_id: 'repo-1', name: 'origin', url: 'git@example.com:acme/widgets.git',
    policy: 'pull', is_push_default: false, is_pull_default: true,
    last_fetched_sha: null, divergence: null, suggestion: null, created_at: 1, updated_at: 1,
  }
  const credentialRow = {
    credential_id: 'cred-1', repo_id: 'repo-1', kind: 'token', username: 'acme-bot',
    fingerprint: 'ab12cd', created_at: 1,
  }
  const outboxRow = {
    outbox_id: 'outbox-1', kind: 'sync_remote', project_id: 'proj-1',
    session_id: null, execution_id: null, payload_json: '{}', state: 'pending',
    attempts: 0, last_error: null, next_attempt_at: null, idempotency_key: 'k1',
  }
  const diffRow = {
    diff_text: 'diff --git a/a b/a\n+hello\n', base_sha: 'base1', head_sha: 'head1',
    branch_name: 'fd/task-1', divergence: null,
  }

  it('reads repo, credentials, remotes, outbox and diff with same-origin requests', async () => {
    const responses = [repo, [credentialRow], [remote], [outboxRow], diffRow]
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200, json: async () => responses.shift() }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(fetchProjectRepo('proj-1')).resolves.toEqual(repo)
    await expect(fetchCredentials('proj-1')).resolves.toEqual([credentialRow])
    await expect(fetchRemotes('proj-1')).resolves.toEqual([remote])
    await expect(fetchOutbox('proj-1')).resolves.toEqual([outboxRow])
    await expect(fetchTaskDiff('proj-1', 'task-1')).resolves.toEqual(diffRow)

    expect(fetchMock.mock.calls.map((call) => call.at(0))).toEqual([
      '/api/projects/proj-1/repo',
      '/api/projects/proj-1/credentials',
      '/api/projects/proj-1/remotes',
      '/api/projects/proj-1/outbox',
      '/api/projects/proj-1/tasks/task-1/diff',
    ])
    for (const call of fetchMock.mock.calls) {
      expect((call.at(1) ?? {}) as RequestInit).toEqual({ credentials: 'same-origin' })
    }
  })

  it('maps a missing repo and a branchless task to their own messages', async () => {
    const fetchMock = vi.fn(async () => ({ ok: false, status: 404 }))
    vi.stubGlobal('fetch', fetchMock)
    await expect(fetchProjectRepo('proj-missing')).rejects.toThrow('仓库尚未创建')
    await expect(fetchTaskDiff('proj-1', 'task-1')).rejects.toThrow('任务没有代码分支')
  })

  it('posts repo creation with an empty body and returns the repo projection', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 201, json: async () => repo }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(createProjectRepo('proj-1')).resolves.toEqual(repo)
    expectPostRequest(fetchMock, '/api/projects/proj-1/repo', JSON.stringify({}))
  })

  it('deletes the repo and a remote with same-origin DELETE requests', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200 }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(deleteProjectRepo('proj-1')).resolves.toBeUndefined()
    await expect(deleteRemote('remote-1')).resolves.toBeUndefined()
    expect(fetchMock.mock.calls.map((call) => call.at(0))).toEqual([
      '/api/projects/proj-1/repo',
      '/api/remotes/remote-1',
    ])
    for (const call of fetchMock.mock.calls) {
      expect((call.at(1) ?? {}) as RequestInit).toEqual({ method: 'DELETE', credentials: 'same-origin' })
    }
  })

  it('deletes a credential with a same-origin DELETE request', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200 }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(deleteCredential('proj-1', 'cred-1')).resolves.toBeUndefined()
    expect(fetchMock.mock.calls.map((call) => call.at(0))).toEqual([
      '/api/projects/proj-1/credentials/cred-1',
    ])
    expect((fetchMock.mock.calls.at(0)?.at(1) ?? {}) as RequestInit).toEqual({
      method: 'DELETE',
      credentials: 'same-origin',
    })
  })

  it('requeues a failed outbox entry and returns the refreshed row', async () => {
    const queued = { ...outboxRow, state: 'pending' }
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200, json: async () => queued }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(requeueOutbox('proj-1', 'outbox-1')).resolves.toEqual(queued)
    expect(fetchMock.mock.calls.map((call) => call.at(0))).toEqual([
      '/api/projects/proj-1/outbox/outbox-1/retry',
    ])
    expect((fetchMock.mock.calls.at(0)?.at(1) ?? {}) as RequestInit).toEqual({
      method: 'POST',
      credentials: 'same-origin',
    })
  })

  it('maps a delete 401 to session expiry', async () => {
    const fetchMock = vi.fn(async () => ({ ok: false, status: 401 }))
    vi.stubGlobal('fetch', fetchMock)
    await expect(deleteProjectRepo('proj-1')).rejects.toThrow(SESSION_EXPIRED_MESSAGE)
    await expect(deleteRemote('remote-1')).rejects.toThrow(SESSION_EXPIRED_MESSAGE)
  })

  it('posts a credential and returns its metadata row', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 201, json: async () => credentialRow }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(createCredential('proj-1', { kind: 'token', username: 'acme-bot', secret: 's3cret' })).resolves.toEqual(credentialRow)
    expectPostRequest(fetchMock, '/api/projects/proj-1/credentials', JSON.stringify({ kind: 'token', username: 'acme-bot', secret: 's3cret' }))
  })

  it('posts a remote with its credential links and returns the remote row', async () => {
    const request = {
      name: 'origin', url: 'git@example.com:acme/widgets.git', policy: 'pull',
      is_push_default: false, is_pull_default: true, credential_ids: ['cred-1'],
    }
    const fetchMock = vi.fn(async () => ({ ok: true, status: 201, json: async () => remote }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(createRemote('proj-1', request)).resolves.toEqual(remote)
    expectPostRequest(fetchMock, '/api/projects/proj-1/remotes', JSON.stringify(request))
  })

  it('posts fetch without a body and push with branch and head', async () => {
    const queued = { outbox_id: 'outbox-9', state: 'pending' }
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200, json: async () => queued }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(fetchRemote('remote-1')).resolves.toEqual(queued)
    await expect(pushRemote('remote-1', 'fd/task-1', 'head1')).resolves.toEqual(queued)
    expectNoBodyPostRequest(fetchMock, '/api/remotes/remote-1/fetch')
    const pushCall = fetchMock.mock.calls.at(1)
    expect(pushCall?.at(0)).toBe('/api/remotes/remote-1/push')
    expect((pushCall?.at(1) ?? {}) as RequestInit).toEqual({
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ branch_name: 'fd/task-1', head_sha: 'head1' }),
    })
  })

  it('maps a write 401 to session expiry', async () => {
    const fetchMock = vi.fn(async () => ({ ok: false, status: 401 }))
    vi.stubGlobal('fetch', fetchMock)
    await expect(createProjectRepo('proj-1')).rejects.toThrow(SESSION_EXPIRED_MESSAGE)
    await expect(deleteProjectRepo('proj-1')).rejects.toThrow(SESSION_EXPIRED_MESSAGE)
  })

  it('encodes ids in every code-area path', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200, json: async () => repo }))
    vi.stubGlobal('fetch', fetchMock)

    await fetchProjectRepo('proj/a')
    await fetchTaskDiff('proj/a', 'task/a')
    await fetchRemote('remote/a')
    expect(fetchMock.mock.calls.map((call) => call.at(0))).toEqual([
      '/api/projects/proj%2Fa/repo',
      '/api/projects/proj%2Fa/tasks/task%2Fa/diff',
      '/api/remotes/remote%2Fa/fetch',
    ])
  })
})

describe('resource transport', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  const provider = {
    provider_id: 'prov-1', name: '主模型', kind: 'openai', base_url: 'https://api.example.com',
    default_model: 'gpt-5', credential: { fingerprint: 'sha256:abcdefabcdef' },
  }
  const mcp = {
    mcp_id: 'mcp-1', name: '文件系统', transport: 'stdio', command: 'mcp-fs',
    args_json: null, url: null, env_json: null, credential: null,
  }
  const skill = {
    skill_id: 'skill-1', name: '写作', description: '改写文档', files_json: '["SKILL.md"]',
    builtin: true, credential: null,
  }
  const config = {
    config_id: 'cfg-1', agent_kind: 'dsh', format: 'json', body: '{}', credential: null,
  }

  it('exposes the four closed resource kinds', () => {
    expect(RESOURCE_KINDS).toEqual(['provider', 'mcp', 'skill', 'config'])
  })

  it('tags each untagged wire row with its requested kind', async () => {
    const byKind: Record<string, typeof provider | typeof mcp | typeof skill | typeof config> = {
      provider, mcp, skill, config,
    }
    // Each endpoint returns only its own kind's rows; returning all four to
    // every kind is malformed input under the fail-loud parse.
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input)
      const kind = url.slice(url.lastIndexOf('/') + 1)
      return { ok: true, status: 200, json: async () => ({ resources: [byKind[kind]] }) }
    })
    vi.stubGlobal('fetch', fetchMock)

    await expect(fetchResources('provider')).resolves.toEqual([
      { kind: 'provider', view: provider },
    ])
    await expect(fetchResources('mcp')).resolves.toEqual([{ kind: 'mcp', view: mcp }])
    await expect(fetchResources('skill')).resolves.toEqual([{ kind: 'skill', view: skill }])
    await expect(fetchResources('config')).resolves.toEqual([{ kind: 'config', view: config }])
    expect(fetchMock.mock.calls.map((call) => call.at(0))).toEqual([
      '/api/resources/provider',
      '/api/resources/mcp',
      '/api/resources/skill',
      '/api/resources/config',
    ])
  })

  it('fails loud on malformed rows and maps 401/404 to readable errors', async () => {
    const fetchMock = vi.fn(async (): Promise<Response> => ({
      ok: true, status: 200, json: async () => ({ resources: [provider, {}, 42] }),
    }) as unknown as Response)
    vi.stubGlobal('fetch', fetchMock)
    await expect(fetchResources('provider')).rejects.toThrow('读取provider资源失败：响应含无法识别的条目')

    // A non-object row takes the parseResource null path and fails loud.
    fetchMock.mockImplementation(async () => ({
      ok: true, status: 200, json: async () => ({ resources: [null, provider] }),
    }) as unknown as Response)
    await expect(fetchResources('provider')).rejects.toThrow('读取provider资源失败：响应含无法识别的条目')

    fetchMock.mockImplementation(async () => ({ ok: false, status: 401, json: async () => ({}) }) as unknown as Response)
    await expect(fetchResources('provider')).rejects.toThrow(SESSION_EXPIRED_MESSAGE)
    fetchMock.mockImplementation(async () => ({ ok: false, status: 404, json: async () => ({}) }) as unknown as Response)
    await expect(fetchResources('mcp')).rejects.toThrow('未找到 MCP 资源')
  })

  it('fills readable defaults for recognisable rows with incomplete optional fields', async () => {
    const fetchMock = vi.fn(async (input: unknown) => {
      const url = String(input)
      const rows = url.endsWith('/provider')
        ? [{ provider_id: 'prov-min', credential: {} }]
        : url.endsWith('/mcp')
          ? [{ mcp_id: 'mcp-min', command: 7, args_json: '{"a":1}', env_json: false }]
          : url.endsWith('/skill')
            ? [{ skill_id: 'skill-min', builtin: 1 }]
            : [{ config_id: 'cfg-min', body: 0 }]
      return { ok: true, status: 200, json: async () => ({ resources: rows }) }
    })
    vi.stubGlobal('fetch', fetchMock)

    await expect(fetchResources('provider')).resolves.toEqual([{ kind: 'provider', view: {
      provider_id: 'prov-min', name: '', kind: '', base_url: '', default_model: null, credential: null,
    } }])
    await expect(fetchResources('mcp')).resolves.toEqual([{ kind: 'mcp', view: {
      mcp_id: 'mcp-min', name: '', transport: '', command: null, args_json: '{"a":1}',
      url: null, env_json: null, credential: null,
    } }])
    await expect(fetchResources('skill')).resolves.toEqual([{ kind: 'skill', view: {
      skill_id: 'skill-min', name: '', description: '', files_json: '', builtin: false, credential: null,
    } }])
    await expect(fetchResources('config')).resolves.toEqual([{ kind: 'config', view: {
      config_id: 'cfg-min', agent_kind: '', format: '', body: '', credential: null,
    } }])
  })

  it('posts creation bodies under the requested kind and tags the response', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 201, json: async () => provider }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(createResource({ kind: 'provider', request: {
      name: '主模型', kind: 'openai', base_url: 'https://api.example.com', default_model: 'gpt-5',
    } })).resolves.toEqual({ kind: 'provider', view: provider })
    expectPostRequest(fetchMock, '/api/resources/provider', JSON.stringify({
      name: '主模型', kind: 'openai', base_url: 'https://api.example.com', default_model: 'gpt-5',
    }))

    fetchMock.mockClear()
    // An MCP row is recognized only by its mcp_id; without one the tagged
    // response is unrecognizable and createResource must reject.
    fetchMock.mockImplementation(async () => ({ ok: true, status: 201, json: async () => ({ name: 'x', transport: 'stdio' }) }) as unknown as Response)
    await expect(createResource({ kind: 'mcp', request: { name: 'x', transport: 'stdio' } }))
      .rejects.toThrow('创建mcp资源后未返回可识别的资源数据')
  })

  it('deletes an encoded resource id and surfaces Hub errors', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200 }))
    vi.stubGlobal('fetch', fetchMock)
    await expect(deleteResource('skill', 'id/with slash')).resolves.toBeUndefined()
    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe('/api/resources/skill/id%2Fwith%20slash')
    expect((fetchMock.mock.calls.at(0)?.at(1) ?? {}) as unknown as RequestInit).toEqual({
      method: 'DELETE', credentials: 'same-origin',
    })

    fetchMock.mockImplementation(async () => ({ ok: false, status: 401, json: async () => ({}) }) as unknown as Response)
    await expect(deleteResource('skill', 'id')).rejects.toThrow(SESSION_EXPIRED_MESSAGE)
    fetchMock.mockImplementation(async () => ({ ok: false, status: 409, json: async () => ({ error: '资源被引用' }) }) as unknown as Response)
    await expect(deleteResource('mcp', 'id')).rejects.toThrow('资源被引用')
  })
})

describe('profile transport', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  const profile = {
    profile_id: 'prof-1', project_id: 'proj-1', name: '默认', agent_id: 'dsh',
    provider_id: 'prov-1', config_id: null, pre_actions_json: null,
    mcp_ids: ['mcp-1'], skill_ids: ['skill-1'], created_at: 1, updated_at: 2,
  }
  const path = '/api/projects/proj%2F1/profiles'

  it('lists profiles, fails loud on malformed rows, and maps errors', async () => {
    const badFetch = vi.fn(async () => ({ ok: true, status: 200, json: async () => ({ profiles: [profile, {}] }) }))
    vi.stubGlobal('fetch', badFetch)
    await expect(fetchProfiles('proj/1')).rejects.toThrow('读取环境档失败：响应含无法识别的条目')

    const fetchMock = vi.fn(async () => ({ ok: true, status: 200, json: async () => ({ profiles: [profile] }) }))
    vi.stubGlobal('fetch', fetchMock)
    await expect(fetchProfiles('proj/1')).resolves.toEqual([profile])
    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe(path)

    fetchMock.mockImplementation(async () => ({ ok: false, status: 401, json: async () => ({}) }) as unknown as Response)
    await expect(fetchProfiles('proj/1')).rejects.toThrow(SESSION_EXPIRED_MESSAGE)
    fetchMock.mockImplementation(async () => ({ ok: false, status: 404, json: async () => ({}) }) as unknown as Response)
    await expect(fetchProfiles('proj/1')).rejects.toThrow('未找到该项目')
  })

  it('rejects a profile row whose mcp_ids contain non-string entries', async () => {
    const row = {
      profile_id: 'prof-min', project_id: 9, name: null, agent_id: false,
      provider_id: 7, config_id: [], pre_actions_json: {},
      mcp_ids: ['mcp-keep', 3, null], skill_ids: 'not-an-array',
      created_at: 'bad', updated_at: null,
    }
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200, json: async () => ({ profiles: [row] }) }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(fetchProfiles('proj-min')).rejects.toThrow('解析环境档 mcp_ids失败：含非字符串条目')

    const badList = vi.fn(async () => ({ ok: true, status: 200, json: async () => ({ profiles: [{ ...profile, mcp_ids: 'not-an-array' }] }) }))
    vi.stubGlobal('fetch', badList)
    await expect(fetchProfiles('proj-min')).rejects.toThrow('解析环境档 mcp_ids失败：不是数组')
  })

  it('falls back to zero timestamps when a profile row omits them', async () => {
    const sparse = {
      profile_id: 'prof-min', project_id: 'proj-min', name: '精简',
      agent_id: 'dsh', provider_id: null, config_id: null,
      pre_actions_json: null, mcp_ids: [], skill_ids: [],
    }
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200, json: async () => ({ profiles: [sparse] }) }))
    vi.stubGlobal('fetch', fetchMock)

    await expect(fetchProfiles('proj-min')).resolves.toEqual([
      { ...sparse, created_at: 0, updated_at: 0 },
    ])
  })

  it('posts, puts and deletes profiles with encoded ids', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 201, json: async () => profile }))
    vi.stubGlobal('fetch', fetchMock)
    const request = { name: '默认', agent_id: 'dsh', provider_id: 'prov-1', mcp_ids: ['mcp-1'], skill_ids: ['skill-1'] }

    await expect(createProfile('proj/1', request)).resolves.toEqual(profile)
    expectPostRequest(fetchMock, path, JSON.stringify(request))

    fetchMock.mockClear()
    fetchMock.mockImplementation(async () => ({ ok: true, status: 200, json: async () => profile }))
    await expect(updateProfile('proj/1', 'prof/1', request)).resolves.toEqual(profile)
    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe(`${path}/prof%2F1`)
    expect(((fetchMock.mock.calls.at(0)?.at(1) ?? {}) as unknown as RequestInit).method).toBe('PUT')

    fetchMock.mockClear()
    fetchMock.mockImplementation(async () => ({ ok: true, status: 200 }) as unknown as Response)
    await expect(deleteProfile('proj/1', 'prof/1')).resolves.toBeUndefined()
    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe(`${path}/prof%2F1`)
    expect((fetchMock.mock.calls.at(0)?.at(1) ?? {}) as unknown as RequestInit).toEqual({
      method: 'DELETE', credentials: 'same-origin',
    })
  })

  it('reports unrecognisable create/update results and read failures', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 201, json: async () => ({}) }))
    vi.stubGlobal('fetch', fetchMock)
    await expect(createProfile('proj-1', { name: 'x', agent_id: 'dsh' }))
      .rejects.toThrow('创建环境档后未返回可识别的环境档数据')
    await expect(updateProfile('proj-1', 'prof-1', { name: 'x', agent_id: 'dsh' }))
      .rejects.toThrow('更新环境档后未返回可识别的环境档数据')

    fetchMock.mockImplementation(async () => ({ ok: false, status: 401, json: async () => ({}) }) as unknown as Response)
    await expect(deleteProfile('proj-1', 'prof-1')).rejects.toThrow(SESSION_EXPIRED_MESSAGE)
    fetchMock.mockImplementation(async () => ({ ok: false, status: 409, json: async () => ({ error: '环境档已被会话引用，不能删除' }) }) as unknown as Response)
    await expect(deleteProfile('proj-1', 'prof-1')).rejects.toThrow('环境档已被会话引用，不能删除')
  })
})

describe('resource update, session promote/demote, materialization parse', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('PUTs updateResource with the edited body and parses the projection', async () => {
    const row = { provider_id: 'prov-1', name: 'P', kind: 'openai', base_url: 'https://x', default_model: null, credential: { fingerprint: 'fp-new' } }
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200, json: async () => row }))
    vi.stubGlobal('fetch', fetchMock)
    const body = { name: 'P', kind: 'openai', base_url: 'https://x', secret: 'sk-new' }
    await expect(updateResource('provider', 'prov/1', body)).resolves.toEqual({ kind: 'provider', view: row })
    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe('/api/resources/provider/prov%2F1')
    const init = (fetchMock.mock.calls.at(0)?.at(1) ?? {}) as unknown as RequestInit
    expect(init.method).toBe('PUT')
    expect(init.body).toBe(JSON.stringify(body))
  })

  it('maps updateResource 401 and unrecognisable payloads to explicit errors', async () => {
    const fetchMock = vi.fn(async () => ({ ok: false, status: 401, json: async () => ({}) }))
    vi.stubGlobal('fetch', fetchMock)
    await expect(updateResource('mcp', 'mcp-1', { name: 'x' })).rejects.toThrow(SESSION_EXPIRED_MESSAGE)
    fetchMock.mockImplementation(async () => ({ ok: true, status: 200, json: async () => ({}) }))
    await expect(updateResource('mcp', 'mcp-1', { name: 'x' })).rejects.toThrow('更新mcp资源后未返回可识别的资源数据')
  })

  it('posts promote and demote with encoded session ids', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200, json: async () => ({}) }))
    vi.stubGlobal('fetch', fetchMock)
    await expect(promoteSession('sess/1', { done_when_description: '做完即止', needs_human_acceptance: true })).resolves.toBeUndefined()
    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe('/api/sessions/sess%2F1/promote')
    const init = (fetchMock.mock.calls.at(0)?.at(1) ?? {}) as unknown as RequestInit
    expect(init.method).toBe('POST')
    expect(init.body).toBe(JSON.stringify({ done_when_description: '做完即止', needs_human_acceptance: true }))
    fetchMock.mockClear()
    await expect(demoteSession('sess/1')).resolves.toBeUndefined()
    expect(fetchMock.mock.calls.at(0)?.at(0)).toBe('/api/sessions/sess%2F1/demote')
  })

  it('surfaces promote/demote hub failures instead of swallowing them', async () => {
    const fetchMock = vi.fn(async () => ({ ok: false, status: 400, json: async () => ({ error: '验收标准必填' }) }))
    vi.stubGlobal('fetch', fetchMock)
    await expect(promoteSession('s-1', { done_when_description: '' })).rejects.toThrow('验收标准必填')
    fetchMock.mockImplementation(async () => ({ ok: false, status: 409, json: async () => ({ error: '仅待验收任务可退回' }) }))
    await expect(demoteSession('s-1')).rejects.toThrow('仅待验收任务可退回')
  })

  it('rejects a null resource list instead of silently filtering it away', async () => {
    const fetchMock = vi.fn(async () => ({ ok: true, status: 200, json: async () => ({ resources: null }) }))
    vi.stubGlobal('fetch', fetchMock)
    await expect(fetchResources('provider')).rejects.toThrow('读取provider资源失败：响应缺少资源列表')
  })

  it('maps updateResource non-401 failures and promote 401 to explicit errors', async () => {
    const fetchMock = vi.fn(async () => ({ ok: false, status: 500, json: async () => ({ error: '更新被拒' }) }))
    vi.stubGlobal('fetch', fetchMock)
    await expect(updateResource('provider', 'prov-1', { name: 'x' })).rejects.toThrow('更新被拒')

    fetchMock.mockImplementation(async () => ({ ok: false, status: 401, json: async () => ({ error: '未登录' }) }))
    await expect(promoteSession('s-1', { done_when_description: '做完' })).rejects.toThrow(SESSION_EXPIRED_MESSAGE)

    // A non-record JSON body cannot carry materialization facts.
    expect(parseMaterialization(JSON.stringify('just-a-string'))).toEqual({ state: null, message: null })
    expect(parseMaterialization('')).toEqual({ state: null, message: null })
  })

  it('parses materialization facts and flags unknown states', () => {
    expect(parseMaterialization(null)).toEqual({ state: null, message: null })
    expect(parseMaterialization('not json')).toEqual({ state: null, message: null })
    expect(parseMaterialization(JSON.stringify({ text: 'hi' }))).toEqual({ state: null, message: null })
    const known = JSON.stringify({ fd_materialization_state: '不支持', fd_materialization_message: '该 agent 未声明配置约定，未物化' })
    expect(parseMaterialization(known)).toEqual({ state: '不支持', message: '该 agent 未声明配置约定，未物化' })
    expect(isKnownMaterializationState('不支持')).toBe(true)
    expect(isKnownMaterializationState('怪状态')).toBe(false)
    expect(isKnownMaterializationState(null)).toBe(false)
    expect(parseMaterialization(JSON.stringify({ fd_materialization_state: '怪状态' }))).toEqual({ state: '怪状态', message: null })
  })
})
