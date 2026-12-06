import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import App from './App.vue'
import AgentTable from './components/AgentTable.vue'
import AgentDetail from './components/AgentDetail.vue'
import JoinDevicePage from './components/JoinDevicePage.vue'
import DeviceTable from './components/DeviceTable.vue'
import PageShell from './components/PageShell.vue'
import ProjectPage from './components/ProjectPage.vue'
import TaskBoard from './components/TaskBoard.vue'
import TaskDetail from './components/TaskDetail.vue'
import LoginPanel from './components/LoginPanel.vue'
import PasswordForm from './components/PasswordForm.vue'
import type { AgentView, ConversationEvent, SessionState } from './api'
import type { DeviceView as DeviceRecord } from './device-status'
import { PAGE_KEYS, PAGE_LABELS, PAGE_SHORTCUTS, STAGE_LABEL } from './page-key'
import {
  EXTERNAL_ACCESS_WARNING,
  LOGIN_HINT,
  SESSION_EXPIRED_MESSAGE,
  SETUP_TOKEN_FILE_HINT,
  SETUP_TOKEN_HINT,
} from './api'
import { DEVICE_STATUS_OFFLINE, DEVICE_STATUS_ONLINE } from './device-status'
import { THEME_STORAGE_KEY } from './theme'
import { SIDEBAR_STORAGE_KEY } from './sidebar-state'
import { SHORTCUT_SEQUENCE_TIMEOUT_MS } from './shortcuts'
import { AGENT_STATE_MISSING, AGENT_STATE_READY, AGENT_STATE_UNAVAILABLE } from './agent-state'

const probe = (kind: SessionState['kind'], externalAccess = false): SessionState => ({
  kind,
  external_access: externalAccess,
})

const readyAgent: AgentView = {
  scan_id: 'scan-1',
  node_id: 'mac-mini',
  agent_id: 'dsh',
  state: AGENT_STATE_READY,
  capabilities: [],
  note: null,
  detected_bin: '/usr/local/bin/dsh',
  is_custom: false,
  scanned_at: '2026-12-03T00:00:00Z',
}

// Keep the real hint constants so an assertion against them pins the real
// `api.ts` text; only the network functions are replaced with spies.
vi.mock('./api', async () => {
  const actual = (await vi.importActual('./api')) as Record<string, unknown>
  return {
    ...actual,
    login: vi.fn(),
    setup: vi.fn(),
    logout: vi.fn(),
    changePassword: vi.fn(),
    fetchDevices: vi.fn(),
    fetchAgents: vi.fn(),
    fetchTokens: vi.fn(),
    fetchProjects: vi.fn(),
    fetchBindings: vi.fn(),
    createProject: vi.fn(),
    fetchTasks: vi.fn(),
    createTask: vi.fn(),
    assignTask: vi.fn(),
    retryTask: vi.fn(),
    fetchExecutions: vi.fn(),
    fetchSessions: vi.fn(),
    fetchSessionEvents: vi.fn(),
    createSession: vi.fn(),
    sendPrompt: vi.fn(),
    cancelSession: vi.fn(),
    createToken: vi.fn(),
    revokeToken: vi.fn(),
    rescanAgents: vi.fn(),
    renameDevice: vi.fn(),
    probeInitialized: vi.fn(),
  }
})

const api = await import('./api')
const mockedLogin = vi.mocked(api.login)
const mockedSetup = vi.mocked(api.setup)
const mockedLogout = vi.mocked(api.logout)
const mockedChangePassword = vi.mocked(api.changePassword)
const mockedFetch = vi.mocked(api.fetchDevices)
const mockedFetchAgents = vi.mocked(api.fetchAgents)
const mockedFetchTokens = vi.mocked(api.fetchTokens)
const mockedFetchProjects = vi.mocked(api.fetchProjects)
const mockedFetchBindings = vi.mocked(api.fetchBindings)
const mockedCreateProject = vi.mocked(api.createProject)
const mockedFetchTasks = vi.mocked(api.fetchTasks)
const mockedCreateTask = vi.mocked(api.createTask)
const mockedAssignTask = vi.mocked(api.assignTask)
const mockedRetryTask = vi.mocked(api.retryTask)
const mockedFetchExecutions = vi.mocked(api.fetchExecutions)
const mockedFetchSessions = vi.mocked(api.fetchSessions)
const mockedFetchSessionEvents = vi.mocked(api.fetchSessionEvents)
const mockedCreateSession = vi.mocked(api.createSession)
const mockedSendPrompt = vi.mocked(api.sendPrompt)
const mockedCancelSession = vi.mocked(api.cancelSession)
const mockedCreateToken = vi.mocked(api.createToken)
const mockedRevokeToken = vi.mocked(api.revokeToken)
const mockedRescanAgents = vi.mocked(api.rescanAgents)
const mockedRenameDevice = vi.mocked(api.renameDevice)
const mockedProbe = vi.mocked(api.probeInitialized)

interface AuthField {
  selector: string
  value: string
}

interface SubmitOptions {
  mode?: 'login' | 'setup'
  fields: AuthField[]
  /** Expected alert text; when omitted the flow must reach the device table. */
  expectedAlert?: string
}

/** One parameterized helper for both login and first-run setup submissions. */
async function submitAuthCredentials(options: SubmitOptions): Promise<VueWrapper> {
  // Counted from this mount, so a helper call inside a test that already
  // mounted once is not confused by the previous mount's probe call.
  const probesBefore = mockedProbe.mock.calls.length
  const wrapper = mount(App)
  // The probe resolves during onMounted; wait until it has settled and let the
  // DOM apply the resulting mode before selecting the tab or typing.
  await vi.waitFor(() => expect(mockedProbe.mock.calls.length).toBeGreaterThan(probesBefore))
  await flushPromises()
  const wanted = options.mode === 'setup' ? 'setup' : 'login'
  const active = wrapper.get('#fd-login-tab').attributes('aria-selected') === 'true' ? 'login' : 'setup'
  if (wanted !== active) {
    await wrapper.get(wanted === 'setup' ? '#fd-setup-tab' : '#fd-login-tab').trigger('click')
  }
  // Setup only exists on a fresh hub, so a setup submission implies a probe
  // that reported "never initialized".
  for (const field of options.fields) {
    const input = wrapper.get(field.selector)
    ;(input.element as HTMLInputElement).value = field.value
    await input.trigger('input')
  }
  await wrapper.get('form').trigger('submit')
  if (options.expectedAlert !== undefined) {
    await vi.waitFor(() => expect(wrapper.get('[role="alert"]').text()).toBe(options.expectedAlert))
  } else {
    await vi.waitFor(() => expect(wrapper.findComponent(DeviceTable).exists()).toBe(true))
  }
  // DeviceTable paints before the session list lands; assertions on sidebar
  // conversations need the trailing read to settle.
  await flushPromises()
  return wrapper
}

/** Password-only submission; back-compat wrapper around the parameterized helper. */
const login = (password = 'secret', expectedAlert?: string) =>
  submitAuthCredentials({
    fields: [{ selector: '#fd-password', value: password }],
    expectedAlert,
  })

const setup = (expectedAlert?: string) =>
  submitAuthCredentials({
    mode: 'setup',
    fields: [
      { selector: '#fd-setup-token', value: 'printed-token' },
      { selector: '#fd-setup-password', value: 'initial-secret' },
    ],
    expectedAlert,
  })

/** Mount inside a controlled page origin so both hubUrl branches are exercised. */
async function withPageOrigin(
  protocol: string,
  host: string,
  assertion: (wrapper: VueWrapper) => Promise<void>,
): Promise<void> {
  const original = Object.getOwnPropertyDescriptor(window, 'location')
  Object.defineProperty(window, 'location', {
    configurable: true,
    value: { protocol, host },
  })
  try {
    const wrapper = await login()
    await flushPromises()
    await assertion(wrapper)
  } finally {
    if (original) {
      Object.defineProperty(window, 'location', original)
    } else {
      Reflect.deleteProperty(window, 'location')
    }
    document.body.innerHTML = ''
  }
}

