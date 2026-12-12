import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import {
  AGENT_SESSIONS_UNSUPPORTED_MESSAGE,
  SESSION_IMPORT_UNSUPPORTED_MESSAGE,
  SESSION_EXPIRED_MESSAGE,
  type AgentView,
  type SessionView,
} from '../api'
import { agentFixture } from '../fixtures.test-helper'
import type * as actualApiModule from '../api'
import SessionImportDialog from './SessionImportDialog.vue'

type ApiModule = typeof actualApiModule

vi.mock('../api', async () => {
  const actual = await vi.importActual<ApiModule>('../api')
  return {
    ...actual,
    fetchAgentSessions: vi.fn(),
    fetchAgents: vi.fn(),
    fetchDevices: vi.fn(),
    fetchSessionEvents: vi.fn(),
    fetchSessions: vi.fn(),
    fetchTokens: vi.fn(),
    fetchProjects: vi.fn(),
    importSession: vi.fn(),
    login: vi.fn(),
    probeInitialized: vi.fn(),
  }
})

const api = await import('../api')
const actualApi = await vi.importActual<ApiModule>('../api')
const App = (await import('../App.vue')).default
type AppVm = {
  loadAgents: () => Promise<void>
  openImportDialog: () => Promise<void>
  confirmSessionImport: (sessionId: string) => Promise<void>
  agents: AgentView[]
  importSessions: { session_id: string, cwd: string }[]
  importError: string | undefined
}

const mockedFetchAgentSessions = vi.mocked(api.fetchAgentSessions)
const mockedFetchAgents = vi.mocked(api.fetchAgents)
const mockedFetchDevices = vi.mocked(api.fetchDevices)
const mockedFetchSessionEvents = vi.mocked(api.fetchSessionEvents)
const mockedFetchSessions = vi.mocked(api.fetchSessions)
const mockedFetchTokens = vi.mocked(api.fetchTokens)
const mockedFetchProjects = vi.mocked(api.fetchProjects)
const mockedImportSession = vi.mocked(api.importSession)
const mockedLogin = vi.mocked(api.login)
const mockedProbeInitialized = vi.mocked(api.probeInitialized)

function response(body: unknown, status = 200): Response {
  return {
    ok: status >= 200 && status < 300,
    status,
    json: async () => body,
  } as Response
}

function sessionView(sessionId: string): SessionView {
  return {
    session_id: sessionId,
    node_id: 'node-a',
    agent_id: 'dsh',
    created_at: 1,
    updated_at: 2,
  }
}

function readyAgent(capabilities: string[]): AgentView {
  return agentFixture({ capabilities })
}

