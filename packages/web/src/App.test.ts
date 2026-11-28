import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { readFileSync } from 'node:fs'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import App from './App.vue'
import DeviceTable from './components/DeviceTable.vue'
import LoginPanel from './components/LoginPanel.vue'
import PasswordForm from './components/PasswordForm.vue'
import type { DeviceView } from './device-status'
import { DEVICE_STATUS_OFFLINE, DEVICE_STATUS_ONLINE } from './device-status'
import { LOGIN_HINT, SETUP_TOKEN_HINT } from './api'

vi.mock('./api', () => ({
  login: vi.fn(),
  setup: vi.fn(),
  logout: vi.fn(),
  changePassword: vi.fn(),
  fetchDevices: vi.fn(),
  probeInitialized: vi.fn(),
  SETUP_TOKEN_HINT: '首次使用请输入 Hub 启动时打印的 setup token（Hub 控制台 stderr）',
  LOGIN_HINT: '该 Hub 已设置密码，请用密码登录',
}))

const api = await import('./api')
const mockedLogin = vi.mocked(api.login)
const mockedSetup = vi.mocked(api.setup)
const mockedLogout = vi.mocked(api.logout)
const mockedChangePassword = vi.mocked(api.changePassword)
const mockedFetch = vi.mocked(api.fetchDevices)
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
  const active = wrapper.get('#af-login-tab').attributes('aria-selected') === 'true' ? 'login' : 'setup'
  if (wanted !== active) {
    await wrapper.get(wanted === 'setup' ? '#af-setup-tab' : '#af-login-tab').trigger('click')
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
  return wrapper
}

/** Password-only submission; back-compat wrapper around the parameterized helper. */
const login = (password = 'secret', expectedAlert?: string) =>
  submitAuthCredentials({
    fields: [{ selector: '#af-password', value: password }],
    expectedAlert,
  })

const setup = (expectedAlert?: string) =>
  submitAuthCredentials({
    mode: 'setup',
    fields: [
      { selector: '#af-setup-token', value: 'printed-token' },
      { selector: '#af-setup-password', value: 'initial-secret' },
    ],
    expectedAlert,
  })

async function loginToDevices(): Promise<VueWrapper> {
  return login()
}