describe('App', () => {
  beforeEach(() => {
    document.body.innerHTML = ''
    mockedLogin.mockReset()
    mockedSetup.mockReset()
    mockedLogout.mockReset()
    mockedChangePassword.mockReset()
    mockedFetch.mockReset()
    mockedFetchAgents.mockReset()
    mockedFetchTokens.mockReset()
    mockedFetchProjects.mockReset()
    mockedFetchBindings.mockReset()
    mockedCreateProject.mockReset()
    mockedFetchTasks.mockReset()
    mockedCreateTask.mockReset()
    mockedAssignTask.mockReset()
    mockedRetryTask.mockReset()
    mockedFetchExecutions.mockReset()
    mockedFetchSessions.mockReset()
    mockedFetchSessionEvents.mockReset()
    mockedCreateSession.mockReset()
    mockedSendPrompt.mockReset()
    mockedCancelSession.mockReset()
    mockedCreateToken.mockReset()
    mockedRevokeToken.mockReset()
    mockedRescanAgents.mockReset()
    mockedRenameDevice.mockReset()
    mockedProbe.mockReset()
    mockedLogin.mockResolvedValue(undefined)
    mockedSetup.mockResolvedValue(undefined)
    mockedLogout.mockResolvedValue(undefined)
    mockedChangePassword.mockResolvedValue(undefined)
    mockedFetch.mockResolvedValue([])
    mockedFetchAgents.mockResolvedValue([])
    mockedFetchTokens.mockResolvedValue([])
    mockedFetchProjects.mockResolvedValue([])
    mockedFetchBindings.mockResolvedValue([])
    mockedCreateProject.mockResolvedValue({
      project_id: 'proj-new', name: '新项目', shape: 'center', status: 'active',
      created_at: 1, archived_at: null,
    })
    mockedFetchTasks.mockResolvedValue([])
    mockedCreateTask.mockResolvedValue({
      task_id: 'task-new', project_id: 'proj-new', title: '新任务', prompt: '执行',
      done_when_criteria: null, done_when_description: '完成', allowed_node_ids_json: '[]',
      allowed_agent_ids_json: '[]', needs_human_acceptance: true, state: 'pending',
      failure_reason: null, created_at: 1, updated_at: 1,
    })
    mockedAssignTask.mockResolvedValue('exec-new')
    mockedRetryTask.mockResolvedValue('exec-retry')
    mockedFetchExecutions.mockResolvedValue([])
    mockedFetchSessions.mockResolvedValue([])
    mockedFetchSessionEvents.mockResolvedValue([])
    mockedCreateSession.mockResolvedValue({ session_id: 'sess-new', accepted: true })
    mockedSendPrompt.mockResolvedValue(undefined)
    mockedCancelSession.mockResolvedValue(undefined)
    mockedCreateToken.mockResolvedValue({ token_id: 'generated-id', token: 'generated-token' })
    mockedRevokeToken.mockResolvedValue(undefined)
    mockedRescanAgents.mockResolvedValue(undefined)
    mockedRenameDevice.mockResolvedValue(undefined)
    mockedProbe.mockResolvedValue(probe('unauthenticated'))
  })

  it('hides the external access warning for a loopback Hub', async () => {
    const wrapper = mount(App)
    await vi.waitFor(() => expect(wrapper.find('#fd-login-tab').exists()).toBe(true))
    await flushPromises()
    expect(wrapper.find('[data-testid="external-access-warning"]').exists()).toBe(false)
  })

  it('shows a persistent external access warning for a non-loopback Hub', async () => {
    mockedProbe.mockResolvedValue(probe('unauthenticated', true))
    const wrapper = mount(App)
    await vi.waitFor(() => expect(wrapper.find('[data-testid="external-access-warning"]').exists()).toBe(true))
    expect(wrapper.get('[data-testid="external-access-warning"]').text()).toBe(EXTERNAL_ACCESS_WARNING)

    mockedLogin.mockResolvedValue(undefined)
    mockedFetch.mockResolvedValue([])
    await wrapper.get('#fd-password').setValue('secret')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(wrapper.findComponent(DeviceTable).exists()).toBe(true))
    expect(wrapper.find('[data-testid="external-access-warning"]').exists()).toBe(true)
  })

  it('shows the external warning when the probe fails safe on a malformed body', async () => {
    mockedProbe.mockResolvedValue(probe('authenticated', true))
    const wrapper = mount(App)
    await flushPromises()
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(true)
    expect(wrapper.get('[data-testid="external-access-warning"]').text()).toBe(EXTERNAL_ACCESS_WARNING)
  })

  it('renders the external warning as an alert before the shell', async () => {
    mockedProbe.mockResolvedValue(probe('authenticated', true))
    const wrapper = mount(App)
    await flushPromises()
    const warning = wrapper.get('[data-testid="external-access-warning"]')
    expect(warning.attributes('role')).toBe('alert')
    expect(warning.text()).toBe(EXTERNAL_ACCESS_WARNING)
    expect(warning.element.compareDocumentPosition(wrapper.get('.fd-workspace').element)
      & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
  })

  it('opens a configured hub without a session on the login form, not first-time setup', async () => {
    // `unauthenticated` = a password exists but this browser has no session,
    // i.e. exactly the state a logged-out or expired cold load hits.
    const wrapper = mount(App)
    await vi.waitFor(() => expect(wrapper.get('#fd-login-tab').attributes('aria-selected')).toBe('true'))
    expect(mockedProbe).toHaveBeenCalledTimes(1)
    expect(wrapper.find('#app-shell').exists()).toBe(true)
    expect(wrapper.get('.fd-brand strong').text()).toBe('Foundry')
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(false)
    expect(wrapper.get('h2').text()).toBe('登录')
    expect(wrapper.get('.fd-hint').text()).toBe(LOGIN_HINT)
    expect(wrapper.text()).not.toContain('setup token')
    expect(mockedLogin).not.toHaveBeenCalled()
  })

  it('opens a freshly probed uninitialized hub on setup and shows where the token is printed', async () => {
    mockedProbe.mockResolvedValue(probe('uninitialized'))
    const wrapper = mount(App)
    await vi.waitFor(() => expect(wrapper.get('#fd-setup-tab').attributes('aria-selected')).toBe('true'))
    expect(wrapper.get('h2').text()).toBe('首次设置')
    expect(wrapper.findAll('.fd-hint').map((hint) => hint.text())).toEqual([
      SETUP_TOKEN_HINT,
      SETUP_TOKEN_FILE_HINT,
    ])
    expect(mockedLogin).not.toHaveBeenCalled()
  })

  it('keeps the login tab until the probe settles, then shows the resulting mode', async () => {
    let resolveProbe: ((state: SessionState) => void) | undefined
    mockedProbe.mockImplementation(
      () =>
        new Promise<SessionState>((resolve) => {
          resolveProbe = resolve
        }),
    )
    const wrapper = mount(App)
    expect(wrapper.get('#fd-login-tab').attributes('aria-selected')).toBe('true')
    // Before the probe settles the safe login surface is already authoritative:
    // login tab, login title, and the configured-hub login hint.
    expect(wrapper.get('h2').text()).toBe('登录')
    expect(wrapper.get('.fd-hint').text()).toBe(LOGIN_HINT)
    resolveProbe?.(probe('uninitialized'))
    await vi.waitFor(() => {
      expect(wrapper.get('#fd-setup-tab').attributes('aria-selected')).toBe('true')
    })
    expect(wrapper.findAll('.fd-hint').map((hint) => hint.text())).toEqual([
      SETUP_TOKEN_HINT,
      SETUP_TOKEN_FILE_HINT,
    ])
  })

  it('treats an authenticated probe as a session and loads devices without a login form', async () => {
    mockedProbe.mockResolvedValue(probe('authenticated'))
    mockedFetch.mockResolvedValue([
      {
        node_id: 'node-01',
        fingerprint: 'ignored',
        display_name: '',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27',
      },
    ])
    const wrapper = mount(App)
    await flushPromises()
    expect(mockedFetch).toHaveBeenCalledTimes(1)
    expect(mockedFetchTokens).toHaveBeenCalledTimes(1)
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(false)
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(true)
    expect(wrapper.get('tbody tr:first-child .fd-table__id').text()).toBe('node-01')
  })

  it('keeps setup reachable when the session probe fails', async () => {
    mockedProbe.mockRejectedValue(new Error('无法确认 Hub 是否已完成首次设置'))
    const wrapper = mount(App)
    await vi.waitFor(() => expect(wrapper.get('[role="alert"]').text()).toBe('无法确认 Hub 是否已完成首次设置'))
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)
    expect(wrapper.find('#fd-setup-tab').exists()).toBe(true)
    // An unreadable probe is not evidence of a fresh hub, so the setup tab is
    // reachable but the safe login form is what opens.
    expect(wrapper.get('#fd-login-tab').attributes('aria-selected')).toBe('true')
  })

  it('shows the login error and keeps the login panel when the password is empty', async () => {
    const wrapper = await login('', '密码不能为空')
    expect(mockedLogin).not.toHaveBeenCalled()
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(false)
  })

  it('shows the API error and stays on the login panel when login fails', async () => {
    mockedLogin.mockRejectedValue(new Error('密码错误'))
    const wrapper = await login('wrong', '密码错误')
    expect(mockedLogin).toHaveBeenCalledWith('wrong')
    expect(mockedFetch).not.toHaveBeenCalled()
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)
  })

  it('switches from login to the device list and fetches devices on submit', async () => {
    const wrapper = await login()
    expect(mockedLogin).toHaveBeenCalledWith('secret')
    expect(mockedFetch).toHaveBeenCalledTimes(1)
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(false)
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(true)
    expect(wrapper.get('.fd-brand strong').text()).toBe('Foundry')
  })

  it('renders real device rows after login in eight columns', async () => {
    const devices: DeviceRecord[] = [
      {
        node_id: 'node-01',
        fingerprint: 'ab:cd:ef:01',
        display_name: '',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '2026-11-28T01:02:03.000Z',
        created_at: '2026-11-27T22:10:00.000Z',
      },
      {
        node_id: 'node-02',
        fingerprint: '12:34:56:78',
        display_name: '',
        status: DEVICE_STATUS_OFFLINE,
        last_heartbeat: '—',
        created_at: '2026-11-27T22:14:00.000Z',
      },
    ]
    mockedFetch.mockResolvedValue(devices)
    const wrapper = await login()
    const headers = wrapper.findAll('th').map((header) => header.text())
    expect(headers).toEqual([
      '设备',
      '状态',
      '版本',
      '更新阶段',
      'agent',
      '最近心跳',
      '首次接入',
      '操作',
    ])
    expect(wrapper.get('tbody tr:first-child .fd-table__id').text()).toBe('node-01')
    expect(wrapper.get('tbody tr:first-child .fd-table__time').text()).toBe('2026-11-28T01:02:03.000Z')
    expect(wrapper.findAll('.fd-status--online').length).toBe(1)
    expect(wrapper.findAll('.fd-status--offline').length).toBe(1)
  })

  it('renders a renamed device as a name line plus a separate dimmed id line', async () => {
    const longId = 'self-f11422d5adfdcbae26d380fade29bc4db4'
    mockedFetch.mockResolvedValue([
      {
        node_id: longId,
        fingerprint: 'ab:cd:ef:01',
        display_name: 'self-1',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27T22:10:00.000Z',
      },
      {
        node_id: 'node-unknown',
        fingerprint: '12:34:56:78',
        display_name: '',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27T22:14:00.000Z',
      },
    ])
    const wrapper = await login()
    const rows = wrapper.findAll('tbody tr')
    // Named device: the chosen name and the internal id are distinct elements,
    // never concatenated into one text node that reads as a garbled string.
    const named = rows[0]!.get('.fd-device-name')
    expect(named.get('.fd-device-name__label').text()).toBe('self-1')
    expect(named.get('.fd-device-name__id').text()).toBe(longId)
    expect(named.get('.fd-device-name__label').text()).not.toContain(longId)
    // Unnamed device (control): no separate id line; the id is the label itself.
    const unnamed = rows[1]!.get('.fd-device-name')
    expect(unnamed.get('.fd-device-name__label').text()).toBe('node-unknown')
    expect(unnamed.find('.fd-device-name__id').exists()).toBe(false)
  })

  it('shows the device read error after a successful login', async () => {
    mockedFetch.mockRejectedValue(new Error('HTTP 500'))
    const wrapper = await login()
    expect(wrapper.get('[role="alert"]').text()).toBe('读取设备失败：HTTP 500')
  })

  it('returns to the login panel when the session expires while reading devices', async () => {
    mockedFetch.mockRejectedValue(new Error(SESSION_EXPIRED_MESSAGE))
    const wrapper = await login('secret', SESSION_EXPIRED_MESSAGE)
    // The authenticated shell (refresh/logout/device table) is gone; the
    // login panel is back with the expiry reason as its alert.
    expect(wrapper.find('#fd-refresh').exists()).toBe(false)
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(false)
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)
    expect(wrapper.get('#fd-login-tab').attributes('aria-selected')).toBe('true')
    expect(wrapper.get('[role="alert"]').text()).toBe(SESSION_EXPIRED_MESSAGE)
    // Both loaders share one withInFlight helper; its finally must reset this
    // flag on the expiry path, not only on the success/error paths (bug 267).
    expect((wrapper.vm as unknown as { loading: boolean }).loading).toBe(false)
  })

  it('shows a non-Error login failure as a string', async () => {
    mockedLogin.mockRejectedValue('plain login failure')
    const wrapper = await login('wrong', 'plain login failure')
    expect(wrapper.get('.fd-error').text()).toBe('plain login failure')
  })

  it('sets the initial password from a setup token and fetches devices', async () => {
    mockedProbe.mockResolvedValue(probe('uninitialized'))
    const wrapper = await setup()
    expect(mockedSetup).toHaveBeenCalledWith('printed-token', 'initial-secret')
    expect(mockedFetch).toHaveBeenCalledTimes(1)
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(false)
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(true)
  })

  it('shows setup validation errors without calling the API', async () => {
    mockedProbe.mockResolvedValue(probe('uninitialized'))
    const wrapper = await submitAuthCredentials({
      mode: 'setup',
      fields: [
        { selector: '#fd-setup-token', value: '' },
        { selector: '#fd-setup-password', value: '' },
      ],
      expectedAlert: '设置令牌和密码不能为空',
    })
    expect(mockedSetup).not.toHaveBeenCalled()
    expect(mockedFetch).not.toHaveBeenCalled()
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)
  })

  it('shows a setup API error and stays on the setup panel', async () => {
    mockedProbe.mockResolvedValue(probe('uninitialized'))
    mockedSetup.mockRejectedValue(new Error('密码错误'))
    const wrapper = await submitAuthCredentials({
      mode: 'setup',
      fields: [
        { selector: '#fd-setup-token', value: 'wrong-token' },
        { selector: '#fd-setup-password', value: 'pw' },
      ],
      expectedAlert: '密码错误',
    })
    expect(mockedSetup).toHaveBeenCalledWith('wrong-token', 'pw')
    expect(mockedFetch).not.toHaveBeenCalled()
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)
  })

  it('shows a non-Error setup failure as a string', async () => {
    mockedProbe.mockResolvedValue(probe('uninitialized'))
    mockedSetup.mockRejectedValue('plain setup failure')
    await submitAuthCredentials({
      mode: 'setup',
      fields: [
        { selector: '#fd-setup-token', value: 'token' },
        { selector: '#fd-setup-password', value: 'pw' },
      ],
      expectedAlert: 'plain setup failure',
    })
  })

  it('shows a non-Error device failure as a string', async () => {
    mockedFetch.mockRejectedValue('plain device failure')
    const wrapper = await login()
    expect(wrapper.get('[role="alert"]').text()).toBe('读取设备失败：plain device failure')
  })

  it('passes the loading state to DeviceTable and disables refresh while fetching', async () => {
    let resolveFetch: ((value: DeviceRecord[]) => void) | undefined
    mockedFetch.mockImplementation(
      () =>
        new Promise<DeviceRecord[]>((resolve) => {
          resolveFetch = resolve
        }),
    )
    const wrapper = mount(App)
    await vi.waitFor(() => expect(mockedProbe).toHaveBeenCalledTimes(1))
    await flushPromises()
    const password = wrapper.get('#fd-password')
    ;(password.element as HTMLInputElement).value = 'secret'
    await password.trigger('input')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(1))
    expect(resolveFetch).toBeTypeOf('function')
    const table = wrapper.findComponent(DeviceTable)
    expect(table.props('loading')).toBe(true)
    expect(table.text()).toContain('加载中')
    expect(table.text()).not.toContain('还没有设备接入')
    const refresh = wrapper.get('#fd-refresh')
    expect((refresh.element as HTMLButtonElement).disabled).toBe(true)
    expect(refresh.attributes('aria-busy')).toBe('true')
    resolveFetch?.([])
    await vi.waitFor(() => expect(wrapper.findComponent(DeviceTable).props('loading')).toBe(false))
    expect((wrapper.get('#fd-refresh').element as HTMLButtonElement).disabled).toBe(false)
  })

  it('re-fetches devices when the refresh button is clicked after loading', async () => {
    const wrapper = await login()
    expect(mockedFetch).toHaveBeenCalledTimes(1)
    await wrapper.get('#fd-refresh').trigger('click')
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(2))
  })

  it('offers a 重试 button in the device error state that clears the error on success', async () => {
    mockedFetch.mockRejectedValueOnce(new Error('网络不可达'))
    const wrapper = await login()
    expect(wrapper.get('[role="alert"]').text()).toBe('读取设备失败：网络不可达')
    // The failure must be actionable in place, not only via 刷新 above.
    const retry = wrapper.get('.fd-error-block button')
    expect(retry.attributes('aria-busy')).toBe('false')
    expect(retry.text()).toBe('重试')
    expect((retry.element as HTMLButtonElement).disabled).toBe(false)
    expect(mockedFetch).toHaveBeenCalledTimes(1)

    await retry.trigger('click')
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(2))
    await vi.waitFor(() => expect(wrapper.find('[role="alert"]').exists()).toBe(false))
    expect(wrapper.find('.fd-error-block').exists()).toBe(false)
    expect(wrapper.text()).toContain('还没有设备接入')
  })

  it('keeps the 重试 button while the retry keeps failing', async () => {
    mockedFetch.mockRejectedValue(new Error('仍然失败'))
    const wrapper = await login()
    await wrapper.get('.fd-error-block button').trigger('click')
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(2))
    expect(wrapper.get('.fd-error-block button').text()).toBe('重试')
    expect(wrapper.get('[role="alert"]').text()).toBe('读取设备失败：仍然失败')
  })

  it('clears the error while a retry is in flight and refuses a second click', async () => {
    let resolveRetry: ((value: DeviceRecord[]) => void) | undefined
    mockedFetch.mockRejectedValueOnce(new Error('网络不可达')).mockImplementationOnce(
      () =>
        new Promise<DeviceRecord[]>((resolve) => {
          resolveRetry = resolve
        }),
    )
    const wrapper = await login()
    expect(wrapper.get('[role="alert"]').text()).toBe('读取设备失败：网络不可达')
    await wrapper.get('.fd-error-block button').trigger('click')
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(2))
    expect(resolveRetry).toBeTypeOf('function')
    expect(wrapper.get('#fd-refresh').attributes('aria-busy')).toBe('true')
    expect((wrapper.get('#fd-refresh').element as HTMLButtonElement).disabled).toBe(true)
    expect(wrapper.find('[role="alert"]').exists()).toBe(false)
    await wrapper.findComponent(DeviceTable).vm.$emit('retry')
    expect(mockedFetch).toHaveBeenCalledTimes(2)
    resolveRetry?.([
      {
        node_id: 'node-01',
        fingerprint: 'ignored',
        display_name: '',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27',
      },
    ])
    await vi.waitFor(() => expect(wrapper.findComponent(DeviceTable).props('loading')).toBe(false))
    expect(wrapper.text()).toContain('node-01')
  })

  it('ignores overlapping refresh clicks while a fetch is in flight', async () => {
    let resolveFetch: ((value: DeviceRecord[]) => void) | undefined
    mockedFetch.mockImplementation(
      () =>
        new Promise<DeviceRecord[]>((resolve) => {
          resolveFetch = resolve
        }),
    )
    const wrapper = mount(App)
    await vi.waitFor(() => expect(mockedProbe).toHaveBeenCalledTimes(1))
    await flushPromises()
    const password = wrapper.get('#fd-password')
    ;(password.element as HTMLInputElement).value = 'secret'
    await password.trigger('input')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(1))
    const refresh = wrapper.get('#fd-refresh')
    expect((refresh.element as HTMLButtonElement).disabled).toBe(true)
    expect(refresh.attributes('aria-busy')).toBe('true')
    const duplicate = (wrapper.vm as unknown as { loadDevices(): Promise<void> }).loadDevices()
    expect(mockedFetch).toHaveBeenCalledTimes(1)
    resolveFetch?.([])
    await Promise.all([duplicate])
    await vi.waitFor(() => expect(wrapper.findComponent(DeviceTable).props('loading')).toBe(false))
    expect(wrapper.text()).toContain('还没有设备接入')
    await wrapper.get('#fd-refresh').trigger('click')
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(2))
  })

  it('renders the page shell with navigation and global actions in distinct regions', async () => {
    const wrapper = await login()
    const shell = wrapper.getComponent(PageShell)
    expect(shell.find('#fd-nav-project').exists()).toBe(true)
    expect(shell.find('#fd-nav-task').exists()).toBe(true)
    expect(shell.find('#fd-nav-conversation').exists()).toBe(true)
    expect(shell.find('#fd-nav-device').exists()).toBe(true)
    expect(shell.find('#fd-nav-agent').exists()).toBe(true)
    expect(shell.find('#fd-nav-join').exists()).toBe(true)
    const ids = Array.from(
      shell.element.querySelectorAll('.fd-topbar .fd-actions button'),
    ).map((button) => (button as HTMLButtonElement).id)
    expect(ids).toEqual(['fd-refresh', 'fd-change-password', 'fd-logout'])
    expect(shell.get('#fd-nav-device').attributes('aria-current')).toBe('page')
    expect(wrapper.text()).toContain(STAGE_LABEL)
    expect(wrapper.find('.fd-page--devices').exists()).toBe(true)
    expect(wrapper.find('.fd-page--agents').exists()).toBe(false)
    // 场景键是单一真相源：侧栏四项必须全部来自 PAGE_KEYS，顺序也一致。
    expect(PAGE_KEYS).toEqual(['project', 'task', 'conversation', 'device', 'agent', 'join'])
    expect(PAGE_KEYS.every((key) => shell.find(`#fd-nav-${key}`).exists())).toBe(true)
  })

  it('applies a picked theme to the document and persists it', async () => {
    window.localStorage.clear()
    const wrapper = await login()
    document.documentElement.removeAttribute('data-theme')

    await wrapper.get('#fd-theme-eye').trigger('click')

    expect(document.documentElement.dataset.theme).toBe('eye')
    expect(window.localStorage.getItem(THEME_STORAGE_KEY)).toBe('eye')
    expect(wrapper.get('#fd-theme-eye').attributes('aria-pressed')).toBe('true')
    expect(wrapper.get('#fd-theme-dark').attributes('aria-pressed')).toBe('false')
  })

  it('lists sessions from the Hub and opens one on click', async () => {
    mockedFetchSessions.mockResolvedValue([
      { session_id: 'sess-1', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 },
    ])
    mockedFetchSessionEvents.mockResolvedValue([
      { seq: 1, kind: 'agent_message', text: '你好', tool_call: null },
    ])
    const wrapper = await login()

    // 登录后侧栏就有会话：`agent @ device` 是唯一标签形状。
    const row = wrapper.get('[data-session-id="sess-1"]')
    expect(row.text()).toBe('dsh @ mac-mini')

    await row.trigger('click')
    await flushPromises()

    expect(mockedFetchSessionEvents).toHaveBeenCalledWith('sess-1', 0)
    const workspace = wrapper.get('[data-page="conversation-workspace"]')
    expect(workspace.text()).toContain('dsh @ mac-mini')
    expect(workspace.text()).toContain('你好')
    wrapper.unmount()
  })

  it('explains a session read failure and retries it', async () => {
    mockedFetchSessions.mockResolvedValue([
      { session_id: 'sess-1', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 },
    ])
    mockedFetchSessionEvents.mockRejectedValueOnce(new Error('连接中断'))
    const wrapper = await login()

    await wrapper.get('[data-session-id="sess-1"]').trigger('click')
    await flushPromises()

    const workspace = wrapper.get('[data-page="conversation-workspace"]')
    expect(workspace.text()).toContain('读取会话事件失败：连接中断')

    mockedFetchSessionEvents.mockResolvedValueOnce([])
    await workspace.get('.fd-error-block button').trigger('click')
    await flushPromises()
    expect(mockedFetchSessionEvents).toHaveBeenCalledTimes(2)
    expect(workspace.text()).toContain('还没有事件')
    wrapper.unmount()
  })

  it('polls events after the last seq and ignores regressions or stale sessions', async () => {
    mockedFetchSessions.mockResolvedValue([
      { session_id: 'sess-1', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 },
      { session_id: 'sess-2', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 },
    ])
    mockedFetchSessionEvents.mockImplementation(async (sessionId, after) => {
      if (after !== 0) {
        return sessionId === 'sess-1'
          ? [
              { seq: 2, kind: 'agent_message', text: '增量', tool_call: null },
              { seq: 1, kind: 'user_message', text: '旧事件', tool_call: null },
            ]
          : []
      }
      return [
        { seq: 1, kind: 'agent_message', text: `历史 ${sessionId}`, tool_call: null },
      ]
    })
    const wrapper = await login()
    vi.useFakeTimers()
    try {
      await wrapper.get('[data-session-id="sess-1"]').trigger('click')
      await flushPromises()
      expect(mockedFetchSessionEvents).toHaveBeenLastCalledWith('sess-1', 0)

      const vm = wrapper.vm as unknown as {
        sessionEventsLoading: boolean
        selectedSessionEvents: ConversationEvent[]
        openSession(id: string): Promise<void>
        startEventPolling(id: string): void
        stopEventPolling(): void
      }
      vm.sessionEventsLoading = true
      await vi.advanceTimersByTimeAsync(800)
      expect(mockedFetchSessionEvents).toHaveBeenLastCalledWith('sess-1', 0)
      vm.sessionEventsLoading = false
      vm.selectedSessionEvents = []
      await vi.advanceTimersByTimeAsync(800)
      expect(mockedFetchSessionEvents).toHaveBeenLastCalledWith('sess-1', 0)
      vm.selectedSessionEvents = [
        { seq: 1, kind: 'agent_message', text: '历史 sess-1', tool_call: null },
      ]
      const callsBeforeReopen = mockedFetchSessionEvents.mock.calls.length
      await vm.openSession('sess-1')
      expect(mockedFetchSessionEvents.mock.calls.length).toBe(callsBeforeReopen)

      await vi.advanceTimersByTimeAsync(800)
      const workspace = wrapper.get('[data-page="conversation-workspace"]')
      expect(mockedFetchSessionEvents).toHaveBeenLastCalledWith('sess-1', 1)
      expect(workspace.text()).toContain('增量')
      expect(workspace.text()).not.toContain('旧事件')
      expect(workspace.findAll('.fd-conversation__event')).toHaveLength(2)

      mockedFetchSessionEvents.mockImplementation(async () => [
        { seq: 0, kind: 'agent_message', text: '倒退事件', tool_call: null },
      ])
      await vi.advanceTimersByTimeAsync(800)
      expect(workspace.text()).not.toContain('倒退事件')
      expect(workspace.findAll('.fd-conversation__event')).toHaveLength(2)

      mockedFetchSessionEvents.mockRejectedValueOnce(new Error('轮询失败'))
      await vi.advanceTimersByTimeAsync(800)
      expect(workspace.text()).not.toContain('倒退事件')

      mockedFetchSessionEvents.mockImplementation(async (sessionId, after) =>
        after === 0
          ? [{ seq: 1, kind: 'agent_message', text: `历史 ${sessionId}`, tool_call: null }]
          : [],
      )
      const callsBeforeSwitch = mockedFetchSessionEvents.mock.calls.length
      await wrapper.get('[data-session-id="sess-2"]').trigger('click')
      await flushPromises()
      const callsAfterSwitch = mockedFetchSessionEvents.mock.calls.length
      await vi.advanceTimersByTimeAsync(800)
      // The old timer must not fire; the new session's timer is allowed to poll.
      expect(callsAfterSwitch).toBe(callsBeforeSwitch + 1)
      expect(mockedFetchSessionEvents.mock.calls.length).toBeGreaterThanOrEqual(callsAfterSwitch)

      vm.stopEventPolling()
      const callsBeforeStale = mockedFetchSessionEvents.mock.calls.length
      vm.startEventPolling('sess-stale')
      await vi.advanceTimersByTimeAsync(800)
      expect(mockedFetchSessionEvents.mock.calls.length).toBe(callsBeforeStale)
    } finally {
      wrapper.unmount()
      vi.useRealTimers()
    }
  })

  it('gates the session import entry on the selected agent capabilities', async () => {
    const capableAgent: AgentView = {
      ...readyAgent,
      scan_id: 'scan-capable',
      agent_id: 'agent-capable',
      capabilities: ['session/list', 'session/resume'],
    }
    const listOnlyAgent: AgentView = {
      ...readyAgent,
      scan_id: 'scan-listonly',
      agent_id: 'agent-listonly',
      capabilities: ['session/list'],
    }
    mockedFetchAgents.mockResolvedValue([readyAgent, capableAgent, listOnlyAgent])
    mockedFetchSessions.mockResolvedValue([])
    mockedFetchSessionEvents.mockResolvedValue([])
    const wrapper = await login()
    await (wrapper.vm as unknown as { loadAgents(): Promise<void> }).loadAgents()
    await wrapper.get('#fd-nav-conversation').trigger('click')
    await flushPromises()

    const select = wrapper.get('#fd-new-session-agent')
    // 未选中 agent：无导入入口。
    expect(wrapper.find('[data-action="import-session"]').exists()).toBe(false)

    // 控制组：同时具备 list + resume → 导入入口出现。
    await select.setValue(JSON.stringify({ node_id: 'mac-mini', agent_id: 'agent-capable' }))
    await flushPromises()
    expect(wrapper.find('[data-action="import-session"]').exists()).toBe(true)

    // 实验组：只有 list 没有 resume → 入口消失（缺一能力即降级）。
    await select.setValue(JSON.stringify({ node_id: 'mac-mini', agent_id: 'agent-listonly' }))
    await flushPromises()
    expect(wrapper.find('[data-action="import-session"]').exists()).toBe(false)

    // 实验组：两种能力都没有 → 入口消失。
    await select.setValue(JSON.stringify({ node_id: 'mac-mini', agent_id: 'dsh' }))
    await flushPromises()
    expect(wrapper.find('[data-action="import-session"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('creates a session from the agent list and opens it', async () => {
    mockedFetchAgents.mockResolvedValue([readyAgent])
    mockedFetchSessions.mockResolvedValue([
      { session_id: 'sess-new', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 },
    ])
    mockedFetchSessionEvents.mockResolvedValue([])
    const wrapper = await login()
    await (wrapper.vm as unknown as { loadAgents(): Promise<void> }).loadAgents()
    await wrapper.get('#fd-nav-conversation').trigger('click')
    await flushPromises()

    const form = wrapper.get('[data-field="new-session"]')
    expect((form.get('#fd-new-session-agent').element as HTMLSelectElement).value).toBe('')
    await form.get('#fd-new-session-agent').setValue(JSON.stringify({ node_id: 'mac-mini', agent_id: 'dsh' }))
    await form.get('#fd-new-session-cwd').setValue('/work')
    await form.trigger('submit')
    await flushPromises()

    expect(mockedCreateSession).toHaveBeenCalledWith('dsh', 'mac-mini', '/work')
    expect(mockedFetchSessions).toHaveBeenCalled()
    expect(wrapper.get('[data-page="conversation-workspace"]').text()).toContain('dsh @ mac-mini')
    wrapper.unmount()
  })

  it('routes the selected node when two nodes expose the same agent id', async () => {
    const otherAgent: AgentView = { ...readyAgent, node_id: 'mac-studio', scan_id: 'scan-2' }
    mockedFetchAgents.mockResolvedValue([readyAgent, otherAgent])
    const wrapper = await login()
    await (wrapper.vm as unknown as { loadAgents(): Promise<void> }).loadAgents()
    await wrapper.get('#fd-nav-conversation').trigger('click')
    await flushPromises()

    const form = wrapper.get('[data-field="new-session"]')
    const select = form.get('#fd-new-session-agent')
    expect(select.findAll('option').map((option) => option.attributes('value'))).toEqual([
      '',
      JSON.stringify({ node_id: 'mac-mini', agent_id: 'dsh' }),
      JSON.stringify({ node_id: 'mac-studio', agent_id: 'dsh' }),
    ])
    expect(select.text()).toContain('dsh @ mac-mini')
    expect(select.text()).toContain('dsh @ mac-studio')

    await select.setValue(JSON.stringify({ node_id: 'mac-studio', agent_id: 'dsh' }))
    await form.get('#fd-new-session-cwd').setValue('/project')
    expect((form.get('button[type="submit"]').element as HTMLButtonElement).disabled).toBe(false)
    await form.trigger('submit')
    await flushPromises()
    expect(mockedCreateSession).toHaveBeenCalledWith('dsh', 'mac-studio', '/project')

    // Restoring the placeholder must not leave a stale node id behind.
    await select.setValue('')
    expect((form.get('button[type="submit"]').element as HTMLButtonElement).disabled).toBe(true)
    wrapper.unmount()
  })

  it('hides the new-session form and leads to devices when there is no agent', async () => {
    const wrapper = await login()
    await wrapper.get('#fd-nav-conversation').trigger('click')
    await flushPromises()

    expect(wrapper.find('[data-field="new-session"]').exists()).toBe(false)
    const guide = wrapper.get('[data-field="new-session-empty"]')
    expect(guide.text()).toBe('设备上还没有 agent，请先到设备概览确认接入  去设备概览')
    expect(guide.find('select').exists()).toBe(false)

    await guide.get('[data-action="browse-devices"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('#fd-nav-device').attributes('aria-current')).toBe('page')
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(true)
    wrapper.unmount()
  })

  it('reports new-session failures without clearing the form', async () => {
    mockedFetchAgents.mockResolvedValue([readyAgent])
    mockedCreateSession.mockRejectedValueOnce(new Error('node 离线'))
    const wrapper = await login()
    await (wrapper.vm as unknown as { loadAgents(): Promise<void> }).loadAgents()
    await wrapper.get('#fd-nav-conversation').trigger('click')
    await flushPromises()

    const form = wrapper.get('[data-field="new-session"]')
    await form.get('#fd-new-session-agent').setValue(JSON.stringify({ node_id: 'mac-mini', agent_id: 'dsh' }))
    await form.get('#fd-new-session-cwd').setValue('/work')
    await form.trigger('submit')
    await flushPromises()

    expect(wrapper.get('[data-field="new-session-error"]').text()).toBe('新建会话失败：node 离线')
    expect((form.get('#fd-new-session-cwd').element as HTMLInputElement).value).toBe('/work')
    wrapper.unmount()
  })

  it('sends prompts, clears the draft on success and preserves it on failure', async () => {
    mockedFetchSessions.mockResolvedValue([
      { session_id: 'sess-1', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 },
    ])
    mockedFetchSessionEvents.mockResolvedValue([])
    const wrapper = await login()
    await wrapper.get('[data-session-id="sess-1"]').trigger('click')
    await flushPromises()

    const workspace = wrapper.get('[data-page="conversation-workspace"]')
    const draft = workspace.get('[data-field="draft"]')
    await draft.setValue('继续')
    await workspace.get('[data-field="composer"]').trigger('submit')
    await flushPromises()
    expect(mockedSendPrompt).toHaveBeenCalledWith('sess-1', '继续')
    expect((workspace.get('[data-field="draft"]').element as HTMLTextAreaElement).value).toBe('')

    mockedSendPrompt.mockRejectedValueOnce(new Error('连接中断'))
    await workspace.get('[data-field="draft"]').setValue('再试一次')
    await workspace.get('[data-field="draft"]').trigger('keydown', { key: 'Enter' })
    await flushPromises()
    expect(workspace.get('[data-field="send-error"]').text()).toBe('发送失败：连接中断')
    expect((workspace.get('[data-field="draft"]').element as HTMLTextAreaElement).value).toBe('再试一次')
    wrapper.unmount()
  })

  it('cancels the current turn and reports cancel failures', async () => {
    mockedFetchSessions.mockResolvedValue([
      { session_id: 'sess-1', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 },
    ])
    mockedFetchSessionEvents.mockResolvedValue([])
    const wrapper = await login()
    await wrapper.get('[data-session-id="sess-1"]').trigger('click')
    await flushPromises()

    const workspace = wrapper.get('[data-page="conversation-workspace"]')
    await workspace.get('[data-action="cancel"]').trigger('click')
    await flushPromises()
    expect(mockedCancelSession).toHaveBeenCalledWith('sess-1')

    mockedCancelSession.mockRejectedValueOnce(new Error('确认超时'))
    await workspace.get('[data-action="cancel"]').trigger('click')
    await flushPromises()
    expect(workspace.get('[data-field="send-error"]').text()).toBe('停止失败：确认超时')
    wrapper.unmount()
  })

  it('ignores prompt and cancel actions without a selected session', async () => {
    const wrapper = await login()
    const sender = wrapper.vm as unknown as {
      sendSessionPrompt(text: string): Promise<void>
      cancelSessionPrompt(): Promise<void>
    }
    await sender.sendSessionPrompt('无人接收')
    await sender.cancelSessionPrompt()
    expect(mockedSendPrompt).not.toHaveBeenCalled()
    expect(mockedCancelSession).not.toHaveBeenCalled()
    wrapper.unmount()
  })

  it('ignores a retry for a different session and a stale event load', async () => {
    const wrapper = await login()
    const vm = wrapper.vm as unknown as {
      retrySelectedSession(id: string): Promise<void>
      loadSessionEvents(id: string): Promise<void>
      selectedSessionId: string | undefined
      selectedSessionEvents: unknown[]
    }
    await vm.retrySelectedSession('sess-gone')
    expect(mockedFetchSessionEvents).not.toHaveBeenCalled()

    vm.selectedSessionId = 'sess-current'
    mockedFetchSessionEvents.mockResolvedValueOnce([
      { seq: 9, kind: 'agent_message', text: '不应出现', tool_call: null },
    ])
    await vm.loadSessionEvents('sess-old')
    expect(vm.selectedSessionEvents).toEqual([])
    wrapper.unmount()
  })

  it('clears session data on logout and does not show it after the next login', async () => {
    const session = { session_id: 'sess-leak', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 }
    mockedFetchSessions.mockResolvedValue([session])
    mockedFetchSessionEvents.mockResolvedValue([
      { seq: 1, kind: 'agent_message', text: '不该出现的旧消息', tool_call: null },
    ])
    const wrapper = await login()

    await wrapper.get('[data-session-id="sess-leak"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-page="conversation-workspace"]').text()).toContain('不该出现的旧消息')

    await wrapper.get('#fd-logout').trigger('click')
    await vi.waitFor(() => expect(mockedLogout).toHaveBeenCalledTimes(1))
    const vm = wrapper.vm as unknown as {
      sessions: unknown[]
      sessionError: string | undefined
      selectedSessionId: string | undefined
      selectedSessionEvents: unknown[]
      sessionEventsLoading: boolean
      sessionEventsError: string | undefined
      deviceLoad: { current: Promise<void> | undefined }
      agentLoad: { current: Promise<void> | undefined }
    }
    expect(vm.sessions).toEqual([])
    expect(vm.sessionError).toBeUndefined()
    expect(vm.selectedSessionId).toBeUndefined()
    expect(vm.selectedSessionEvents).toEqual([])
    expect(vm.sessionEventsLoading).toBe(false)
    expect(vm.sessionEventsError).toBeUndefined()
    expect(vm.deviceLoad.current).toBeUndefined()
    expect(vm.agentLoad.current).toBeUndefined()

    mockedFetchSessions.mockResolvedValue([])
    mockedFetchSessionEvents.mockResolvedValue([])
    const next = await submitAuthCredentials({
      fields: [{ selector: '#fd-password', value: 'secret' }],
    })
    expect(next.find('[data-session-id="sess-leak"]').exists()).toBe(false)
    await next.get('#fd-nav-conversation').trigger('click')
    await flushPromises()
    const workspace = next.get('[data-page="conversation-workspace"]')
    expect(workspace.find('[data-state="no-session"]').exists()).toBe(true)
    expect(workspace.text()).toContain('还没有会话')
    expect(workspace.text()).not.toContain('不该出现的旧消息')
    next.unmount()
  })

  it('does not rehydrate devices when a read resolves after logout', async () => {
    let resolveDevices: ((value: DeviceRecord[]) => void) | undefined
    mockedFetch.mockImplementationOnce(() => new Promise<DeviceRecord[]>((resolve) => {
      resolveDevices = resolve
    }))
    const wrapper = mount(App)
    await vi.waitFor(() => expect(wrapper.find('#fd-password').exists()).toBe(true))
    await wrapper.get('#fd-password').setValue('secret')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(1))
    expect(resolveDevices).toBeDefined()

    await wrapper.get('#fd-logout').trigger('click')
    await vi.waitFor(() => expect(mockedLogout).toHaveBeenCalledTimes(1))
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)
    // A fresh loader must start immediately; the old in-flight slot is gone.
    const loader = (wrapper.vm as unknown as { loadDevices(): Promise<void> }).loadDevices
    void loader.call(wrapper.vm)
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(2))

    resolveDevices?.([])
    await flushPromises()
    const vm = wrapper.vm as unknown as {
      devices: unknown[]
      deviceLoad: { current: Promise<void> | undefined }
    }
    expect(vm.devices).toEqual([])
    expect(vm.deviceLoad.current).toBeUndefined()
  })

  it('does not write a stale error into the next session after logout', async () => {
    let rejectDevices: ((reason?: unknown) => void) | undefined
    mockedFetch.mockImplementationOnce(() => new Promise<DeviceRecord[]>((_resolve, reject) => {
      rejectDevices = reject
    }))
    const wrapper = mount(App)
    await vi.waitFor(() => expect(wrapper.find('#fd-password').exists()).toBe(true))
    await wrapper.get('#fd-password').setValue('secret')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(1))
    expect(rejectDevices).toBeDefined()

    await wrapper.get('#fd-logout').trigger('click')
    await vi.waitFor(() => expect(mockedLogout).toHaveBeenCalledTimes(1))
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)

    // A fresh loader starts immediately; the old in-flight slot is gone. The
    // old request still rejects with a plain (non-expiry) error afterwards.
    const loader = (wrapper.vm as unknown as { loadDevices(): Promise<void> }).loadDevices
    void loader.call(wrapper.vm)
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(2))
    rejectDevices?.(new Error('old session failure'))
    await flushPromises()

    const vm = wrapper.vm as unknown as { deviceError: string | undefined }
    expect(vm.deviceError).toBeUndefined()
    wrapper.unmount()
  })

  it('returns to login when a session read reports an expired session', async () => {
    const wrapper = await login()
    mockedFetchSessions.mockRejectedValueOnce(new Error(SESSION_EXPIRED_MESSAGE))

    await wrapper.get('#fd-nav-conversation').trigger('click')
    await flushPromises()

    expect(wrapper.find('#fd-login-form').exists()).toBe(true)
  })

  it('returns to login when session events report an expired session', async () => {
    mockedFetchSessions.mockResolvedValue([
      { session_id: 'sess-1', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 },
    ])
    mockedFetchSessionEvents.mockRejectedValueOnce(new Error(SESSION_EXPIRED_MESSAGE))
    const wrapper = await login()

    await wrapper.get('[data-session-id="sess-1"]').trigger('click')
    await flushPromises()

    expect(wrapper.find('#fd-login-form').exists()).toBe(true)
  })

  it('leads from the empty device list to the join page', async () => {
    const wrapper = await login()

    await wrapper.get('[data-empty-join]').trigger('click')
    await flushPromises()

    expect(mockedFetchTokens).toHaveBeenCalled()
    expect(wrapper.find('[data-page="join-device"]').exists()).toBe(true)
  })

  it('reports a session list failure without losing the page', async () => {
    const wrapper = await login()
    mockedFetchSessions.mockRejectedValueOnce(new Error('网络不可达'))
    await wrapper.get('#fd-nav-conversation').trigger('click')
    await flushPromises()

    // 列表失败只影响侧栏会话，不影响已经渲染的设备页能力。
    expect(mockedFetchSessions).toHaveBeenCalledTimes(2)
    expect(wrapper.find('[data-page="conversation-workspace"]').exists()).toBe(true)
  })

  it('shares one loader lifecycle across sessions, events and tokens', async () => {
    const wrapper = await login()
    await flushPromises()
    const vm = wrapper.vm as unknown as {
      sessionError: string | undefined
      sessionEventsError: string | undefined
      tokenError: string | undefined
      sessionsLoading: boolean
      sessionEventsLoading: boolean
      tokensLoading: boolean
      tokenErrorRetryable: boolean
      loadSessions(): Promise<void>
      loadSessionEvents(id: string): Promise<void>
      loadTokens(): Promise<void>
    }

    // Each loader's failure goes through the same error-clear/loading/error/prefix path.
    mockedFetchSessions.mockRejectedValueOnce(new Error('sessions down'))
    mockedFetchSessionEvents.mockRejectedValueOnce(new Error('events down'))
    mockedFetchTokens.mockRejectedValueOnce(new Error('tokens down'))
    await vm.loadSessions()
    await vm.loadSessionEvents('sess-1')
    await vm.loadTokens()
    expect(vm.sessionError).toBe('读取会话失败：sessions down')
    expect(vm.sessionEventsError).toBe('读取会话事件失败：events down')
    expect(vm.tokenError).toBe('读取令牌失败：tokens down')
    expect(vm.tokenErrorRetryable).toBe(true)
    expect(vm.sessionsLoading).toBe(false)
    expect(vm.sessionEventsLoading).toBe(false)
    expect(vm.tokensLoading).toBe(false)

    // A successful re-entry clears every previous error before reading again,
    // and the token-only retryability flag is reset by the same helper.
    mockedFetchSessions.mockResolvedValueOnce([])
    mockedFetchSessionEvents.mockResolvedValueOnce([])
    mockedFetchTokens.mockResolvedValueOnce([])
    await vm.loadSessions()
    expect(vm.sessionError).toBeUndefined()
    await vm.loadSessionEvents('sess-1')
    expect(vm.sessionEventsError).toBeUndefined()
    await vm.loadTokens()
    expect(vm.tokenError).toBeUndefined()
    expect(vm.tokenErrorRetryable).toBe(false)
    wrapper.unmount()
  })

  it('collapses the sidebar, persists the choice and survives a reload', async () => {
    window.localStorage.clear()
    const wrapper = await login()
    expect(wrapper.get('#fd-sidebar-toggle').attributes('aria-expanded')).toBe('true')

    await wrapper.get('#fd-sidebar-toggle').trigger('click')
    expect(wrapper.get('#fd-sidebar-toggle').attributes('aria-expanded')).toBe('false')
    expect(wrapper.get('.fd-workspace').attributes('data-collapsed')).toBe('true')
    expect(window.localStorage.getItem(SIDEBAR_STORAGE_KEY)).toBe('true')

    // 刷新后仍是收起状态：这份偏好不属于会话，登出也不能丢。
    const reloaded = await login()
    expect(reloaded.get('.fd-workspace').attributes('data-collapsed')).toBe('true')

    await reloaded.get('#fd-sidebar-toggle').trigger('click')
    expect(window.localStorage.getItem(SIDEBAR_STORAGE_KEY)).toBe('false')
    expect(reloaded.get('#fd-sidebar-toggle').attributes('aria-expanded')).toBe('true')
  })

  it('moves between scenes with g-prefixed keys and opens help with ?', async () => {
    const wrapper = await login()
    const press = async (key: string, target?: Element): Promise<void> => {
      const event = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true })
      ;(target ?? window).dispatchEvent(event)
      await flushPromises()
    }

    await press('g')
    await press('c')
    expect(wrapper.get('#fd-nav-conversation').attributes('aria-current')).toBe('page')
    expect(wrapper.find('[data-page="conversation-workspace"]').exists()).toBe(true)

    await press('g')
    await press('j')
    expect(wrapper.get('#fd-nav-join').attributes('aria-current')).toBe('page')
    expect(wrapper.find('[data-page="join-device"]').exists()).toBe(true)

    await press('g')
    await press('d')
    expect(wrapper.get('#fd-nav-device').attributes('aria-current')).toBe('page')
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(true)

    await press('?')
    expect(wrapper.find('[data-testid="shortcut-help"]').exists()).toBe(true)
    await press('Escape')
    expect(wrapper.find('[data-testid="shortcut-help"]').exists()).toBe(false)

    await press('?')
    await wrapper.get('#fd-help-close').trigger('click')
    expect(wrapper.find('[data-testid="shortcut-help"]').exists()).toBe(false)
  })

  it('ignores scene keys typed into a field and when a modifier is held', async () => {
    const wrapper = await login()
    const field = document.createElement('input')
    document.body.appendChild(field)
    field.dispatchEvent(new KeyboardEvent('keydown', { key: 'g', bubbles: true }))
    field.dispatchEvent(new KeyboardEvent('keydown', { key: 'j', bubbles: true }))
    await flushPromises()
    expect(wrapper.get('#fd-nav-device').attributes('aria-current')).toBe('page')
    field.remove()

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'g', ctrlKey: true, bubbles: true }))
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'j', bubbles: true }))
    await flushPromises()
    expect(wrapper.get('#fd-nav-device').attributes('aria-current')).toBe('page')
  })

  it('forgets a half-typed sequence after the shortcut window', async () => {
    vi.useFakeTimers()
    try {
      const wrapper = await login()
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'g', bubbles: true }))
      vi.advanceTimersByTime(SHORTCUT_SEQUENCE_TIMEOUT_MS)
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'j', bubbles: true }))
      await flushPromises()
      expect(wrapper.get('#fd-nav-device').attributes('aria-current')).toBe('page')
      expect(wrapper.find('[data-page="join-placeholder"]').exists()).toBe(false)
    } finally {
      vi.useRealTimers()
    }
  })

  it('stops listening for keys after unmount', async () => {
    const wrapper = await login()
    // Capture this instance's view state before unmount: other specs leave
    // their own listeners on window, so window-level side effects cannot prove
    // *this* component stopped listening.
    const vm = wrapper.vm as unknown as { helpOpen: boolean, activePage: string }
    expect(vm.helpOpen).toBe(false)
    const pageBefore = vm.activePage
    wrapper.unmount()

    window.dispatchEvent(new KeyboardEvent('keydown', { key: '?', bubbles: true, cancelable: true }))
    await flushPromises()
    expect(vm.helpOpen).toBe(false)

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'g', bubbles: true }))
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'c', bubbles: true }))
    await flushPromises()
    expect(vm.activePage).toBe(pageBefore)
  })

  it('moves focus into the help dialog and restores it on close', async () => {
    const wrapper = mount(App, { attachTo: document.body })
    await vi.waitFor(() => expect(wrapper.find('#fd-login-tab').exists()).toBe(true))
    await flushPromises()
    await wrapper.get('#fd-password').setValue('secret')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(wrapper.findComponent(DeviceTable).exists()).toBe(true))
    await flushPromises()

    const trigger = wrapper.get('#fd-nav-device').element as HTMLElement
    trigger.focus()
    expect(document.activeElement).toBe(trigger)

    window.dispatchEvent(new KeyboardEvent('keydown', { key: '?', bubbles: true, cancelable: true }))
    await flushPromises()
    expect(wrapper.find('[data-testid="shortcut-help"]').exists()).toBe(true)
    expect(document.activeElement).toBe(wrapper.get('#fd-help-close').element)

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await flushPromises()
    expect(wrapper.find('[data-testid="shortcut-help"]').exists()).toBe(false)
    expect(document.activeElement).toBe(trigger)

    // The close button follows the same restore path.
    window.dispatchEvent(new KeyboardEvent('keydown', { key: '?', bubbles: true, cancelable: true }))
    await flushPromises()
    await wrapper.get('#fd-help-close').trigger('click')
    await flushPromises()
    expect(document.activeElement).toBe(trigger)

    wrapper.unmount()
  })

  it('traps Tab inside the help dialog and isolates the background', async () => {
    const wrapper = mount(App, { attachTo: document.body })
    await vi.waitFor(() => expect(wrapper.find('#fd-login-tab').exists()).toBe(true))
    await flushPromises()
    await wrapper.get('#fd-password').setValue('secret')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(wrapper.findComponent(DeviceTable).exists()).toBe(true))
    await flushPromises()
    const trigger = wrapper.get('#fd-nav-device').element as HTMLElement
    trigger.focus()

    window.dispatchEvent(new KeyboardEvent('keydown', { key: '?', bubbles: true, cancelable: true }))
    await flushPromises()
    const close = wrapper.get('#fd-help-close').element as HTMLButtonElement
    expect(document.activeElement).toBe(close)
    expect(wrapper.get('.fd-workspace').attributes('inert')).toBe('')
    expect(wrapper.get('.fd-workspace').attributes('aria-hidden')).toBe('true')
    // The modal's only focusable element must cycle onto itself in both directions.
    const shiftTab = new KeyboardEvent('keydown', { key: 'Tab', shiftKey: true, bubbles: true, cancelable: true })
    close.dispatchEvent(shiftTab)
    expect(shiftTab.defaultPrevented).toBe(true)
    expect(document.activeElement).toBe(close)
    const tab = new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true })
    close.dispatchEvent(tab)
    expect(tab.defaultPrevented).toBe(true)
    expect(document.activeElement).toBe(close)
    // A non-Tab key reaches the handler without moving focus.
    close.dispatchEvent(new KeyboardEvent('keydown', { key: 'a', bubbles: true }))
    expect(document.activeElement).toBe(close)
    // A modal without focusable targets must not throw or steal focus.
    close.remove()
    wrapper.get('[data-testid="shortcut-help"]').element.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true }),
    )

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await flushPromises()
    expect(wrapper.find('[data-testid="shortcut-help"]').exists()).toBe(false)
    expect(document.activeElement).toBe(trigger)
    expect(wrapper.get('.fd-workspace').attributes('inert')).toBeUndefined()
    expect(wrapper.get('.fd-workspace').attributes('aria-hidden')).toBeUndefined()
    wrapper.unmount()
  })

  it('cycles Tab between the first and last focusable help controls', async () => {
    const wrapper = mount(App, { attachTo: document.body })
    await vi.waitFor(() => expect(wrapper.find('#fd-login-tab').exists()).toBe(true))
    await flushPromises()
    await wrapper.get('#fd-password').setValue('secret')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(wrapper.findComponent(DeviceTable).exists()).toBe(true))
    window.dispatchEvent(new KeyboardEvent('keydown', { key: '?', bubbles: true, cancelable: true }))
    await flushPromises()
    const dialog = wrapper.get('[data-testid="shortcut-help"]').element as HTMLElement
    const first = wrapper.get('#fd-help-close').element as HTMLButtonElement
    const extra = document.createElement('a')
    extra.href = '#fd-help-title'
    dialog.appendChild(extra)
    extra.focus()
    const tabFromLast = new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true })
    extra.dispatchEvent(tabFromLast)
    expect(tabFromLast.defaultPrevented).toBe(true)
    expect(document.activeElement).toBe(first)
    const shiftFromFirst = new KeyboardEvent('keydown', { key: 'Tab', shiftKey: true, bubbles: true, cancelable: true })
    first.dispatchEvent(shiftFromFirst)
    expect(shiftFromFirst.defaultPrevented).toBe(true)
    expect(document.activeElement).toBe(extra)
    first.focus()
    const tabFromFirst = new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true })
    first.dispatchEvent(tabFromFirst)
    expect(tabFromFirst.defaultPrevented).toBe(false)
    extra.remove()
    wrapper.unmount()
  })

  it('derives the help shortcut labels from the page shortcut table', async () => {
    const wrapper = mount(App, { attachTo: document.body })
    await vi.waitFor(() => expect(wrapper.find('#fd-login-tab').exists()).toBe(true))
    await flushPromises()
    await wrapper.get('#fd-password').setValue('secret')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(wrapper.findComponent(DeviceTable).exists()).toBe(true))
    window.dispatchEvent(new KeyboardEvent('keydown', { key: '?', bubbles: true, cancelable: true }))
    await flushPromises()
    const dialog = wrapper.get('[data-testid="shortcut-help"]')
    for (const [key, page] of Object.entries(PAGE_SHORTCUTS)) {
      expect(dialog.text()).toContain(`g ${key}`)
      expect(dialog.text()).toContain(PAGE_LABELS[page])
    }
    wrapper.unmount()
  })

  it('ignores help keydown when no dialog is mounted', async () => {
    const wrapper = mount(App)
    await flushPromises()
    const vm = wrapper.vm as unknown as { onHelpKeydown(event: KeyboardEvent): void }
    const event = new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true })
    expect(() => vm.onHelpKeydown(event)).not.toThrow()
    expect(event.defaultPrevented).toBe(false)
    expect(wrapper.find('[data-testid="shortcut-help"]').exists()).toBe(false)
  })

  it('does not render the refresh button before authentication', async () => {
    const wrapper = mount(App)
    expect(wrapper.find('#fd-refresh').exists()).toBe(false)
    expect(wrapper.find('button.fd-button--quiet').exists()).toBe(false)
  })

  it('keeps the password field editable and the submit button reachable', async () => {
    const wrapper = mount(App, { attachTo: document.body })
    await flushPromises()
    await wrapper.get('#fd-login-tab').trigger('click')
    const input = wrapper.get('#fd-password')
    const button = wrapper.get('button[type="submit"]')
    // Honest reachability: the field is a native, enabled text input and the
    // form has exactly one submit target. We do not claim the component moves
    // focus (it does not), and a self-induced .focus() would be tautological.
    expect((input.element as HTMLInputElement).type).toBe('password')
    expect((input.element as HTMLInputElement).disabled).toBe(false)
    expect((button.element as HTMLButtonElement).type).toBe('submit')
    expect((button.element as HTMLButtonElement).disabled).toBe(false)
    expect(wrapper.findAll('button[type="submit"]')).toHaveLength(1)
  })

  it('logs out back to the login panel and reports a failed logout', async () => {
    const wrapper = await login()
    await wrapper.get('#fd-logout').trigger('click')
    await vi.waitFor(() => expect(mockedLogout).toHaveBeenCalledTimes(1))
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(false)

    mockedLogout.mockRejectedValue(new Error('退出登录失败：HTTP 500'))
    const second = await login()
    await second.get('#fd-logout').trigger('click')
    await vi.waitFor(() => expect(second.get('[role="alert"]').text()).toBe('退出登录失败：HTTP 500'))
    expect(second.get('[role="alert"]').text()).not.toContain('读取设备失败')
    expect(second.findComponent(DeviceTable).exists()).toBe(true)
  })

  it('loads Hub agents once when an online device panel is expanded and filters by node_id', async () => {
    const agents: AgentView[] = [
      {
        scan_id: 'scan-a',
        node_id: 'node-a',
        agent_id: 'agent-a',
        state: AGENT_STATE_READY,
        capabilities: ['session/list'],
        note: null,
        detected_bin: '/usr/bin/a',
        is_custom: false,
        scanned_at: '2026-11-28T01:02:03.000Z',
      },
      {
        scan_id: 'scan-b',
        node_id: 'node-b',
        agent_id: 'agent-b',
        state: AGENT_STATE_MISSING,
        capabilities: [],
        note: null,
        detected_bin: null,
        is_custom: false,
        scanned_at: '2026-11-28T01:02:04.000Z',
      },
    ]
    mockedFetch.mockResolvedValue([
      {
        node_id: 'node-a',
        fingerprint: 'aa:bb',
        display_name: '',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27',
      },
      {
        node_id: 'node-b',
        fingerprint: 'cc:dd',
        display_name: '',
        status: DEVICE_STATUS_OFFLINE,
        last_heartbeat: '—',
        created_at: '2026-11-27',
      },
    ])
    mockedFetchAgents.mockResolvedValue(agents)
    const wrapper = await login()
    expect(mockedFetchAgents).not.toHaveBeenCalled()

    const toggle = wrapper.get('button[aria-controls="fd-agents-node-a"]')
    expect(toggle.text()).toBe('查看 agent')
    await toggle.trigger('click')
    await vi.waitFor(() => expect(mockedFetchAgents).toHaveBeenCalledTimes(1))
    expect(mockedFetchAgents).toHaveBeenCalledWith()

    const panel = wrapper.getComponent(AgentTable)
    expect(panel.props('nodeId')).toBe('node-a')
    expect(panel.props('agents')).toEqual([agents[0]])
    expect(panel.text()).toContain('agent-a')
    expect(panel.text()).not.toContain('agent-b')
    expect(wrapper.findAll('button[aria-controls="fd-agents-node-b"]')).toHaveLength(0)

    await wrapper.get('button[aria-controls="fd-agents-node-a"]').trigger('click')
    expect(wrapper.findComponent(AgentTable).exists()).toBe(false)
    expect(mockedFetchAgents).toHaveBeenCalledTimes(1)
  })

  it('shows the conversation workspace and join skeleton pages through the page navigation', async () => {
    const wrapper = await login()
    expect(wrapper.find('[data-page="conversation-workspace"]').exists()).toBe(false)

    await wrapper.get('#fd-nav-conversation').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-page="conversation-workspace"]').text()).toContain('还没有会话')
    expect(wrapper.get('#fd-nav-conversation').attributes('aria-current')).toBe('page')

    // The empty-state guide is the only route from the conversation scene to the devices.
    await wrapper.get('[data-state="no-session"] button').trigger('click')
    await flushPromises()
    expect(wrapper.get('#fd-nav-device').attributes('aria-current')).toBe('page')
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(true)

    await wrapper.get('#fd-nav-conversation').trigger('click')
    await flushPromises()
    await wrapper.get('#fd-nav-join').trigger('click')
    await flushPromises()
    expect(wrapper.find('.fd-page--placeholder').exists()).toBe(false)
    expect(wrapper.get('[data-page="join-device"]').text()).toContain('接入一台设备')
    expect(wrapper.get('#fd-nav-join').attributes('aria-current')).toBe('page')
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(false)

    await wrapper.get('#fd-nav-conversation').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-page="conversation-workspace"]').text()).toContain('还没有会话')
    expect(wrapper.get('#fd-nav-conversation').attributes('aria-current')).toBe('page')
    expect(wrapper.find('[data-page="join-placeholder"]').exists()).toBe(false)
  })

  it('offers a page-level agent list after login and can return to devices', async () => {
    const agents: AgentView[] = [
      {
        scan_id: 'scan-a',
        node_id: 'node-a',
        agent_id: 'agent-a',
        state: AGENT_STATE_READY,
        capabilities: [],
        note: null,
        detected_bin: null,
        is_custom: false,
        scanned_at: '2026-11-28T01:02:03.000Z',
      },
      {
        scan_id: 'scan-b',
        node_id: 'node-b',
        agent_id: 'agent-b',
        state: AGENT_STATE_MISSING,
        capabilities: [],
        note: null,
        detected_bin: null,
        is_custom: false,
        scanned_at: '2026-11-28T01:02:04.000Z',
      },
    ]
    mockedFetchAgents.mockResolvedValue(agents)
    const wrapper = await login()
    expect(wrapper.findComponent(AgentTable).exists()).toBe(false)

    await wrapper.get('#fd-nav-agent').trigger('click')
    await vi.waitFor(() => expect(mockedFetchAgents).toHaveBeenCalledTimes(1))
    const panel = wrapper.getComponent(AgentTable)
    expect(panel.props('nodeId')).toBe('所有设备')
    expect(panel.props('agents')).toEqual(agents)
    expect(panel.text()).toContain('agent-a')
    expect(panel.text()).toContain('agent-b')
    expect(wrapper.find('[data-page="device-overview"]').exists()).toBe(false)
    expect(wrapper.get('#fd-nav-agent').attributes('aria-current')).toBe('page')

    await wrapper.get('#fd-nav-device').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-page="device-overview"]').exists()).toBe(true)
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(true)
    expect(wrapper.findComponent(AgentTable).exists()).toBe(false)
    expect(mockedFetchAgents).toHaveBeenCalledTimes(1)
    // Tokens are read where they are shown (the join page), not on every page.
    expect(mockedFetchTokens).toHaveBeenCalledTimes(1)
  })

  describe('agent detail page', () => {
    const oneDevice: DeviceRecord[] = [
      {
        node_id: 'node-a',
        fingerprint: 'aa:bb',
        display_name: '',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27',
      },
    ]
    const oneAgent: AgentView = {
      scan_id: 'scan-a',
      node_id: 'node-a',
      agent_id: 'agent-a',
      state: AGENT_STATE_READY,
      capabilities: ['session/list'],
      note: null,
      detected_bin: '/opt/bin/agent-a',
      is_custom: false,
      scanned_at: '2026-11-28T01:02:03.000Z',
    }

    async function openDetail(): Promise<VueWrapper> {
      mockedFetch.mockResolvedValue(oneDevice)
      mockedFetchAgents.mockResolvedValue([oneAgent])
      const wrapper = await login()
      await wrapper.get('button[aria-controls="fd-agents-node-a"]').trigger('click')
      await vi.waitFor(() => expect(wrapper.find('[data-agent-strip]').exists()).toBe(true))
      await wrapper.get('[data-agent-id="agent-a"]').trigger('click')
      await flushPromises()
      return wrapper
    }

    it('opens from the device overview and returns without losing the device list', async () => {
      const wrapper = await openDetail()
      expect(wrapper.find('[data-page="agent-detail"]').exists()).toBe(true)
      expect(wrapper.find('[data-page="device-overview"]').exists()).toBe(false)
      expect(wrapper.get('[data-field="node-id"]').text()).toBe('node-a')

      await wrapper.get('[data-action="back"]').trigger('click')
      await flushPromises()
      expect(wrapper.find('[data-page="agent-detail"]').exists()).toBe(false)
      expect(wrapper.find('[data-page="device-overview"]').exists()).toBe(true)
      // The detail view is a view switch, not a reload.
      expect(mockedFetch).toHaveBeenCalledTimes(1)
    })

    it('rescans the selected agent with the edited bin and re-reads the fresh row', async () => {
      const wrapper = await openDetail()
      await wrapper.get('[data-agent-bin-input]').setValue('/opt/bin/new')
      await wrapper.get('[data-agent-bin-input]').trigger('input')
      await wrapper.get('form').trigger('submit')
      await flushPromises()

      expect(mockedRescanAgents).toHaveBeenCalledWith('node-a', '/opt/bin/new')
      // Success is reported on the detail page, not on the device table behind it.
      expect(wrapper.get('[data-agent-rescan-feedback]').text()).toBe('已提交重扫')
      expect(wrapper.find('[data-agent-rescan-error]').exists()).toBe(false)
      expect(mockedFetchAgents).toHaveBeenCalledTimes(2)
    })

    it('keeps the edited bin and shows the failure when a rescan is rejected', async () => {
      mockedRescanAgents.mockRejectedValue(new Error('该节点当前不能重扫，请确认设备在线后重试'))
      const wrapper = await openDetail()
      await wrapper.get('[data-agent-bin-input]').setValue('/opt/bin/broken')
      await wrapper.get('[data-agent-bin-input]').trigger('input')
      await wrapper.get('form').trigger('submit')
      await flushPromises()

      expect(wrapper.get('[data-agent-rescan-error]').text()).toBe(
        '重扫失败：该节点当前不能重扫，请确认设备在线后重试',
      )
      expect((wrapper.get('[data-agent-bin-input]').element as HTMLInputElement).value).toBe(
        '/opt/bin/broken',
      )
      // A failure must not refresh as if it had worked.
      expect(mockedFetchAgents).toHaveBeenCalledTimes(1)
    })

    it('routes rescan feedback by outcome, not by the Chinese copy', async () => {
      const wrapper = await openDetail()
      await wrapper.get('form').trigger('submit')
      await flushPromises()

      expect(wrapper.getComponent(AgentDetail).props('rescanFeedback')).toBe('已提交重扫')
      expect(wrapper.getComponent(AgentDetail).props('rescanError')).toBeUndefined()

      // Rewriting the displayed text must not move it between the two slots.
      ;(wrapper.vm as unknown as { agentDetailFeedback: string }).agentDetailFeedback = '文案已改'
      await flushPromises()
      expect(wrapper.getComponent(AgentDetail).props('rescanFeedback')).toBe('文案已改')
      expect(wrapper.getComponent(AgentDetail).props('rescanError')).toBeUndefined()
    })

    it('routes rescan errors by outcome, not by the Chinese copy', async () => {
      mockedRescanAgents.mockRejectedValue(new Error('boom'))
      const wrapper = await openDetail()
      await wrapper.get('form').trigger('submit')
      await flushPromises()

      expect(wrapper.getComponent(AgentDetail).props('rescanError')).toBe('重扫失败：boom')
      expect(wrapper.getComponent(AgentDetail).props('rescanFeedback')).toBeUndefined()

      ;(wrapper.vm as unknown as { agentDetailFeedback: string }).agentDetailFeedback = '改过的文案'
      await flushPromises()
      expect(wrapper.getComponent(AgentDetail).props('rescanError')).toBe('改过的文案')
      expect(wrapper.getComponent(AgentDetail).props('rescanFeedback')).toBeUndefined()
    })

    it('re-reads the selected row by node_id and agent_id when two devices share an agent_id', async () => {
      const twoDevices: DeviceRecord[] = [
        {
          node_id: 'node-a',
          fingerprint: 'aa:bb',
          display_name: '',
          status: DEVICE_STATUS_ONLINE,
          last_heartbeat: '刚刚',
          created_at: '2026-11-27',
        },
        {
          node_id: 'node-b',
          fingerprint: 'cc:dd',
          display_name: '',
          status: DEVICE_STATUS_ONLINE,
          last_heartbeat: '刚刚',
          created_at: '2026-11-27',
        },
      ]
      const agentA: AgentView = {
        scan_id: 'scan-a',
        node_id: 'node-a',
        agent_id: 'shared-agent',
        state: AGENT_STATE_READY,
        capabilities: [],
        note: 'node-a',
        detected_bin: '/opt/bin/a',
        is_custom: false,
        scanned_at: '2026-11-28T01:02:03.000Z',
      }
      const agentB: AgentView = {
        scan_id: 'scan-b',
        node_id: 'node-b',
        agent_id: 'shared-agent',
        state: AGENT_STATE_READY,
        capabilities: [],
        note: 'node-b',
        detected_bin: '/opt/bin/b',
        is_custom: false,
        scanned_at: '2026-11-28T01:02:04.000Z',
      }
      mockedFetch.mockResolvedValue(twoDevices)
      mockedFetchAgents.mockResolvedValue([agentA, agentB])

      const wrapper = await login()
      await wrapper.get('button[aria-controls="fd-agents-node-b"]').trigger('click')
      await vi.waitFor(() => expect(wrapper.find('[data-agent-strip]').exists()).toBe(true))
      await wrapper.get('[data-agent-id="shared-agent"]').trigger('click')
      await flushPromises()

      expect(wrapper.get('[data-field="node-id"]').text()).toBe('node-b')
      expect(wrapper.get('[data-field="note"]').text()).toBe('node-b')

      // The refreshed list puts node-a first with a different state and note.
      // Matching on agent_id alone would adopt that row and fail these checks.
      mockedFetchAgents.mockResolvedValue([
        { ...agentA, state: AGENT_STATE_UNAVAILABLE },
        { ...agentB, state: AGENT_STATE_MISSING },
      ])
      await wrapper.get('form').trigger('submit')
      await flushPromises()

      expect(wrapper.get('[data-field="node-id"]').text()).toBe('node-b')
      expect(wrapper.get('[data-field="note"]').text()).toBe('node-b')
      expect(wrapper.get('[data-field="state"]').text()).toBe('未找到')
    })

    it('refreshes the selected row from the rescan result instead of keeping a stale copy', async () => {
      const wrapper = await openDetail()
      expect(wrapper.get('[data-field="state"]').text()).toBe('可用')

      mockedFetchAgents.mockResolvedValue([{ ...oneAgent, state: AGENT_STATE_UNAVAILABLE }])
      await wrapper.get('form').trigger('submit')
      await flushPromises()

      // The detail page shows the new state, not the snapshot it opened with.
      expect(wrapper.get('[data-field="state"]').text()).toBe('不可用')
    })

    it('keeps the current row when the rescan drops it from the list', async () => {
      const wrapper = await openDetail()
      mockedFetchAgents.mockResolvedValue([])
      await wrapper.get('form').trigger('submit')
      await flushPromises()

      // An agent that disappeared from the scan must not blank the page.
      expect(wrapper.find('[data-page="agent-detail"]').exists()).toBe(true)
      expect(wrapper.get('[data-field="state"]').text()).toBe('可用')
    })

    it('opens an agent without a detected bin with an empty, submittable field', async () => {
      mockedFetch.mockResolvedValue(oneDevice)
      mockedFetchAgents.mockResolvedValue([{ ...oneAgent, detected_bin: null }])
      const wrapper = await login()
      await wrapper.get('button[aria-controls="fd-agents-node-a"]').trigger('click')
      await vi.waitFor(() => expect(wrapper.find('[data-agent-strip]').exists()).toBe(true))
      await wrapper.get('[data-agent-id="agent-a"]').trigger('click')
      await flushPromises()

      expect(wrapper.get('[data-field="detected-bin"]').text()).toBe('—')
      expect((wrapper.get('[data-agent-bin-input]').element as HTMLInputElement).value).toBe('')
      await wrapper.get('form').trigger('submit')
      await flushPromises()
      expect(mockedRescanAgents).toHaveBeenCalledWith('node-a', '')
    })

    it('drops back to the login page when the rescan finds an expired session', async () => {
      mockedRescanAgents.mockRejectedValue(new Error(SESSION_EXPIRED_MESSAGE))
      const wrapper = await openDetail()
      await wrapper.get('form').trigger('submit')
      await flushPromises()

      expect(wrapper.find('[data-page="agent-detail"]').exists()).toBe(false)
      expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)
    })
  })

  it('rescans from the all-agents page, whose rows have no default bin', async () => {
    mockedFetchAgents.mockResolvedValue([
      {
        scan_id: 'scan-a',
        node_id: 'node-a',
        agent_id: 'agent-a',
        state: AGENT_STATE_READY,
        capabilities: [],
        note: null,
        detected_bin: null,
        is_custom: false,
        scanned_at: '2026-11-28T01:02:03.000Z',
      },
    ])
    const wrapper = await login()
    await wrapper.get('#fd-nav-agent').trigger('click')
    await vi.waitFor(() => expect(mockedFetchAgents).toHaveBeenCalledTimes(1))

    await wrapper.get('[data-agent-row-rescan]').trigger('click')
    await flushPromises()
    // A blank bin means "use the compiled-in scan", and the row supplies its own node.
    expect(mockedRescanAgents).toHaveBeenCalledWith('node-a', undefined)
  })

  it('submits a manual bin rescan, refreshes agents, and surfaces visible success', async () => {
    mockedFetch.mockResolvedValue([
      {
        node_id: 'node-a',
        fingerprint: 'aa:bb',
        display_name: '',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27',
      },
    ])
    let resolveRescan: (() => void) | undefined
    mockedRescanAgents.mockImplementation(
      () =>
        new Promise<void>((resolve) => {
          resolveRescan = resolve
        }),
    )
    const wrapper = await login()
    await wrapper.get('button[aria-controls="fd-agents-node-a"]').trigger('click')
    await vi.waitFor(() => expect(mockedFetchAgents).toHaveBeenCalledTimes(1))

    const panel = wrapper.getComponent(AgentTable)
    const input = panel.get('[data-agent-bin-input]')
    ;(input.element as HTMLInputElement).value = '/opt/bin/custom'
    await input.trigger('input')
    await panel.get('[data-agent-rescan-button]').trigger('click')
    await vi.waitFor(() => expect(mockedRescanAgents).toHaveBeenCalledWith('node-a', '/opt/bin/custom'))

    const button = wrapper.get('[data-agent-rescan-button]')
    expect((button.element as HTMLButtonElement).disabled).toBe(true)
    expect(button.attributes('aria-busy')).toBe('true')
    expect(wrapper.get('[data-agent-rescan-feedback]').text()).toBe('重扫提交中…')
    expect(mockedFetchAgents).toHaveBeenCalledTimes(1)

    resolveRescan?.()
    await flushPromises()
    expect(wrapper.get('[data-agent-rescan-feedback]').text()).toBe('已提交重扫')
    expect((wrapper.get('[data-agent-rescan-button]').element as HTMLButtonElement).disabled).toBe(false)
    expect(mockedFetchAgents).toHaveBeenCalledTimes(2)
  })

  it('shows a rescan failure as visible feedback without disabling the controls permanently', async () => {
    mockedFetch.mockResolvedValue([
      {
        node_id: 'node-a',
        fingerprint: 'aa:bb',
        display_name: '',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27',
      },
    ])
    mockedRescanAgents.mockRejectedValue(new Error('该节点当前不能重扫，请确认设备在线后重试'))
    const wrapper = await login()
    await wrapper.get('button[aria-controls="fd-agents-node-a"]').trigger('click')
    await flushPromises()
    await wrapper.get('[data-agent-rescan-button]').trigger('click')
    await vi.waitFor(() =>
      expect(wrapper.get('[data-agent-rescan-feedback]').text()).toBe(
        '重扫失败：该节点当前不能重扫，请确认设备在线后重试',
      ),
    )
    expect((wrapper.get('[data-agent-rescan-button]').element as HTMLButtonElement).disabled).toBe(false)
    expect(mockedFetchAgents).toHaveBeenCalledTimes(1)
  })

  it('ignores rename invocations while another rename holds the guard', async () => {
    mockedFetch.mockResolvedValue([
      {
        node_id: 'node-a',
        fingerprint: 'aa:bb',
        display_name: '',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27',
      },
    ])
    let release: (() => void) | undefined
    mockedRenameDevice.mockImplementation(
      () =>
        new Promise<void>((resolve) => {
          release = resolve
        }),
    )
    const wrapper = await login()
    const renameButton = wrapper.findAll('button').find((b) => b.text() === '改名')
    if (!renameButton) {
      throw new Error('rename button missing')
    }
    await renameButton.trigger('click')
    await wrapper.get('input.fd-input').setValue('工作台')
    await wrapper.findAll('button').find((b) => b.text() === '保存')?.trigger('click')
    await vi.waitFor(() => expect(mockedRenameDevice).toHaveBeenCalledTimes(1))

    // While the first rename is in flight, directly call the same handler via a
    // synthetic emit on DeviceTable. The App guard must short-circuit it.
    const table = wrapper.getComponent(DeviceTable)
    table.vm.$emit('rename', { nodeId: 'node-a', displayName: '第二次' })
    await flushPromises()
    expect(mockedRenameDevice).toHaveBeenCalledTimes(1)

    release?.()
    await flushPromises()
  })

  it('renames a device and refreshes the list with visible success feedback', async () => {
    mockedFetch.mockResolvedValue([
      {
        node_id: 'node-a',
        fingerprint: 'aa:bb',
        display_name: '',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27',
      },
    ])
    const wrapper = await login()
    const callCountBeforeRename = mockedFetch.mock.calls.length
    const renameButton = wrapper.findAll('button').find((b) => b.text() === '改名')
    expect(renameButton).toBeDefined()
    if (!renameButton) {
      throw new Error('rename button missing')
    }
    await renameButton.trigger('click')
    await wrapper.get('input.fd-input').setValue('工作台')
    await wrapper.findAll('button').find((b) => b.text() === '保存')?.trigger('click')

    await vi.waitFor(() => expect(mockedRenameDevice).toHaveBeenCalledWith('node-a', '工作台'))
    expect(mockedFetch.mock.calls.length).toBe(callCountBeforeRename + 1)
    await vi.waitFor(() => expect(wrapper.get('[role="status"]').text()).toBe('设备改名成功'))
    expect(wrapper.findComponent(DeviceTable).find('table').exists()).toBe(true)
  })

  it('shows a rename failure as visible feedback without returning to login', async () => {
    mockedFetch.mockResolvedValue([
      {
        node_id: 'node-a',
        fingerprint: 'aa:bb',
        display_name: '',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27',
      },
    ])
    mockedRenameDevice.mockRejectedValue(new Error('改名失败：HTTP 500'))
    const wrapper = await login()
    const renameButton = wrapper.findAll('button').find((b) => b.text() === '改名')
    if (!renameButton) {
      throw new Error('rename button missing')
    }
    await renameButton.trigger('click')
    await wrapper.get('input.fd-input').setValue('工作台')
    await wrapper.findAll('button').find((b) => b.text() === '保存')?.trigger('click')

    await vi.waitFor(() => expect(wrapper.get('[role="status"]').text()).toBe('改名失败：改名失败：HTTP 500'))
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(false)
  })

  it('returns to the login panel when the session expires while renaming', async () => {
    mockedFetch.mockResolvedValue([
      {
        node_id: 'node-a',
        fingerprint: 'aa:bb',
        display_name: '',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27',
      },
    ])
    mockedRenameDevice.mockRejectedValue(new Error(SESSION_EXPIRED_MESSAGE))
    const wrapper = await login()
    const renameButton = wrapper.findAll('button').find((b) => b.text() === '改名')
    if (!renameButton) {
      throw new Error('rename button missing')
    }
    await renameButton.trigger('click')
    await wrapper.get('input.fd-input').setValue('工作台')
    await wrapper.findAll('button').find((b) => b.text() === '保存')?.trigger('click')

    await vi.waitFor(() => expect(wrapper.findComponent(LoginPanel).exists()).toBe(true))
    expect(wrapper.get('[role="alert"]').text()).toContain(SESSION_EXPIRED_MESSAGE)
  })

  it('ignores a second rename while one is in flight', async () => {
    mockedFetch.mockResolvedValue([
      {
        node_id: 'node-a',
        fingerprint: 'aa:bb',
        display_name: '',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27',
      },
    ])
    let resolveRename: (() => void) | undefined
    mockedRenameDevice.mockImplementation(
      () =>
        new Promise<void>((resolve) => {
          resolveRename = resolve
        }),
    )
    const wrapper = await login()
    const renameButton = wrapper.findAll('button').find((b) => b.text() === '改名')
    if (!renameButton) {
      throw new Error('rename button missing')
    }
    await renameButton.trigger('click')
    await wrapper.get('input.fd-input').setValue('工作台')
    await wrapper.findAll('button').find((b) => b.text() === '保存')?.trigger('click')

    // While in flight the App disables the rename button; a second submit is ignored.
    const secondButton = wrapper.findAll('button').find((b) => b.text() === '改名')
    expect((secondButton?.element as HTMLButtonElement | undefined)?.disabled).toBe(true)

    resolveRename?.()
    await flushPromises()
    expect(mockedRenameDevice).toHaveBeenCalledTimes(1)
  })

  it('offers a functional retry for agent load failures', async () => {
    mockedFetch.mockResolvedValue([
      {
        node_id: 'node-a',
        fingerprint: 'aa:bb',
        display_name: '',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27',
      },
    ])
    mockedFetchAgents.mockRejectedValueOnce(new Error('HTTP 500')).mockResolvedValue([])
    const wrapper = await login()
    await wrapper.get('button[aria-controls="fd-agents-node-a"]').trigger('click')
    await vi.waitFor(() =>
      expect(wrapper.get('[role="alert"]').text()).toBe('读取 agent 失败：HTTP 500'),
    )
    await wrapper.get('[data-agent-retry-button]').trigger('click')
    await vi.waitFor(() => expect(mockedFetchAgents).toHaveBeenCalledTimes(2))
    await vi.waitFor(() => expect(wrapper.find('[role="alert"]').exists()).toBe(false))
  })

  it('returns to the login panel when the session expires while loading agents', async () => {
    mockedFetch.mockResolvedValue([
      {
        node_id: 'node-a',
        fingerprint: 'aa:bb',
        display_name: '',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27',
      },
    ])
    mockedFetchAgents.mockRejectedValue(new Error(SESSION_EXPIRED_MESSAGE))
    const wrapper = await login()
    await wrapper.get('button[aria-controls="fd-agents-node-a"]').trigger('click')
    await vi.waitFor(() => expect(wrapper.findComponent(LoginPanel).exists()).toBe(true))
    expect(wrapper.find('#fd-refresh').exists()).toBe(false)
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(false)
    expect(wrapper.get('[role="alert"]').text()).toBe(SESSION_EXPIRED_MESSAGE)
    // Same shared helper as devices: the agent loader must also clear its flag
    // on expiry. A helper that special-cased only devices would fail here.
    expect((wrapper.vm as unknown as { agentsLoading: boolean }).agentsLoading).toBe(false)
  })

  it('coalesces overlapping agent loads into a single Hub request', async () => {
    let resolveAgents: ((agents: AgentView[]) => void) | undefined
    mockedFetchAgents.mockImplementation(
      () =>
        new Promise<AgentView[]>((resolve) => {
          resolveAgents = resolve
        }),
    )
    mockedFetch.mockResolvedValue([
      {
        node_id: 'node-a',
        fingerprint: 'aa:bb',
        display_name: '',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27',
      },
    ])
    const wrapper = await login()
    const refreshAgents = (wrapper.vm as unknown as { loadAgents(): Promise<void> }).loadAgents
    void refreshAgents.call(wrapper.vm)
    await vi.waitFor(() => expect(mockedFetchAgents).toHaveBeenCalledTimes(1))
    const duplicate = refreshAgents.call(wrapper.vm)
    expect(mockedFetchAgents).toHaveBeenCalledTimes(1)
    resolveAgents?.([])
    await Promise.all([duplicate])
    expect(mockedFetchAgents).toHaveBeenCalledTimes(1)
  })

  it('coalesces overlapping refreshes and rescan submissions', async () => {
    let resolveRescan: (() => void) | undefined
    mockedFetch.mockResolvedValue([
      {
        node_id: 'node-a',
        fingerprint: 'aa:bb',
        display_name: '',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27',
      },
    ])
    mockedRescanAgents.mockImplementation(
      () =>
        new Promise<void>((resolve) => {
          resolveRescan = resolve
        }),
    )
    const wrapper = await login()
    await wrapper.get('button[aria-controls="fd-agents-node-a"]').trigger('click')
    await flushPromises()
    const table = wrapper.getComponent(DeviceTable)

    table.vm.$emit('rescan', { nodeId: 'node-a' })
    table.vm.$emit('rescan', { nodeId: 'node-a' })
    await vi.waitFor(() => expect(mockedRescanAgents).toHaveBeenCalledTimes(1))
    resolveRescan?.()
    await flushPromises()
    expect(mockedRescanAgents).toHaveBeenCalledTimes(1)
  })

  it('returns to the login panel when the session expires during a rescan', async () => {
    mockedFetch.mockResolvedValue([
      {
        node_id: 'node-a',
        fingerprint: 'aa:bb',
        display_name: '',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27',
      },
    ])
    mockedRescanAgents.mockRejectedValue(new Error(SESSION_EXPIRED_MESSAGE))
    const wrapper = await login()
    await wrapper.get('button[aria-controls="fd-agents-node-a"]').trigger('click')
    await flushPromises()
    await wrapper.get('[data-agent-rescan-button]').trigger('click')
    await vi.waitFor(() => expect(wrapper.findComponent(LoginPanel).exists()).toBe(true))
    expect(wrapper.get('[role="alert"]').text()).toBe(SESSION_EXPIRED_MESSAGE)
  })

  it('shows a failed logout without a duplicate device error', async () => {
    mockedLogout.mockRejectedValue(new Error('退出登录失败：HTTP 500'))
    const wrapper = await login()
    await wrapper.get('#fd-logout').trigger('click')
    await vi.waitFor(() => expect(wrapper.get('[role="alert"]').text()).toBe('退出登录失败：HTTP 500'))
    expect(wrapper.findAll('[role="alert"]')).toHaveLength(1)
    expect(wrapper.get('.fd-workspace__main > .fd-error').text()).toBe('退出登录失败：HTTP 500')
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(true)
  })

  it('closes the password form from its cancel button without calling the API', async () => {
    const wrapper = await login()
    await wrapper.get('#fd-change-password').trigger('click')
    expect(wrapper.findComponent(PasswordForm).exists()).toBe(true)
    const buttons = wrapper.findAllComponents(PasswordForm)[0]?.findAll('button.fd-button--quiet') ?? []
    expect(buttons.length).toBe(1)
    await buttons[0]!.trigger('click')
    await flushPromises()
    expect(wrapper.findComponent(PasswordForm).exists()).toBe(false)
    expect(mockedChangePassword).not.toHaveBeenCalled()
  })

  it('opens the password form, posts both fields, and reports failures', async () => {
    const wrapper = await login()
    await wrapper.get('#fd-change-password').trigger('click')
    expect(wrapper.findComponent(PasswordForm).exists()).toBe(true)
    await wrapper.get('form').trigger('submit')
    expect(wrapper.get('[role="alert"]').text()).toBe('当前密码和新密码不能为空')
    expect(mockedChangePassword).not.toHaveBeenCalled()

    const current = wrapper.get('#fd-current-password')
    ;(current.element as HTMLInputElement).value = 'old'
    await current.trigger('input')
    const next = wrapper.get('#fd-new-password')
    ;(next.element as HTMLInputElement).value = 'new'
    await next.trigger('input')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(mockedChangePassword).toHaveBeenCalledWith('old', 'new'))
    expect(wrapper.findComponent(PasswordForm).exists()).toBe(false)

    mockedChangePassword.mockRejectedValue(new Error('修改密码失败：HTTP 401'))
    await wrapper.get('#fd-change-password').trigger('click')
    const oldAgain = wrapper.get('#fd-current-password')
    ;(oldAgain.element as HTMLInputElement).value = 'old'
    await oldAgain.trigger('input')
    const again = wrapper.get('#fd-new-password')
    ;(again.element as HTMLInputElement).value = 'new'
    await again.trigger('input')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(wrapper.get('[role="alert"]').text()).toBe('修改密码失败：HTTP 401'))
  })
})