describe('session import transport', () => {
  const fetchMock = vi.fn<(input: RequestInfo | URL, init?: RequestInit) => Promise<Response>>()

  beforeEach(() => {
    fetchMock.mockReset()
    vi.stubGlobal('fetch', fetchMock)
  })

  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('lists ACP session rows and keeps an empty list empty', async () => {
    fetchMock.mockResolvedValueOnce(response({ sessions: [{ session_id: 's1', cwd: '/work' }] }))
    await expect(actualApi.fetchAgentSessions('node/a', 'agent-1')).resolves.toEqual([
      { session_id: 's1', cwd: '/work' },
    ])
    expect(fetchMock).toHaveBeenCalledWith(
      '/api/agents/node%2Fa/agent-1/sessions',
      { credentials: 'same-origin' },
    )

    fetchMock.mockResolvedValueOnce(response({ sessions: [] }))
    await expect(actualApi.fetchAgentSessions('node-a', 'dsh')).resolves.toEqual([])
  })

  it('maps capability and auth failures on session listing to readable reasons', async () => {
    fetchMock.mockResolvedValueOnce(response({}, 400))
    await expect(actualApi.fetchAgentSessions('node-a', 'dsh')).rejects.toThrow(
      AGENT_SESSIONS_UNSUPPORTED_MESSAGE,
    )
    fetchMock.mockResolvedValueOnce(response({}, 500))
    await expect(actualApi.fetchAgentSessions('node-a', 'dsh')).rejects.toThrow('HTTP 500')
    fetchMock.mockResolvedValueOnce(response({ error: 'session list failed on node: session/list timed out' }, 500))
    await expect(actualApi.fetchAgentSessions('node-a', 'dsh')).rejects.toThrow(
      'session list failed on node: session/list timed out',
    )
    fetchMock.mockResolvedValueOnce({
      ...response({}, 500),
      json: async () => { throw new TypeError('malformed body') },
    })
    await expect(actualApi.fetchAgentSessions('node-a', 'dsh')).rejects.toThrow('HTTP 500')
    fetchMock.mockResolvedValueOnce(response({}, 401))
    await expect(actualApi.fetchAgentSessions('node-a', 'dsh')).rejects.toThrow(SESSION_EXPIRED_MESSAGE)
    fetchMock.mockResolvedValueOnce(response({}, 404))
    await expect(actualApi.fetchAgentSessions('node-a', 'dsh')).rejects.toThrow('未找到该 agent')
  })

  it('imports a session with and without an explicit cwd', async () => {
    fetchMock.mockResolvedValueOnce(response(sessionView('imported-1')))
    await expect(actualApi.importSession({
      node_id: 'node-a',
      agent_id: 'dsh',
      agent_session_id: 'ACP-1',
      cwd: '/work',
    })).resolves.toEqual(sessionView('imported-1'))
    expect(fetchMock).toHaveBeenCalledWith('/api/sessions/import', {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        node_id: 'node-a',
        agent_id: 'dsh',
        agent_session_id: 'ACP-1',
        cwd: '/work',
      }),
    })

    fetchMock.mockResolvedValueOnce(response(sessionView('imported-2')))
    await expect(actualApi.importSession({
      node_id: 'node-a',
      agent_id: 'dsh',
      agent_session_id: 'ACP-2',
    })).resolves.toEqual(sessionView('imported-2'))
    expect(fetchMock.mock.calls[1]?.[1]).toMatchObject({
      body: JSON.stringify({ node_id: 'node-a', agent_id: 'dsh', agent_session_id: 'ACP-2' }),
    })
  })

  it('maps capability and auth failures on import to readable reasons', async () => {
    fetchMock.mockResolvedValueOnce(response({}, 400))
    await expect(actualApi.importSession({
      node_id: 'node-a',
      agent_id: 'dsh',
      agent_session_id: 'ACP-1',
    })).rejects.toThrow(SESSION_IMPORT_UNSUPPORTED_MESSAGE)
    fetchMock.mockResolvedValueOnce(response({}, 500))
    await expect(actualApi.importSession({
      node_id: 'node-a',
      agent_id: 'dsh',
      agent_session_id: 'ACP-1',
    })).rejects.toThrow('HTTP 500')
    fetchMock.mockResolvedValueOnce(response({ error: 'session/resume decode failed: bad shape' }, 500))
    await expect(actualApi.importSession({
      node_id: 'node-a',
      agent_id: 'dsh',
      agent_session_id: 'ACP-1',
    })).rejects.toThrow('session/resume decode failed: bad shape')
    fetchMock.mockResolvedValueOnce({
      ...response({}, 500),
      json: async () => { throw new TypeError('malformed body') },
    })
    await expect(actualApi.importSession({
      node_id: 'node-a',
      agent_id: 'dsh',
      agent_session_id: 'ACP-1',
    })).rejects.toThrow('HTTP 500')
    fetchMock.mockResolvedValueOnce(response({}, 401))
    await expect(actualApi.importSession({
      node_id: 'node-a',
      agent_id: 'dsh',
      agent_session_id: 'ACP-1',
    })).rejects.toThrow(SESSION_EXPIRED_MESSAGE)
    fetchMock.mockResolvedValueOnce(response({}, 404))
    await expect(actualApi.importSession({
      node_id: 'node-a',
      agent_id: 'dsh',
      agent_session_id: 'ACP-1',
    })).rejects.toThrow('未找到该 agent')
  })

  it('projects optional trace fields without inventing values for older Hubs', async () => {
    fetchMock.mockResolvedValueOnce(response({
      events: [{
        seq: 3,
        kind: 'tool_call',
        text: null,
        tool_call: null,
        node_id: 'node-a',
        fd_started_at: 1_760_000_000_000,
        fd_finished_at: 1_760_000_000_350,
        payload_json: JSON.stringify({ tool: 'fs.read' }),
      }],
    }))
    await expect(actualApi.fetchSessionEvents('session-1', 2)).resolves.toEqual([{
      seq: 3,
      kind: 'tool_call',
      text: '',
      tool_call: null,
      node_id: 'node-a',
      fd_started_at: 1_760_000_000_000,
      fd_finished_at: 1_760_000_000_350,
      payload_json: JSON.stringify({ tool: 'fs.read' }),
    }])
    expect(fetchMock).toHaveBeenCalledWith(
      '/api/sessions/session-1/events?after=2',
      { credentials: 'same-origin' },
    )
  })
})