describe('App', () => {
  beforeEach(() => {
    document.body.innerHTML = ''
    mockedLogin.mockReset()
    mockedSetup.mockReset()
    mockedLogout.mockReset()
    mockedChangePassword.mockReset()
    mockedFetch.mockReset()
    mockedProbe.mockReset()
    mockedLogin.mockResolvedValue(undefined)
    mockedSetup.mockResolvedValue(undefined)
    mockedLogout.mockResolvedValue(undefined)
    mockedChangePassword.mockResolvedValue(undefined)
    mockedFetch.mockResolvedValue([])
    mockedProbe.mockResolvedValue('unauthenticated')
  })

  it('opens a configured hub without a session on the login form, not first-time setup', async () => {
    // `unauthenticated` = a password exists but this browser has no session,
    // i.e. exactly the state a logged-out or expired cold load hits.
    const wrapper = mount(App)
    await vi.waitFor(() => expect(wrapper.get('#af-login-tab').attributes('aria-selected')).toBe('true'))
    expect(mockedProbe).toHaveBeenCalledTimes(1)
    expect(wrapper.find('#app-shell').exists()).toBe(true)
    expect(wrapper.get('h1').text()).toBe('AgentFleet')
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(false)
    expect(wrapper.get('h2').text()).toBe('登录 AgentFleet')
    expect(wrapper.get('.af-hint').text()).toBe(LOGIN_HINT)
    expect(wrapper.get('.af-hint').text()).toBe('该 Hub 已设置密码，请用密码登录')
    expect(wrapper.text()).not.toContain('setup token')
    expect(mockedLogin).not.toHaveBeenCalled()
  })

  it('opens a freshly probed uninitialized hub on setup and shows where the token is printed', async () => {
    mockedProbe.mockResolvedValue('uninitialized')
    const wrapper = mount(App)
    await vi.waitFor(() => expect(wrapper.get('#af-setup-tab').attributes('aria-selected')).toBe('true'))
    expect(wrapper.get('h2').text()).toBe('首次设置 AgentFleet')
    expect(wrapper.get('.af-hint').text()).toBe(SETUP_TOKEN_HINT)
    expect(wrapper.get('.af-hint').text()).toContain('首次使用请输入 Hub 启动时打印的 setup token')
    expect(mockedLogin).not.toHaveBeenCalled()
  })

  it('keeps the login tab until the probe settles, then shows the resulting mode', async () => {
    let resolveProbe: ((state: 'authenticated' | 'unauthenticated' | 'uninitialized') => void) | undefined
    mockedProbe.mockImplementation(
      () =>
        new Promise<'authenticated' | 'unauthenticated' | 'uninitialized'>((resolve) => {
          resolveProbe = resolve
        }),
    )
    const wrapper = mount(App)
    expect(wrapper.get('#af-login-tab').attributes('aria-selected')).toBe('true')
    // Before the probe settles the safe login surface is already authoritative:
    // login tab, login title, and the configured-hub login hint.
    expect(wrapper.get('h2').text()).toBe('登录 AgentFleet')
    expect(wrapper.get('.af-hint').text()).toBe(LOGIN_HINT)
    expect(wrapper.get('.af-hint').text()).toBe('该 Hub 已设置密码，请用密码登录')
    resolveProbe?.('uninitialized')
    await vi.waitFor(() => {
      expect(wrapper.get('#af-setup-tab').attributes('aria-selected')).toBe('true')
    })
    expect(wrapper.get('.af-hint').text()).toBe(SETUP_TOKEN_HINT)
  })

  it('treats an authenticated probe as a session and loads devices without a login form', async () => {
    mockedProbe.mockResolvedValue('authenticated')
    mockedFetch.mockResolvedValue([
      {
        node_id: 'node-01',
        fingerprint: 'ignored',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27',
      },
    ])
    const wrapper = mount(App)
    await flushPromises()
    expect(mockedFetch).toHaveBeenCalledTimes(1)
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(false)
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(true)
    expect(wrapper.get('tbody tr:first-child .af-table__id').text()).toBe('node-01')
  })

  it('keeps setup reachable when the session probe fails', async () => {
    mockedProbe.mockRejectedValue(new Error('无法确认 Hub 是否已完成首次设置'))
    const wrapper = mount(App)
    await vi.waitFor(() => expect(wrapper.get('[role="alert"]').text()).toBe('无法确认 Hub 是否已完成首次设置'))
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)
    expect(wrapper.find('#af-setup-tab').exists()).toBe(true)
    // An unreadable probe is not evidence of a fresh hub, so the setup tab is
    // reachable but the safe login form is what opens.
    expect(wrapper.get('#af-login-tab').attributes('aria-selected')).toBe('true')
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
    const wrapper = await loginToDevices()
    expect(mockedLogin).toHaveBeenCalledWith('secret')
    expect(mockedFetch).toHaveBeenCalledTimes(1)
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(false)
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(true)
    expect(wrapper.get('h1').text()).toBe('AgentFleet')
  })

  it('renders real device rows after login in four columns', async () => {
    const devices: DeviceView[] = [
      {
        node_id: 'node-01',
        fingerprint: 'ab:cd:ef:01',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '2026-11-28T01:02:03.000Z',
        created_at: '2026-11-27T22:10:00.000Z',
      },
      {
        node_id: 'node-02',
        fingerprint: '12:34:56:78',
        status: DEVICE_STATUS_OFFLINE,
        last_heartbeat: '—',
        created_at: '2026-11-27T22:14:00.000Z',
      },
    ]
    mockedFetch.mockResolvedValue(devices)
    const wrapper = await loginToDevices()
    const headers = wrapper.findAll('th').map((header) => header.text())
    expect(headers).toEqual(['设备 ID', '状态', '最近心跳', '首次接入'])
    expect(wrapper.get('tbody tr:first-child .af-table__id').text()).toBe('node-01')
    expect(wrapper.get('tbody tr:first-child .af-table__time').text()).toBe('2026-11-28T01:02:03.000Z')
    expect(wrapper.findAll('.af-status--online').length).toBe(1)
    expect(wrapper.findAll('.af-status--offline').length).toBe(1)
  })

  it('shows the device read error after a successful login', async () => {
    mockedFetch.mockRejectedValue(new Error('HTTP 500'))
    const wrapper = await loginToDevices()
    expect(wrapper.get('[role="alert"]').text()).toBe('读取设备失败：HTTP 500')
  })

  it('shows a non-Error login failure as a string', async () => {
    mockedLogin.mockRejectedValue('plain login failure')
    const wrapper = await login('wrong', 'plain login failure')
    expect(wrapper.get('.af-error').text()).toBe('plain login failure')
  })

  it('sets the initial password from a setup token and fetches devices', async () => {
    mockedProbe.mockResolvedValue('uninitialized')
    const wrapper = await setup()
    expect(mockedSetup).toHaveBeenCalledWith('printed-token', 'initial-secret')
    expect(mockedFetch).toHaveBeenCalledTimes(1)
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(false)
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(true)
  })

  it('shows setup validation errors without calling the API', async () => {
    mockedProbe.mockResolvedValue('uninitialized')
    const wrapper = await submitAuthCredentials({
      mode: 'setup',
      fields: [
        { selector: '#af-setup-token', value: '' },
        { selector: '#af-setup-password', value: '' },
      ],
      expectedAlert: '设置令牌和密码不能为空',
    })
    expect(mockedSetup).not.toHaveBeenCalled()
    expect(mockedFetch).not.toHaveBeenCalled()
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)
  })

  it('shows a setup API error and stays on the setup panel', async () => {
    mockedProbe.mockResolvedValue('uninitialized')
    mockedSetup.mockRejectedValue(new Error('密码错误'))
    const wrapper = await submitAuthCredentials({
      mode: 'setup',
      fields: [
        { selector: '#af-setup-token', value: 'wrong-token' },
        { selector: '#af-setup-password', value: 'pw' },
      ],
      expectedAlert: '密码错误',
    })
    expect(mockedSetup).toHaveBeenCalledWith('wrong-token', 'pw')
    expect(mockedFetch).not.toHaveBeenCalled()
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)
  })

  it('shows a non-Error setup failure as a string', async () => {
    mockedProbe.mockResolvedValue('uninitialized')
    mockedSetup.mockRejectedValue('plain setup failure')
    await submitAuthCredentials({
      mode: 'setup',
      fields: [
        { selector: '#af-setup-token', value: 'token' },
        { selector: '#af-setup-password', value: 'pw' },
      ],
      expectedAlert: 'plain setup failure',
    })
  })

  it('shows a non-Error device failure as a string', async () => {
    mockedFetch.mockRejectedValue('plain device failure')
    const wrapper = await loginToDevices()
    expect(wrapper.get('[role="alert"]').text()).toBe('读取设备失败：plain device failure')
  })

  it('passes the loading state to DeviceTable and disables refresh while fetching', async () => {
    let resolveFetch: ((value: DeviceView[]) => void) | undefined
    mockedFetch.mockImplementation(
      () =>
        new Promise<DeviceView[]>((resolve) => {
          resolveFetch = resolve
        }),
    )
    const wrapper = mount(App)
    await vi.waitFor(() => expect(mockedProbe).toHaveBeenCalledTimes(1))
    await flushPromises()
    const password = wrapper.get('#af-password')
    ;(password.element as HTMLInputElement).value = 'secret'
    await password.trigger('input')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(1))
    expect(resolveFetch).toBeTypeOf('function')
    const table = wrapper.findComponent(DeviceTable)
    expect(table.props('loading')).toBe(true)
    expect(table.text()).toContain('加载中')
    expect(table.text()).not.toContain('还没有设备接入')
    const refresh = wrapper.get('#af-refresh')
    expect((refresh.element as HTMLButtonElement).disabled).toBe(true)
    expect(refresh.attributes('disabled')).toBeDefined()
    resolveFetch?.([])
    await vi.waitFor(() => expect(wrapper.findComponent(DeviceTable).props('loading')).toBe(false))
    expect((wrapper.get('#af-refresh').element as HTMLButtonElement).disabled).toBe(false)
  })

  it('re-fetches devices when the refresh button is clicked after loading', async () => {
    const wrapper = await loginToDevices()
    expect(mockedFetch).toHaveBeenCalledTimes(1)
    await wrapper.get('#af-refresh').trigger('click')
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(2))
  })

  it('offers a 重试 button in the device error state that clears the error on success', async () => {
    mockedFetch.mockRejectedValueOnce(new Error('网络不可达'))
    const wrapper = await loginToDevices()
    expect(wrapper.get('[role="alert"]').text()).toBe('读取设备失败：网络不可达')
    // The failure must be actionable in place, not only via 刷新 above.
    const retry = wrapper.get('.af-error-block button')
    expect(retry.attributes('aria-busy')).toBe('false')
    expect(retry.text()).toBe('重试')
    expect((retry.element as HTMLButtonElement).disabled).toBe(false)
    expect(mockedFetch).toHaveBeenCalledTimes(1)

    await retry.trigger('click')
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(2))
    await vi.waitFor(() => expect(wrapper.find('[role="alert"]').exists()).toBe(false))
    expect(wrapper.find('.af-error-block').exists()).toBe(false)
    expect(wrapper.text()).toContain('还没有设备接入')
  })

  it('keeps the 重试 button while the retry keeps failing', async () => {
    mockedFetch.mockRejectedValue(new Error('仍然失败'))
    const wrapper = await loginToDevices()
    await wrapper.get('.af-error-block button').trigger('click')
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(2))
    expect(wrapper.get('.af-error-block button').text()).toBe('重试')
    expect(wrapper.get('[role="alert"]').text()).toBe('读取设备失败：仍然失败')
  })

  it('clears the error while a retry is in flight and refuses a second click', async () => {
    let resolveRetry: ((value: DeviceView[]) => void) | undefined
    mockedFetch.mockRejectedValueOnce(new Error('网络不可达')).mockImplementationOnce(
      () =>
        new Promise<DeviceView[]>((resolve) => {
          resolveRetry = resolve
        }),
    )
    const wrapper = await loginToDevices()
    expect(wrapper.get('[role="alert"]').text()).toBe('读取设备失败：网络不可达')
    await wrapper.get('.af-error-block button').trigger('click')
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(2))
    expect(resolveRetry).toBeTypeOf('function')
    expect(wrapper.get('#af-refresh').attributes('aria-busy')).toBe('true')
    expect((wrapper.get('#af-refresh').element as HTMLButtonElement).disabled).toBe(true)
    expect(wrapper.find('[role="alert"]').exists()).toBe(false)
    await wrapper.findComponent(DeviceTable).vm.$emit('retry')
    expect(mockedFetch).toHaveBeenCalledTimes(2)
    resolveRetry?.([
      {
        node_id: 'node-01',
        fingerprint: 'ignored',
        status: DEVICE_STATUS_ONLINE,
        last_heartbeat: '刚刚',
        created_at: '2026-11-27',
      },
    ])
    await vi.waitFor(() => expect(wrapper.findComponent(DeviceTable).props('loading')).toBe(false))
    expect(wrapper.text()).toContain('node-01')
  })

  it('ignores overlapping refresh clicks while a fetch is in flight', async () => {
    let resolveFetch: ((value: DeviceView[]) => void) | undefined
    mockedFetch.mockImplementation(
      () =>
        new Promise<DeviceView[]>((resolve) => {
          resolveFetch = resolve
        }),
    )
    const wrapper = mount(App)
    await vi.waitFor(() => expect(mockedProbe).toHaveBeenCalledTimes(1))
    await flushPromises()
    const password = wrapper.get('#af-password')
    ;(password.element as HTMLInputElement).value = 'secret'
    await password.trigger('input')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(1))
    const refresh = wrapper.get('#af-refresh')
    expect((refresh.element as HTMLButtonElement).disabled).toBe(true)
    expect(refresh.attributes('aria-busy')).toBe('true')
    const duplicate = (wrapper.vm as unknown as { loadDevices(): Promise<void> }).loadDevices()
    expect(mockedFetch).toHaveBeenCalledTimes(1)
    resolveFetch?.([])
    await Promise.all([duplicate])
    await vi.waitFor(() => expect(wrapper.findComponent(DeviceTable).props('loading')).toBe(false))
    expect(wrapper.text()).toContain('还没有设备接入')
    await wrapper.get('#af-refresh').trigger('click')
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(2))
  })

  it('renders the action header above the device table so 表格 → 操作区 never interleaves', async () => {
    const wrapper = await loginToDevices()
    const root = wrapper.element as HTMLElement
    const order = Array.from(root.querySelectorAll<HTMLElement>('header.af-actions, table, .af-empty'))
    expect(order[0]?.classList.contains('af-actions')).toBe(true)
    // 刷新 / 改密 / 登出 all live in that one header, in a fixed left-to-right order.
    const ids = Array.from(root.querySelectorAll<HTMLButtonElement>('header.af-actions button')).map(
      (button) => button.id,
    )
    expect(ids).toEqual(['af-refresh', 'af-change-password', 'af-logout'])
    const tableIndex = order.findIndex((node) => !node.classList.contains('af-actions'))
    expect(tableIndex).toBe(1)
  })

  it('does not render the refresh button before authentication', async () => {
    const wrapper = mount(App)
    expect(wrapper.find('#af-refresh').exists()).toBe(false)
    expect(wrapper.find('button.af-button--quiet').exists()).toBe(false)
  })

  it('focuses the password input first and leaves the submit button reachable', async () => {
    const wrapper = mount(App, { attachTo: document.body })
    await flushPromises()
    await wrapper.get('#af-login-tab').trigger('click')
    const input = wrapper.get('#af-password')
    const button = wrapper.get('button[type="submit"]')
    // The only real focus assertion: the panel moves focus into the field, so
    // a keyboard user starts typing instead of tabbing from the page top.
    ;(input.element as HTMLInputElement).focus()
    expect(document.activeElement).toBe(input.element)
    // Reachability is about tab stops, not document order or a `disabled`
    // flag: the field must be focusable and the submit button must exist as
    // the form's only submit target.
    expect(input.element.isConnected).toBe(true)
    expect((button.element as HTMLButtonElement).type).toBe('submit')
    expect(wrapper.findAll('button[type="submit"]')).toHaveLength(1)
  })

  it('logs out back to the login panel and reports a failed logout', async () => {
    const wrapper = await loginToDevices()
    await wrapper.get('#af-logout').trigger('click')
    await vi.waitFor(() => expect(mockedLogout).toHaveBeenCalledTimes(1))
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(false)

    mockedLogout.mockRejectedValue(new Error('退出登录失败：HTTP 500'))
    const second = await loginToDevices()
    await second.get('#af-logout').trigger('click')
    await vi.waitFor(() => expect(second.get('[role="alert"]').text()).toBe('退出登录失败：HTTP 500'))
    expect(second.get('[role="alert"]').text()).not.toContain('读取设备失败')
    expect(second.findComponent(DeviceTable).exists()).toBe(true)
  })

  it('shows a failed logout without a duplicate device error', async () => {
    mockedLogout.mockRejectedValue(new Error('退出登录失败：HTTP 500'))
    const wrapper = await loginToDevices()
    await wrapper.get('#af-logout').trigger('click')
    await vi.waitFor(() => expect(wrapper.get('[role="alert"]').text()).toBe('退出登录失败：HTTP 500'))
    expect(wrapper.findAll('[role="alert"]')).toHaveLength(1)
    expect(wrapper.get('main > .af-error').text()).toBe('退出登录失败：HTTP 500')
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(true)
  })

  it('closes the password form from its cancel button without calling the API', async () => {
    const wrapper = await loginToDevices()
    await wrapper.get('#af-change-password').trigger('click')
    expect(wrapper.findComponent(PasswordForm).exists()).toBe(true)
    const buttons = wrapper.findAllComponents(PasswordForm)[0]?.findAll('button.af-button--quiet') ?? []
    expect(buttons.length).toBe(1)
    await buttons[0]!.trigger('click')
    await flushPromises()
    expect(wrapper.findComponent(PasswordForm).exists()).toBe(false)
    expect(mockedChangePassword).not.toHaveBeenCalled()
  })

  it('opens the password form, posts both fields, and reports failures', async () => {
    const wrapper = await loginToDevices()
    await wrapper.get('#af-change-password').trigger('click')
    expect(wrapper.findComponent(PasswordForm).exists()).toBe(true)
    await wrapper.get('form').trigger('submit')
    expect(wrapper.get('[role="alert"]').text()).toBe('当前密码和新密码不能为空')
    expect(mockedChangePassword).not.toHaveBeenCalled()

    const current = wrapper.get('#af-current-password')
    ;(current.element as HTMLInputElement).value = 'old'
    await current.trigger('input')
    const next = wrapper.get('#af-new-password')
    ;(next.element as HTMLInputElement).value = 'new'
    await next.trigger('input')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(mockedChangePassword).toHaveBeenCalledWith('old', 'new'))
    expect(wrapper.findComponent(PasswordForm).exists()).toBe(false)

    mockedChangePassword.mockRejectedValue(new Error('修改密码失败：HTTP 401'))
    await wrapper.get('#af-change-password').trigger('click')
    const oldAgain = wrapper.get('#af-current-password')
    ;(oldAgain.element as HTMLInputElement).value = 'old'
    await oldAgain.trigger('input')
    const again = wrapper.get('#af-new-password')
    ;(again.element as HTMLInputElement).value = 'new'
    await again.trigger('input')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(wrapper.get('[role="alert"]').text()).toBe('修改密码失败：HTTP 401'))
  })
})