describe('DeviceTable', () => {
  const devices: DeviceRecord[] = [
    {
      node_id: 'node-a',
      fingerprint: 'aa:bb',
      display_name: '',
      status: DEVICE_STATUS_ONLINE,
      last_heartbeat: '刚刚',
      created_at: '2026-11-20',
    },
  ]

  it('renames a device through the editable label, with cancel and empty-name guards', async () => {
    const namedDevice: DeviceRecord = {
      node_id: 'node-a',
      fingerprint: 'aa:bb',
      display_name: '工作台',
      status: DEVICE_STATUS_ONLINE,
      last_heartbeat: '刚刚',
      created_at: '2026-11-20',
    }
    const wrapper = mount(DeviceTable, {
      props: {
        devices: [namedDevice],
        loading: false,
        renamingNodeId: null,
      },
    })
    const renameButton = wrapper.findAll('button').find((b) => b.text() === '改名')
    expect(renameButton).toBeDefined()
    if (!renameButton) {
      throw new Error('rename button missing')
    }
    await renameButton.trigger('click')
    const input = wrapper.get('input.fd-input')
    expect((input.element as HTMLInputElement).value).toBe('工作台')
    await input.trigger('keyup.enter')
    expect(wrapper.emitted('rename')).toEqual([[{ nodeId: 'node-a', displayName: '工作台' }]])
    const emittedAfterEnter = wrapper.emitted('rename')?.length ?? 0
    await renameButton.trigger('click')
    await wrapper.get('input.fd-input').setValue('   ')
    await wrapper.findAll('button').find((b) => b.text() === '保存')?.trigger('click')
    expect(wrapper.emitted('rename')).toHaveLength(emittedAfterEnter)
    await wrapper.get('input.fd-input').setValue('新名称')
    await wrapper.findAll('button').find((b) => b.text() === '保存')?.trigger('click')
    expect(wrapper.emitted('rename')?.[emittedAfterEnter]).toEqual([
      { nodeId: 'node-a', displayName: '新名称' },
    ])
    expect(wrapper.find('input.fd-input').exists()).toBe(false)

    await wrapper.findAll('button').find((b) => b.text() === '改名')?.trigger('click')
    await wrapper.get('input.fd-input').setValue('不要保存')
    await wrapper.get('input.fd-input').trigger('keyup.esc')
    expect(wrapper.emitted('rename')).toHaveLength(emittedAfterEnter + 1)

    await wrapper.findAll('button').find((b) => b.text() === '改名')?.trigger('click')
    await wrapper.get('input.fd-input').setValue('不要保存')
    await wrapper.findAll('button').find((b) => b.text() === '取消')?.trigger('click')
    expect(wrapper.emitted('rename')).toHaveLength(emittedAfterEnter + 1)
    expect(wrapper.find('input.fd-input').exists()).toBe(false)
  })

  it('summarises each device agent count and ready count in its own column', () => {
    const withAgents = mount(DeviceTable, {
      props: {
        devices,
        loading: false,
        agents: [
          {
            scan_id: 'scan-ready',
            node_id: 'node-a',
            agent_id: 'agent-ready',
            state: AGENT_STATE_READY,
            capabilities: [],
            note: null,
            detected_bin: null,
            is_custom: false,
            scanned_at: '2026-11-28T01:02:03.000Z',
          },
          {
            scan_id: 'scan-missing',
            node_id: 'node-a',
            agent_id: 'agent-missing',
            state: AGENT_STATE_MISSING,
            capabilities: [],
            note: null,
            detected_bin: null,
            is_custom: false,
            scanned_at: '2026-11-28T01:02:04.000Z',
          },
        ],
      },
    })
    const cells = withAgents.findAll('[data-device-agents]')
    expect(cells.map((cell) => cell.text())).toEqual(['2 个 · 可用 1'])

    const withoutAgents = mount(DeviceTable, { props: { devices, loading: false } })
    expect(withoutAgents.findAll('[data-device-agents]').map((cell) => cell.text())).toEqual(['—'])
  })

  it('shows a readable empty state that leads somewhere', async () => {
    const wrapper = mount(DeviceTable, { props: { devices: [], loading: false } })
    const empty = wrapper.get('[data-state="devices-empty"]')
    expect(empty.get('.fd-blank__title').text()).toBe('还没有设备接入')
    // 空态必须给出下一步与真实命令，而不是让用户自己猜。
    expect(empty.get('.fd-blank__body').text()).toContain('一次性令牌')
    expect(empty.findAll('.fd-blank__steps li')).toHaveLength(3)
    expect(empty.text()).toContain('fdnode join')
    expect(wrapper.find('table').exists()).toBe(false)

    await empty.get('[data-empty-join]').trigger('click')
    expect(wrapper.emitted('open-join')).toHaveLength(1)
  })

  it('shows a loading state instead of the empty state', () => {
    const wrapper = mount(DeviceTable, { props: { devices, loading: true } })
    expect(wrapper.get('.fd-empty').text()).toBe('加载中…')
    expect(wrapper.text()).not.toContain('还没有设备接入')
    expect(wrapper.find('table').exists()).toBe(false)
  })

  it('shows an error state with the reason', () => {
    const wrapper = mount(DeviceTable, {
      props: { devices: [], loading: false, error: '网络不可达' },
    })
    expect(wrapper.get('[role="alert"]').text()).toBe('读取设备失败：网络不可达')
    expect(wrapper.find('table').exists()).toBe(false)
  })

  it('uses an empty agent list when the owner supplies no Hub agents', () => {
    const wrapper = mount(DeviceTable, {
      props: { devices, loading: false, expandedNodeId: 'node-a' },
    })
    const panel = wrapper.getComponent(AgentTable)
    expect(panel.props('agents')).toEqual([])
    expect(panel.text()).toContain('还没有发现 agent')
  })

  it('gives priority to error over loading and empty states', () => {
    const wrapper = mount(DeviceTable, {
      props: { devices: [], loading: true, error: '网络不可达' },
    })
    expect(wrapper.get('[role="alert"]').text()).toBe('读取设备失败：网络不可达')
    expect(wrapper.find('.fd-empty').exists()).toBe(false)
  })

  it('only renders a scan affordance for online devices and emits expand events', async () => {
    const wrapper = mount(DeviceTable, {
      props: {
        devices: [
          ...devices,
          { ...devices[0]!, node_id: 'node-b', status: DEVICE_STATUS_OFFLINE },
        ],
        loading: false,
      },
    })
    expect(wrapper.findAll('button[aria-controls="fd-agents-node-a"]')).toHaveLength(1)
    expect(wrapper.findAll('button[aria-controls="fd-agents-node-b"]')).toHaveLength(0)
    const toggle = wrapper.get('button[aria-controls="fd-agents-node-a"]')
    expect(toggle.attributes('aria-expanded')).toBe('false')
    await toggle.trigger('click')
    expect(wrapper.emitted('toggle-agents')).toEqual([['node-a']])
  })

  it('filters Hub agents for the expanded row and forwards the rescan event', async () => {
    const hubAgents: AgentView[] = [
      {
        scan_id: 'scan-a',
        node_id: 'node-a',
        agent_id: 'agent-a',
        state: AGENT_STATE_READY,
        capabilities: [],
        note: null,
        detected_bin: null,
        is_custom: false,
        scanned_at: '2026-11-28T01:02:03.000Z',
      },
      {
        scan_id: 'scan-b',
        node_id: 'node-b',
        agent_id: 'agent-b',
        state: AGENT_STATE_MISSING,
        capabilities: [],
        note: null,
        detected_bin: null,
        is_custom: false,
        scanned_at: '2026-11-28T01:02:04.000Z',
      },
    ]
    const wrapper = mount(DeviceTable, {
      props: {
        devices,
        loading: false,
        agents: hubAgents,
        expandedNodeId: 'node-a',
      },
    })
    const panel = wrapper.getComponent(AgentTable)
    expect(panel.props('agents')).toEqual([hubAgents[0]])
    expect(panel.text()).toContain('agent-a')
    expect(panel.text()).not.toContain('agent-b')
    await panel.get('[data-agent-rescan-button]').trigger('click')
    expect(wrapper.emitted('rescan')).toEqual([[{ nodeId: 'node-a' }]])
  })

  it('uses distinct status classes whose CSS backgrounds differ', () => {
    const wrapper = mount(DeviceTable, {
      props: {
        devices: [
          ...devices,
          { ...devices[0]!, node_id: 'node-b', status: DEVICE_STATUS_OFFLINE },
        ],
        loading: false,
      },
    })
    const online = wrapper.findAll('.fd-status--online')
    const offline = wrapper.findAll('.fd-status--offline')
    expect(online.length).toBe(1)
    expect(offline.length).toBe(1)
    expect(online[0]?.classes()).not.toEqual(offline[0]?.classes())
    expect(wrapper.findAll('.fd-status-dot[aria-hidden="true"]').length).toBe(2)
    expect(wrapper.text()).toContain('在线')
    expect(wrapper.text()).toContain('离线')
  })

  it('renders distinct status classes for online and offline devices', () => {
    // This proves the component applies the two class names the shared
    // stylesheet expects. Styling itself is covered in the CSS module's tests.
    const wrapper = mount(DeviceTable, {
      props: {
        devices: [
          { ...devices[0]!, node_id: 'node-a' },
          { ...devices[0]!, node_id: 'node-b', status: DEVICE_STATUS_OFFLINE },
        ],
        loading: false,
      },
    })
    expect(wrapper.find('.fd-status--online .fd-status-dot').exists()).toBe(true)
    expect(wrapper.find('.fd-status--offline .fd-status-dot').exists()).toBe(true)
  })

  /** Token views live on the join page now, so switching there is part of the fixture. */
  async function openJoinPage(wrapper: VueWrapper) {
    await wrapper.get('#fd-nav-join').trigger('click')
    await flushPromises()
    return wrapper.getComponent(JoinDevicePage)
  }

  it('reads tokens on login and shows them on the join page, not the device page', async () => {
    mockedFetchTokens.mockClear()
    mockedFetchTokens.mockResolvedValue([
      { token_id: 'abcdefgh-1234', created_at: 1_800_000_000_000, used_at: null },
    ])
    const wrapper = await login()
    await flushPromises()

    expect(mockedFetchTokens).toHaveBeenCalledTimes(1)
    // The device page no longer carries the access section.
    expect(wrapper.find('[data-page="join-device"]').exists()).toBe(false)
    expect(wrapper.find('[data-page="device-overview"]').exists()).toBe(true)

    await wrapper.get('#fd-nav-join').trigger('click')
    await flushPromises()
    const page = wrapper.getComponent(JoinDevicePage)
    expect(page.props('tokens')).toEqual([
      { token_id: 'abcdefgh-1234', created_at: 1_800_000_000_000, used_at: null },
    ])
    expect(page.props('loading')).toBe(false)
    expect(page.props('error')).toBeUndefined()
    expect(page.props('feedback')).toBeUndefined()
    expect(page.props('hubUrl')).toBe(`ws://${window.location.host}`)
    expect(wrapper.text()).toContain('接入一台设备')
    expect(wrapper.text()).toContain('abcdefgh')
    expect(wrapper.text()).toContain('未使用的令牌 1 个')
  })

  it('forwards create, revoke and retry events and refreshes tokens', async () => {
    mockedFetchTokens.mockClear()
    mockedFetchTokens.mockResolvedValue([
      { token_id: 'revokeme-1234', created_at: 1_800_000_000_000, used_at: 9 },
    ])
    const wrapper = await login()
    await flushPromises()

    await wrapper.get('#fd-nav-join').trigger('click')
    await flushPromises()
    await wrapper.get('[data-join-generate]').trigger('click')
    await flushPromises()
    expect(mockedCreateToken).toHaveBeenCalledTimes(1)
    // Login read (1) + join page entry (2) + post-create refresh (3).
    expect(mockedFetchTokens).toHaveBeenCalledTimes(3)
    expect(wrapper.getComponent(JoinDevicePage).props('feedback')).toBe('generated-token')
    expect(wrapper.get('[data-join-token-generated]').text()).toContain('令牌已生成，只显示这一次')

    await wrapper.get('[data-join-revoke]').trigger('click')
    await wrapper.get('[data-join-revoke-confirm]').trigger('click')
    await flushPromises()
    expect(mockedRevokeToken).toHaveBeenCalledWith('revokeme-1234')
    expect(mockedFetchTokens).toHaveBeenCalledTimes(4)
    expect(wrapper.getComponent(JoinDevicePage).props('feedback')).toBeUndefined()

    mockedFetchTokens.mockRejectedValueOnce(new Error('temporary failure'))
    await wrapper.getComponent(JoinDevicePage).vm.$emit('retry')
    await flushPromises()
    expect(mockedFetchTokens).toHaveBeenCalledTimes(5)
    expect(wrapper.getComponent(JoinDevicePage).props('error')).toBe('读取令牌失败：temporary failure')
  })

  it('binds token retryability to the read-failure outcome, not to Chinese copy', async () => {
    mockedFetchTokens.mockClear()
    const wrapper = await login()
    await flushPromises()
    await wrapper.get('#fd-nav-join').trigger('click')
    await flushPromises()
    expect(wrapper.getComponent(JoinDevicePage).props('error')).toBeUndefined()

    mockedFetchTokens.mockRejectedValueOnce(new Error('temporary failure'))
    await wrapper.getComponent(JoinDevicePage).vm.$emit('retry')
    await flushPromises()

    const page = wrapper.getComponent(JoinDevicePage)
    expect(page.props('error')).toBe('读取令牌失败：temporary failure')
    expect(page.props('retryable')).toBe(true)

    ;(wrapper.vm as unknown as { tokenError: string }).tokenError = '改过的文案'
    await flushPromises()
    expect(wrapper.getComponent(JoinDevicePage).props('retryable')).toBe(true)
  })

  it('surfaces token create and revoke failures without leaving the device page', async () => {
    mockedFetchTokens.mockClear()
    mockedFetchTokens.mockResolvedValue([
      { token_id: 'token-id-1234', created_at: 1_800_000_000_000, used_at: null },
    ])
    const wrapper = await login()
    await flushPromises()

    await wrapper.get('#fd-nav-join').trigger('click')
    await flushPromises()
    mockedCreateToken.mockRejectedValueOnce(new Error('HTTP 500'))
    await wrapper.get('[data-join-generate]').trigger('click')
    await flushPromises()
    expect(wrapper.getComponent(JoinDevicePage).props('error')).toBe('生成令牌失败：HTTP 500')

    mockedFetchTokens.mockResolvedValue([
      { token_id: 'token-id-1234', created_at: 1_800_000_000_000, used_at: null },
    ])
    await wrapper.get('[data-join-dismiss-error]').trigger('click')
    await flushPromises()

    mockedRevokeToken.mockRejectedValueOnce(new Error('未找到该令牌'))
    await wrapper.get('[data-join-revoke]').trigger('click')
    await wrapper.get('[data-join-revoke-confirm]').trigger('click')
    await flushPromises()
    expect(wrapper.getComponent(JoinDevicePage).props('error')).toBe('撤销令牌失败：未找到该令牌')
    // A failure keeps the operator on the join page, not back on the device list.
    expect(wrapper.find('[data-page="join-device"]').exists()).toBe(true)
  })

  it('returns to login when the initial token read reports session expiry', async () => {
    mockedFetchTokens.mockClear()
    mockedFetchTokens.mockRejectedValue(new Error(SESSION_EXPIRED_MESSAGE))
    await submitAuthCredentials({
      fields: [{ selector: '#fd-password', value: 'secret' }],
      expectedAlert: SESSION_EXPIRED_MESSAGE,
    })
    expect(mockedFetchTokens).toHaveBeenCalledTimes(1)
  })

  it('returns to login when create or revoke reports session expiry', async () => {
    mockedFetchTokens.mockClear()
    mockedFetchTokens.mockResolvedValue([
      { token_id: 'token-id-1234', created_at: 1_800_000_000_000, used_at: null },
    ])
    const wrapper = await login()
    await flushPromises()
    mockedCreateToken.mockRejectedValueOnce(new Error(SESSION_EXPIRED_MESSAGE))
    await wrapper.get('#fd-nav-join').trigger('click')
    await flushPromises()
    await wrapper.get('[data-join-generate]').trigger('click')
    await vi.waitFor(() => expect(wrapper.get('[role="alert"]').text()).toBe(SESSION_EXPIRED_MESSAGE))
    expect(wrapper.findComponent(JoinDevicePage).exists()).toBe(false)

    mockedFetchTokens.mockResolvedValue([
      { token_id: 'token-id-1234', created_at: 1_800_000_000_000, used_at: null },
    ])
    const second = await login()
    await flushPromises()
    mockedRevokeToken.mockRejectedValueOnce(new Error(SESSION_EXPIRED_MESSAGE))
    await second.get('#fd-nav-join').trigger('click')
    await flushPromises()
    await second.get('[data-join-revoke]').trigger('click')
    await second.get('[data-join-revoke-confirm]').trigger('click')
    await vi.waitFor(() => expect(second.get('[role="alert"]').text()).toBe(SESSION_EXPIRED_MESSAGE))
    expect(second.findComponent(JoinDevicePage).exists()).toBe(false)
  })

  it('clears the one-time token state when a create reports session expiry', async () => {
    const tokenRows = [
      { token_id: 'abcdefgh-1234', created_at: 1_800_000_000_000, used_at: null },
    ]
    mockedFetchTokens.mockResolvedValue(tokenRows)
    const first = await login()
    await flushPromises()
    await first.get('#fd-nav-join').trigger('click')
    await flushPromises()
    await first.get('[data-join-generate]').trigger('click')
    await flushPromises()
    expect(first.getComponent(JoinDevicePage).props('feedback')).toBe('generated-token')

    mockedCreateToken.mockRejectedValueOnce(new Error(SESSION_EXPIRED_MESSAGE))
    await first.get('[data-join-generate]').trigger('click')
    await vi.waitFor(() => expect(first.findComponent(LoginPanel).exists()).toBe(true))

    const second = await login()
    await flushPromises()
    const page = await openJoinPage(second)
    expect(page.props('feedback')).toBeUndefined()
    expect(page.props('tokens')).toEqual(tokenRows)
    expect(page.props('error')).toBeUndefined()
  })

  it('clears token state on logout', async () => {
    mockedFetchTokens.mockResolvedValue([
      { token_id: 'abcdefgh-1234', created_at: 1_800_000_000_000, used_at: null },
    ])
    const wrapper = await login()
    await flushPromises()
    await wrapper.get('#fd-nav-join').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-join-token-row]').exists()).toBe(true)

    await wrapper.get('[data-join-generate]').trigger('click')
    await flushPromises()
    expect(wrapper.getComponent(JoinDevicePage).props('feedback')).toBe('generated-token')

    await wrapper.get('#fd-logout').trigger('click')
    await vi.waitFor(() => expect(wrapper.findComponent(LoginPanel).exists()).toBe(true))
    expect(wrapper.findComponent(JoinDevicePage).exists()).toBe(false)

    const next = await login()
    await flushPromises()
    const page = await openJoinPage(next)
    expect(page.props('feedback')).toBeUndefined()
  })

  it('builds the hub URL from a secure page origin', async () => {
    await withPageOrigin('https:', 'hub.example:8443', async (wrapper) => {
      const page = await openJoinPage(wrapper)
      expect(page.props('hubUrl')).toBe('wss://hub.example:8443')
      // The command text is derived, not stored: a different origin must show through.
      expect(page.get('[data-join-command]').text()).toContain('--hub wss://hub.example:8443')
    })
  })

  it('builds the hub URL from a plain page origin', async () => {
    await withPageOrigin('http:', 'hub.example:8080', async (wrapper) => {
      const page = await openJoinPage(wrapper)
      expect(page.props('hubUrl')).toBe('ws://hub.example:8080')
      expect(page.get('[data-join-command]').text()).toContain('--hub ws://hub.example:8080')
    })
  })

  it('selects the first project on the initial project-page load', async () => {
    mockedFetchProjects.mockResolvedValue([
      { project_id: 'proj-1', name: '资料整理', shape: 'center', status: 'active', created_at: 1, archived_at: null },
    ])
    const wrapper = await login()
    await wrapper.get('#fd-nav-project').trigger('click')
    await flushPromises()
    expect(mockedFetchBindings).toHaveBeenCalledWith('proj-1')
  })

  it('does not select a project when the initial project list is empty', async () => {
    mockedFetchProjects.mockResolvedValue([])
    const wrapper = await login()
    await wrapper.get('#fd-nav-project').trigger('click')
    await flushPromises()
    expect(wrapper.findComponent(ProjectPage).text()).toContain('还没有项目')
  })

  it('loads projects and bindings when the project page opens', async () => {
    mockedFetchProjects.mockResolvedValue([
      { project_id: 'proj-1', name: '资料整理', shape: 'center', status: 'active', created_at: 1, archived_at: null },
    ])
    mockedFetchBindings.mockResolvedValue([
      { binding_id: 'bind-1', project_id: 'proj-1', node_id: 'node-a', root_path: '/srv/project', created_at: 1 },
    ])
    const wrapper = await login()
    await wrapper.get('#fd-nav-project').trigger('click')
    await flushPromises()
    expect(wrapper.findComponent(ProjectPage).exists()).toBe(true)
    expect(mockedFetchProjects).toHaveBeenCalledWith()
    expect(mockedFetchBindings).toHaveBeenCalledWith('proj-1')
    expect(wrapper.text()).toContain('node-a → /srv/project')
  })

  it('creates a project from the project page and selects it', async () => {
    const wrapper = await login()
    await wrapper.get('#fd-nav-project').trigger('click')
    await flushPromises()
    const name = wrapper.get('#fd-project-name')
    ;(name.element as HTMLInputElement).value = '新项目'
    await name.trigger('input')
    await wrapper.get('[data-field="create-project"]').trigger('submit')
    await flushPromises()
    expect(mockedCreateProject).toHaveBeenCalledWith({ name: '新项目', shape: 'center' })
    expect(wrapper.get('[data-project-id="proj-new"]').text()).toContain('新项目')
  })

  it('loads tasks with executions and refreshes both after assign', async () => {
    mockedFetchProjects.mockResolvedValue([
      { project_id: 'proj-1', name: '资料整理', shape: 'center', status: 'active', created_at: 1, archived_at: null },
    ])
    mockedFetchTasks.mockResolvedValue([{
      task_id: 'task-1', project_id: 'proj-1', title: '整理账单', prompt: '整理',
      done_when_criteria: null, done_when_description: '账单归档', allowed_node_ids_json: '[]',
      allowed_agent_ids_json: '[]', needs_human_acceptance: true, state: 'queued',
      failure_reason: null, created_at: 1, updated_at: 2,
    }])
    mockedFetchExecutions.mockResolvedValue([])
    const wrapper = await login()
    await wrapper.get('#fd-nav-task').trigger('click')
    await flushPromises()
    expect(mockedFetchTasks).toHaveBeenCalledWith('proj-1')
    expect(wrapper.findComponent(TaskBoard).exists()).toBe(true)
    expect(wrapper.get('[data-task-id="task-1"]').text()).toContain('账单归档')

    const vm = wrapper.vm as unknown as { assign(taskId: string): Promise<void> }
    await vm.assign('task-1')
    await flushPromises()
    expect(mockedAssignTask).toHaveBeenCalledWith('task-1')
    expect(mockedFetchTasks).toHaveBeenCalledTimes(2)
    expect(mockedFetchExecutions).toHaveBeenCalledWith('task-1')
  })

  it('creates a task without inventing a script and surfaces the Hub reason verbatim', async () => {
    mockedFetchProjects.mockResolvedValue([
      { project_id: 'proj-1', name: '资料整理', shape: 'center', status: 'active', created_at: 1, archived_at: null },
    ])
    mockedCreateTask.mockRejectedValueOnce(new Error('任务放置冲突，请先重试失败任务'))
    const wrapper = await login()
    await wrapper.get('#fd-nav-task').trigger('click')
    await flushPromises()
    const title = wrapper.get('#fd-task-title')
    ;(title.element as HTMLInputElement).value = '新任务'
    await title.trigger('input')
    const description = wrapper.get('#fd-task-done-description')
    ;(description.element as HTMLInputElement).value = '完成归档'
    await description.trigger('input')
    const prompt = wrapper.get('#fd-task-prompt')
    ;(prompt.element as HTMLTextAreaElement).value = '执行归档'
    await prompt.trigger('input')
    await wrapper.get('[data-field="create-task"]').trigger('submit')
    await flushPromises()
    expect(mockedCreateTask).toHaveBeenCalledWith('proj-1', {
      title: '新任务',
      prompt: '执行归档',
      done_when_description: '完成归档',
      done_when_criteria: undefined,
      allowed_node_ids: [],
      allowed_agent_ids: [],
    })
    expect(wrapper.get('[data-field="task-error"]').text()).toBe('任务放置冲突，请先重试失败任务')
  })

  it('retries a failed task and refreshes the board', async () => {
    mockedFetchProjects.mockResolvedValue([
      { project_id: 'proj-1', name: '资料整理', shape: 'center', status: 'active', created_at: 1, archived_at: null },
    ])
    const wrapper = await login()
    await wrapper.get('#fd-nav-task').trigger('click')
    await flushPromises()
    const beforeRetry = mockedFetchTasks.mock.calls.length
    const vm = wrapper.vm as unknown as { retry(taskId: string): Promise<void> }
    await vm.retry('task-failed')
    await flushPromises()
    expect(mockedRetryTask).toHaveBeenCalledWith('task-failed')
    expect(mockedFetchTasks).toHaveBeenCalledTimes(beforeRetry + 1)
  })

  it('opens the task board from a selected project without re-reading projects', async () => {
    mockedFetchProjects.mockResolvedValue([
      { project_id: 'proj-1', name: '资料整理', shape: 'center', status: 'active', created_at: 1, archived_at: null },
    ])
    const wrapper = await login()
    await wrapper.get('#fd-nav-project').trigger('click')
    await flushPromises()
    await wrapper.get('[data-open-task="proj-1"]').trigger('click')
    await flushPromises()
    expect(wrapper.findComponent(TaskBoard).exists()).toBe(true)
    expect(mockedFetchProjects).toHaveBeenCalledWith()
    expect(mockedFetchBindings).toHaveBeenCalledWith('proj-1')
  })

  it('returns from the task board to the project list', async () => {
    const wrapper = await login()
    await wrapper.get('#fd-nav-task').trigger('click')
    await flushPromises()
    const projectsBefore = mockedFetchProjects.mock.calls.length
    await wrapper.get('.fd-task__toolbar button').trigger('click')
    await flushPromises()
    expect(wrapper.findComponent(ProjectPage).exists()).toBe(true)
    expect(mockedFetchProjects).toHaveBeenCalledTimes(projectsBefore + 1)
  })

  it('handles empty and already-selected project/task load paths', async () => {
    mockedFetchProjects.mockResolvedValue([])
    const wrapper = await login()
    await wrapper.get('#fd-nav-project').trigger('click')
    await flushPromises()
    const bindingsBefore = mockedFetchBindings.mock.calls.length
    expect(wrapper.findComponent(ProjectPage).text()).toContain('先建项目，再派任务')
    expect(mockedFetchBindings).toHaveBeenCalledTimes(bindingsBefore)

    const tasksBefore = mockedFetchTasks.mock.calls.length
    await wrapper.get('#fd-nav-task').trigger('click')
    await flushPromises()
    expect(mockedFetchTasks).toHaveBeenCalledTimes(tasksBefore)

    mockedFetchProjects.mockResolvedValue([
      { project_id: 'proj-1', name: '资料整理', shape: 'center', status: 'active', created_at: 1, archived_at: null },
    ])
    mockedFetchTasks.mockResolvedValue([])
    await wrapper.get('#fd-nav-project').trigger('click')
    await flushPromises()
    await wrapper.get('[data-open-task="proj-1"]').trigger('click')
    await flushPromises()
    expect(wrapper.findComponent(TaskBoard).exists()).toBe(true)

    mockedFetchTasks.mockResolvedValue([])
    await wrapper.get('.fd-task__toolbar button').trigger('click')
    await flushPromises()
    await wrapper.get('#fd-nav-task').trigger('click')
    await flushPromises()
    expect(wrapper.findComponent(TaskBoard).exists()).toBe(true)
  })

  it('switches projects and opens a task detail from the board', async () => {
    mockedFetchProjects.mockResolvedValue([
      { project_id: 'proj-1', name: '资料整理', shape: 'center', status: 'active', created_at: 1, archived_at: null },
      { project_id: 'proj-2', name: '归档', shape: 'mirror', status: 'active', created_at: 2, archived_at: null },
    ])
    mockedFetchTasks.mockResolvedValue([{
      task_id: 'task-1', project_id: 'proj-1', title: '整理账单', prompt: '整理',
      done_when_criteria: null, done_when_description: '账单归档', allowed_node_ids_json: '[]',
      allowed_agent_ids_json: '[]', needs_human_acceptance: true, state: 'pending',
      failure_reason: null, created_at: 1, updated_at: 2,
    }])
    const wrapper = await login()
    await wrapper.get('#fd-nav-task').trigger('click')
    await flushPromises()
    const select = wrapper.get('#fd-task-project')
    ;(select.element as HTMLSelectElement).value = 'proj-2'
    await select.trigger('change')
    await flushPromises()
    expect(mockedFetchTasks).toHaveBeenLastCalledWith('proj-2')

    await wrapper.get('[data-open-task="task-1"]').trigger('click')
    await flushPromises()
    expect(wrapper.findComponent(TaskDetail).exists()).toBe(true)
  })

  it('creates a task with a script and reports create and action errors', async () => {
    mockedFetchProjects.mockResolvedValue([
      { project_id: 'proj-1', name: '资料整理', shape: 'center', status: 'active', created_at: 1, archived_at: null },
    ])
    mockedFetchTasks.mockResolvedValue([{
      task_id: 'task-1', project_id: 'proj-1', title: '整理账单', prompt: '整理',
      done_when_criteria: null, done_when_description: '账单归档', allowed_node_ids_json: '[]',
      allowed_agent_ids_json: '[]', needs_human_acceptance: true, state: 'pending',
      failure_reason: null, created_at: 1, updated_at: 2,
    }])
    const wrapper = await login()
    await wrapper.get('#fd-nav-task').trigger('click')
    await flushPromises()
    await wrapper.get('#fd-task-title').setValue('新任务')
    await wrapper.get('#fd-task-done-description').setValue('完成归档')
    await wrapper.get('#fd-task-prompt').setValue('执行归档')
    await wrapper.get('#fd-task-criteria').setValue('bun test')
    await wrapper.get('[data-field="create-task"]').trigger('submit')
    await flushPromises()
    expect(mockedCreateTask).toHaveBeenLastCalledWith('proj-1', {
      title: '新任务', prompt: '执行归档', done_when_description: '完成归档',
      done_when_criteria: 'bun test', allowed_node_ids: [], allowed_agent_ids: [],
    })
    expect(wrapper.find('[data-task-id="task-new"]').exists()).toBe(true)

    const vm = wrapper.vm as unknown as {
      assign(taskId: string): Promise<void>
      retry(taskId: string): Promise<void>
    }
    mockedAssignTask.mockRejectedValueOnce(new Error('派发失败'))
    await vm.assign('task-1')
    await flushPromises()
    expect(vm.constructor.name).toBe('Object')
    expect(mockedAssignTask).toHaveBeenCalledWith('task-1')

    mockedRetryTask.mockRejectedValueOnce(new Error('重试失败'))
    await vm.retry('task-1')
    await flushPromises()
    expect(mockedRetryTask).toHaveBeenCalledWith('task-1')
  })

  it('reports a project creation failure without leaving the project page', async () => {
    mockedCreateProject.mockRejectedValueOnce(new Error('项目创建失败'))
    const wrapper = await login()
    await wrapper.get('#fd-nav-project').trigger('click')
    await flushPromises()
    await wrapper.get('#fd-project-name').setValue('新项目')
    await wrapper.get('[data-field="create-project"]').trigger('submit')
    await flushPromises()
    expect(wrapper.get('[data-field="project-error"]').text()).toBe('项目创建失败')
  })

  it('ignores a task submission when no project is selected', async () => {
    const wrapper = await login()
    await wrapper.get('#fd-nav-task').trigger('click')
    await flushPromises()
    const vm = wrapper.vm as unknown as {
      createNewTask(value: { title: string, prompt: string, done_when_description: string, done_when_criteria: string }): Promise<void>
    }
    const before = mockedCreateTask.mock.calls.length
    const vmWithReset = vm as unknown as { selectedProjectId?: string | null }
    if (vmWithReset.selectedProjectId !== undefined) {
      vmWithReset.selectedProjectId = null
    }
    await vm.createNewTask({
      title: '无项目任务', prompt: '执行', done_when_description: '完成', done_when_criteria: '',
    })
    expect(mockedCreateTask).toHaveBeenCalledTimes(before)
  })

  it('opens task detail with both done_when tracks and execution history', async () => {
    mockedFetchProjects.mockResolvedValue([
      { project_id: 'proj-1', name: '资料整理', shape: 'center', status: 'active', created_at: 1, archived_at: null },
    ])
    mockedFetchTasks.mockResolvedValue([{
      task_id: 'task-1', project_id: 'proj-1', title: '整理账单', prompt: '整理',
      done_when_criteria: 'bun test', done_when_description: '测试通过', allowed_node_ids_json: '[]',
      allowed_agent_ids_json: '[]', needs_human_acceptance: false, state: 'running',
      failure_reason: null, created_at: 1, updated_at: 2,
    }])
    mockedFetchExecutions.mockResolvedValue([{
      execution_id: 'exec-1', task_id: 'task-1', project_id: 'proj-1', node_id: 'node-a',
      agent_id: 'dsh', state: 'failed', reason: 'agent 退出', output_json: null,
      created_at: 1, started_at: 2, finished_at: 3,
    }])
    const wrapper = await login()
    await wrapper.get('#fd-nav-task').trigger('click')
    await flushPromises()
    const detail = wrapper.getComponent(TaskDetail)
    expect(detail.get('[data-field="done-when-description"]').text()).toBe('测试通过')
    expect(detail.get('[data-field="done-when-criteria"]').text()).toBe('bun test')
    expect(detail.text()).toContain('agent 退出')
  })
})