describe('SessionImportDialog', () => {
  beforeEach(() => {
    vi.stubGlobal('fetch', vi.fn())
  })

  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('renders nothing while closed', () => {
    const wrapper = mount(SessionImportDialog, {
      props: { open: false, sessions: [], loading: false },
    })
    expect(wrapper.find('[data-state="import-dialog"]').exists()).toBe(false)
    expect(fetch).not.toHaveBeenCalled()
  })

  it('lists sessions with their cwd and emits import for the chosen row', async () => {
    const wrapper = mount(SessionImportDialog, {
      props: {
        open: true,
        sessions: [
          { session_id: 'acp-1', cwd: '/work' },
          { session_id: 'acp-2', cwd: '' },
        ],
        loading: false,
      },
    })
    expect(wrapper.find('[data-field="agent-sessions"]').exists()).toBe(true)
    expect(wrapper.get('[data-session-id="acp-1"]').text()).toContain('/work')
    expect(wrapper.get('[data-session-id="acp-2"]').text()).toContain('—')
    await wrapper.get('[data-session-id="acp-1"] [data-action="import-session"]').trigger('click')
    expect(wrapper.emitted('import')).toEqual([['acp-1']])
    expect(fetch).not.toHaveBeenCalled()
  })

  it('shows loading, error, and empty states without issuing requests', async () => {
    const loading = mount(SessionImportDialog, {
      props: { open: true, sessions: [], loading: true },
    })
    expect(loading.get('[data-state="import-loading"]').text()).toBe('正在列出 agent 会话…')
    expect(loading.find('[data-action="import-session"]').exists()).toBe(false)

    const failed = mount(SessionImportDialog, {
      props: { open: true, sessions: [], loading: false, error: '读取 agent 会话失败：HTTP 500' },
    })
    expect(failed.get('[data-field="import-error"]').text()).toBe('读取 agent 会话失败：HTTP 500')

    const empty = mount(SessionImportDialog, {
      props: { open: true, sessions: [], loading: false },
    })
    expect(empty.get('[data-state="import-empty"]').text()).toContain('没有可导入')
    expect(fetch).not.toHaveBeenCalled()
  })

  it('closes from the button and Escape', async () => {
    const wrapper = mount(SessionImportDialog, {
      props: { open: true, sessions: [{ session_id: 'acp-1', cwd: '/work' }], loading: false },
    })
    await wrapper.get('[data-action="close-import"]').trigger('click')
    await wrapper.get('[data-state="import-dialog"]').trigger('keydown', { key: 'Escape' })
    expect(wrapper.emitted('close')).toHaveLength(2)
  })
})