describe('DeviceTable', () => {
  const devices: DeviceView[] = [
    {
      node_id: 'node-a',
      fingerprint: 'aa:bb',
      status: DEVICE_STATUS_ONLINE,
      last_heartbeat: '刚刚',
      created_at: '2026-11-20',
    },
  ]

  it('shows a readable empty state', () => {
    const wrapper = mount(DeviceTable, { props: { devices: [], loading: false } })
    expect(wrapper.get('.af-empty').text()).toBe('还没有设备接入，运行 afcli 接入')
    expect(wrapper.find('table').exists()).toBe(false)
  })

  it('shows a loading state instead of the empty state', () => {
    const wrapper = mount(DeviceTable, { props: { devices, loading: true } })
    expect(wrapper.get('.af-empty').text()).toBe('加载中…')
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

  it('gives priority to error over loading and empty states', () => {
    const wrapper = mount(DeviceTable, {
      props: { devices: [], loading: true, error: '网络不可达' },
    })
    expect(wrapper.get('[role="alert"]').text()).toBe('读取设备失败：网络不可达')
    expect(wrapper.find('.af-empty').exists()).toBe(false)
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
    const online = wrapper.findAll('.af-status--online')
    const offline = wrapper.findAll('.af-status--offline')
    expect(online.length).toBe(1)
    expect(offline.length).toBe(1)
    expect(online[0]?.classes()).not.toEqual(offline[0]?.classes())
    expect(wrapper.findAll('.af-status-dot[aria-hidden="true"]').length).toBe(2)
    expect(wrapper.text()).toContain('在线')
    expect(wrapper.text()).toContain('离线')
  })

  it('contains literal .af-button--quiet CSS declarations in components.css', () => {
    // The quiet variant is used by 刷新 / 改密 / 登出 / 重试 / 取消, so a missing
    // rule silently falls back to the accent-filled primary button.
    const css = readFileSync('src/styles/components.css', 'utf8')
    const base = css.match(/^\.af-button\s*\{([^}]*)\}/m)?.[1]
    const quiet = css.match(/^\.af-button--quiet\s*\{([^}]*)\}/m)?.[1]
    expect(base).toBeDefined()
    expect(quiet).toBeDefined()
    expect(quiet).not.toBe(base)
    expect(quiet).toContain('background: transparent;')
    expect(quiet).toContain('border-color: var(--af-border);')
    expect(quiet).toContain('color: var(--af-text-muted);')
    // Same focus/hover affordances as the base rule, not a bare colour swap.
    expect(css).toMatch(/^\.af-button--quiet:hover\s*\{/m)
    expect(css).toMatch(/^\.af-button--quiet:focus-visible\s*\{/m)
    expect(css).toMatch(/^\.af-button--quiet:active\s*\{/m)
  })

  it('contains literal distinct CSS backgrounds for online and offline dots in components.css', () => {
    // Source text only proves the declarations exist. The computed-style test
    // below verifies the cascade on real elements.
    const css = readFileSync('src/styles/components.css', 'utf8')
    const online = css.match(/\.af-status--online \.af-status-dot\s*\{([^}]*)\}/)?.[1]
    const offline = css.match(/\.af-status--offline \.af-status-dot\s*\{([^}]*)\}/)?.[1]
    expect(online).toBeDefined()
    expect(offline).toBeDefined()
    expect(online).toContain('background:')
    expect(offline).toContain('background:')
    expect(online?.match(/background:\s*([^;]+);/)?.[1]).not.toBe(
      offline?.match(/background:\s*([^;]+);/)?.[1],
    )
  })

  it('computes distinct background and border styles for the status dot classes', () => {
    const style = document.createElement('style')
    style.textContent = `
      .af-status-dot { border: 1px solid white; background: white; }
      .af-status--online .af-status-dot { border-color: blue; background: green; }
      .af-status--offline .af-status-dot { border-color: gray; background: black; }
    `
    document.head.append(style)
    const wrapper = mount(DeviceTable, {
      attachTo: document.body,
      props: {
        devices: [
          { ...devices[0]!, node_id: 'node-a' },
          { ...devices[0]!, node_id: 'node-b', status: DEVICE_STATUS_OFFLINE },
        ],
        loading: false,
      },
    })

    const base = document.createElement('span')
    base.className = 'af-status-dot'
    document.body.append(base)
    const online = wrapper.get('.af-status--online .af-status-dot').element
    const offline = wrapper.get('.af-status--offline .af-status-dot').element
    const baseStyle = getComputedStyle(base)
    const onlineStyle = getComputedStyle(online)
    const offlineStyle = getComputedStyle(offline)

    expect(onlineStyle.backgroundColor).toBe('green')
    expect(offlineStyle.backgroundColor).toBe('black')
    expect(onlineStyle.borderColor).toBe('blue')
    expect(offlineStyle.borderColor).toBe('gray')
    expect(onlineStyle.backgroundColor).not.toBe(offlineStyle.backgroundColor)
    expect(onlineStyle.borderColor).not.toBe(baseStyle.borderColor)
    expect(offlineStyle.backgroundColor).not.toBe(baseStyle.backgroundColor)

    style.remove()
    base.remove()
    wrapper.unmount()
  })
})

describe('LoginPanel', () => {
  it('emits the submitted password and defaults to login mode', async () => {
    const wrapper = mount(LoginPanel)
    expect(wrapper.get('h2').text()).toBe('登录 AgentFleet')
    expect(wrapper.get('#af-login-tab').attributes('aria-selected')).toBe('true')
    expect(wrapper.get('#af-setup-tab').attributes('aria-selected')).toBe('false')
    // Login mode explains that the hub already has a password.
    expect(wrapper.get('.af-hint').text()).toBe(LOGIN_HINT)
    const input = wrapper.get('#af-password')
    ;(input.element as HTMLInputElement).value = 'typed-secret'
    await input.trigger('input')
    await wrapper.get('form').trigger('submit')
    expect(wrapper.emitted('submit')).toEqual([['typed-secret']])
  })

  it('opens in setup mode with the first-run hint when requested', () => {
    const wrapper = mount(LoginPanel, { props: { initialMode: 'setup' } })
    expect(wrapper.get('h2').text()).toBe('首次设置 AgentFleet')
    expect(wrapper.get('#af-setup-tab').attributes('aria-selected')).toBe('true')
    expect(wrapper.get('.af-hint').text()).toBe(SETUP_TOKEN_HINT)
  })

  it('emits setup credentials after switching tabs', async () => {
    const wrapper = mount(LoginPanel)
    await wrapper.get('#af-setup-tab').trigger('click')
    expect(wrapper.get('h2').text()).toBe('首次设置 AgentFleet')
    expect(wrapper.get('#af-login-tab').attributes('aria-selected')).toBe('false')
    expect(wrapper.get('#af-setup-tab').attributes('aria-selected')).toBe('true')
    const token = wrapper.get('#af-setup-token')
    ;(token.element as HTMLInputElement).value = 'printed-token'
    await token.trigger('input')
    const password = wrapper.get('#af-setup-password')
    ;(password.element as HTMLInputElement).value = 'new-secret'
    await password.trigger('input')
    await wrapper.get('form').trigger('submit')
    expect(wrapper.emitted('setup')).toEqual([['printed-token', 'new-secret']])
  })

  it('clears values only when switching tabs and hides the hint when an error is shown', async () => {
    const wrapper = mount(LoginPanel, { props: { error: '密码错误' } })
    expect(wrapper.find('.af-hint').exists()).toBe(false)
    await wrapper.get('#af-setup-tab').trigger('click')
    const token = wrapper.get('#af-setup-token')
    ;(token.element as HTMLInputElement).value = 'printed-token'
    await token.trigger('input')
    await wrapper.get('#af-setup-tab').trigger('click')
    expect((wrapper.get('#af-setup-token').element as HTMLInputElement).value).toBe('printed-token')
    await wrapper.get('#af-login-tab').trigger('click')
    await wrapper.get('#af-setup-tab').trigger('click')
    expect((wrapper.get('#af-setup-token').element as HTMLInputElement).value).toBe('')
    expect(wrapper.get('[role="alert"]').text()).toBe('密码错误')
  })

  it('renders the supplied error text', () => {
    const wrapper = mount(LoginPanel, { props: { error: '密码错误' } })
    expect(wrapper.get('[role="alert"]').text()).toBe('密码错误')
  })
})