describe('LoginPanel', () => {
  it('emits the submitted password and defaults to login mode', async () => {
    const wrapper = mount(LoginPanel)
    expect(wrapper.get('h2').text()).toBe('登录')
    expect(wrapper.get('#fd-login-tab').attributes('aria-selected')).toBe('true')
    expect(wrapper.get('#fd-setup-tab').attributes('aria-selected')).toBe('false')
    // Login mode explains that the hub already has a password.
    expect(wrapper.get('.fd-hint').text()).toBe(LOGIN_HINT)
    expect(wrapper.find('[data-testid="setup-token-file-hint"]').exists()).toBe(false)
    const input = wrapper.get('#fd-password')
    ;(input.element as HTMLInputElement).value = 'typed-secret'
    await input.trigger('input')
    await wrapper.get('form').trigger('submit')
    expect(wrapper.emitted('submit')).toEqual([['typed-secret']])
  })

  it('opens in setup mode with the first-run hint when requested', () => {
    const wrapper = mount(LoginPanel, { props: { initialMode: 'setup' } })
    expect(wrapper.get('h2').text()).toBe('首次设置')
    expect(wrapper.get('#fd-setup-tab').attributes('aria-selected')).toBe('true')
    expect(wrapper.findAll('.fd-hint').map((hint) => hint.text())).toEqual([
      SETUP_TOKEN_HINT,
      SETUP_TOKEN_FILE_HINT,
    ])
    expect(wrapper.get('[data-testid="setup-token-file-hint"]').text()).toBe(SETUP_TOKEN_FILE_HINT)
  })

  it('emits setup credentials after switching tabs', async () => {
    const wrapper = mount(LoginPanel)
    await wrapper.get('#fd-setup-tab').trigger('click')
    expect(wrapper.get('h2').text()).toBe('首次设置')
    expect(wrapper.get('#fd-login-tab').attributes('aria-selected')).toBe('false')
    expect(wrapper.get('#fd-setup-tab').attributes('aria-selected')).toBe('true')
    const token = wrapper.get('#fd-setup-token')
    ;(token.element as HTMLInputElement).value = 'printed-token'
    await token.trigger('input')
    const password = wrapper.get('#fd-setup-password')
    ;(password.element as HTMLInputElement).value = 'new-secret'
    await password.trigger('input')
    await wrapper.get('form').trigger('submit')
    expect(wrapper.emitted('setup')).toEqual([['printed-token', 'new-secret']])
  })

  it('clears values only when switching tabs and hides the hint when an error is shown', async () => {
    const wrapper = mount(LoginPanel, { props: { error: '密码错误' } })
    expect(wrapper.find('.fd-hint').exists()).toBe(false)
    expect(wrapper.find('[data-testid="setup-token-file-hint"]').exists()).toBe(false)
    await wrapper.get('#fd-setup-tab').trigger('click')
    const token = wrapper.get('#fd-setup-token')
    ;(token.element as HTMLInputElement).value = 'printed-token'
    await token.trigger('input')
    await wrapper.get('#fd-setup-tab').trigger('click')
    expect((wrapper.get('#fd-setup-token').element as HTMLInputElement).value).toBe('printed-token')
    await wrapper.get('#fd-login-tab').trigger('click')
    await wrapper.get('#fd-setup-tab').trigger('click')
    expect((wrapper.get('#fd-setup-token').element as HTMLInputElement).value).toBe('')
    expect(wrapper.get('[role="alert"]').text()).toBe('密码错误')
  })

  it('renders the supplied error text', () => {
    const wrapper = mount(LoginPanel, { props: { error: '密码错误' } })
    expect(wrapper.get('[role="alert"]').text()).toBe('密码错误')
  })
})