describe('App session import integration', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    // Any API not explicitly mocked must not surface a 401 and bounce us to login.
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(response({ projects: [] })))
    mockedFetchAgentSessions.mockReset()
    mockedFetchAgents.mockReset()
    mockedFetchDevices.mockReset()
    mockedFetchSessionEvents.mockReset()
    mockedFetchSessions.mockReset()
    mockedFetchTokens.mockReset()
    mockedFetchProjects.mockReset()
    mockedImportSession.mockReset()
    mockedLogin.mockReset()
    mockedProbeInitialized.mockReset()
    mockedFetchAgentSessions.mockResolvedValue([])
    mockedFetchAgents.mockResolvedValue([])
    mockedFetchDevices.mockResolvedValue([])
    mockedFetchSessionEvents.mockResolvedValue([])
    mockedFetchSessions.mockResolvedValue([])
    mockedFetchTokens.mockResolvedValue([])
    mockedFetchProjects.mockResolvedValue([])
    mockedImportSession.mockResolvedValue(sessionView('imported-1'))
    mockedLogin.mockResolvedValue(undefined)
    mockedProbeInitialized.mockResolvedValue({ initialized: true, external_access: false } as never)
  })

  afterEach(() => {
    vi.useRealTimers()
    vi.unstubAllGlobals()
  })

  async function login(): Promise<VueWrapper> {
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('#fd-password').setValue('secret')
    await wrapper.get('#fd-login-form').trigger('submit')
    await flushPromises()
    return wrapper
  }

  async function selectAgent(wrapper: VueWrapper, capabilities: string[]): Promise<void> {
    mockedFetchSessions.mockResolvedValue([])
    mockedFetchAgents.mockResolvedValue([readyAgent(capabilities)])
    await (wrapper.vm as unknown as AppVm).loadAgents()
    await (wrapper.vm as unknown as { openNewConversation(): Promise<void> }).openNewConversation()
    await flushPromises()
    await wrapper.get('#fd-new-session-agent').setValue(
      JSON.stringify({ node_id: 'node-a', agent_id: 'dsh' }),
    )
  }

  it('hides the entry when the agent lacks list or resume capability', async () => {
    const wrapper = await login()
    await selectAgent(wrapper, ['session/resume'])
    expect(wrapper.find('[data-action="import-session"]').exists()).toBe(false)

    await wrapper.get('#fd-new-session-agent').setValue('')
    await wrapper.get('#fd-new-session-agent').setValue(
      JSON.stringify({ node_id: 'node-a', agent_id: 'dsh' }),
    )
    ;(wrapper.vm as unknown as AppVm).agents = [readyAgent(['session/list'])]
    await flushPromises()
    expect(wrapper.find('[data-action="import-session"]').exists()).toBe(false)
  })

  it('shows the entry for a capable agent and lists ACP sessions on open', async () => {
    const wrapper = await login()
    await selectAgent(wrapper, ['session/list', 'session/resume'])
    expect(wrapper.find('[data-action="import-session"]').exists()).toBe(true)

    mockedFetchAgentSessions.mockResolvedValueOnce([{ session_id: 'acp-1', cwd: '/work' }])
    await wrapper.get('[data-action="import-session"]').trigger('click')
    await flushPromises()
    expect(mockedFetchAgentSessions).toHaveBeenCalledWith('node-a', 'dsh')
    expect(wrapper.find('[data-state="import-dialog"]').exists()).toBe(true)
    expect(wrapper.get('[data-session-id="acp-1"]').text()).toContain('/work')
  })

  it('imports a chosen session, refreshes the conversation list, and opens it through the single polling path', async () => {
    const wrapper = await login()
    await selectAgent(wrapper, ['session/list', 'session/resume'])
    mockedFetchAgentSessions.mockResolvedValueOnce([{ session_id: 'acp-1', cwd: '/work' }])
    await wrapper.get('[data-action="import-session"]').trigger('click')
    await flushPromises()

    mockedFetchSessions.mockResolvedValue([sessionView('imported-1')])
    mockedFetchSessionEvents.mockResolvedValueOnce([])
    await wrapper.get('[data-session-id="acp-1"] [data-action="import-session"]').trigger('click')
    await flushPromises()

    expect(mockedImportSession).toHaveBeenCalledWith({
      node_id: 'node-a',
      agent_id: 'dsh',
      agent_session_id: 'acp-1',
      cwd: '/work',
    })
    expect(wrapper.find('[data-state="import-dialog"]').exists()).toBe(false)
    expect(mockedFetchSessions).toHaveBeenCalled()
    expect(mockedFetchSessionEvents).toHaveBeenCalledWith('imported-1', 0)
    expect(wrapper.get('[data-field="session-label"]').text()).toBe('dsh @ node-a')
  })

  it('keeps the dialog open with a readable error when import fails', async () => {
    const wrapper = await login()
    await selectAgent(wrapper, ['session/list', 'session/resume'])
    mockedFetchAgentSessions.mockResolvedValueOnce([{ session_id: 'acp-1', cwd: '/work' }])
    await wrapper.get('[data-action="import-session"]').trigger('click')
    await flushPromises()

    mockedImportSession.mockRejectedValueOnce(new Error('agent 不可用'))
    await wrapper.get('[data-session-id="acp-1"] [data-action="import-session"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-field="import-error"]').text()).toBe('导入失败：agent 不可用')
    expect(wrapper.find('[data-state="import-dialog"]').exists()).toBe(true)
  })

  it('surfaces listing failures and clears stale rows on close', async () => {
    const wrapper = await login()
    await selectAgent(wrapper, ['session/list', 'session/resume'])
    mockedFetchAgentSessions.mockRejectedValueOnce(new Error('HTTP 400'))
    await wrapper.get('[data-action="import-session"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-field="import-error"]').text()).toBe('读取 agent 会话失败：HTTP 400')

    await wrapper.get('[data-action="close-import"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-state="import-dialog"]').exists()).toBe(false)
    expect((wrapper.vm as unknown as AppVm).importSessions).toEqual([])
    expect((wrapper.vm as unknown as AppVm).importError).toBeUndefined()
  })

  it('ignores guarded imports when no target is selected', async () => {
    const wrapper = await login()
    await (wrapper.vm as unknown as AppVm).openImportDialog()
    await (wrapper.vm as unknown as AppVm).confirmSessionImport('acp-1')
    await flushPromises()
    expect(mockedFetchAgentSessions).not.toHaveBeenCalled()
    expect(mockedImportSession).not.toHaveBeenCalled()
  })

  it('omits cwd when the chosen ACP row is no longer listed', async () => {
    const wrapper = await login()
    await selectAgent(wrapper, ['session/list', 'session/resume'])
    mockedFetchAgentSessions.mockResolvedValueOnce([{ session_id: 'acp-1', cwd: '/work' }])
    await wrapper.get('[data-action="import-session"]').trigger('click')
    await flushPromises()

    await (wrapper.vm as unknown as AppVm).confirmSessionImport('acp-missing')
    await flushPromises()
    expect(mockedImportSession).toHaveBeenCalledWith({
      node_id: 'node-a',
      agent_id: 'dsh',
      agent_session_id: 'acp-missing',
      cwd: undefined,
    })
  })
})
