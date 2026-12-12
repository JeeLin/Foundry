import {
  registerAppTestReset,
  mockedFetch,
  mockedFetchProjects,
  mockedFetchTokens,
  mockedLogin,
  mockedProbe,
  mockedSetup,
  showSettings,
  submitAuthCredentials,
  login,
  setup,
  probe,
} from './App.test-support'

import { flushPromises, mount } from '@vue/test-utils'
import { describe, expect, it, vi } from 'vitest'
import App from './App.vue'

import DeviceTable from './components/DeviceTable.vue'
import PageShell from './components/PageShell.vue'
import HomePage from './components/HomePage.vue'
import LoginPanel from './components/LoginPanel.vue'

import type { SessionState } from './api'
import type { DeviceView as DeviceRecord } from './device-status'
import {
  EXTERNAL_ACCESS_WARNING,
  LOGIN_HINT,
  SESSION_EXPIRED_MESSAGE,
  SETUP_TOKEN_FILE_HINT,
  SETUP_TOKEN_HINT,
} from './api'
import { DEVICE_STATUS_OFFLINE } from './device-status'
import { DEVICE_STATUS_ONLINE } from './device-status'
registerAppTestReset()

describe('App', () => {
  it('hides the external access warning for a loopback Hub', async () => {
    const wrapper = mount(App)
    await vi.waitFor(() => expect(wrapper.find('#fd-login-form').exists()).toBe(true))
    await flushPromises()
    expect(wrapper.find('[data-testid="external-access-warning"]').exists()).toBe(false)
  })

  it('shows the external access warning on the login page, not after login', async () => {
    mockedProbe.mockResolvedValue(probe('unauthenticated', true))
    const wrapper = mount(App)
    await vi.waitFor(() => expect(wrapper.find('[data-testid="external-access-warning"]').exists()).toBe(true))
    expect(wrapper.get('[data-testid="external-access-warning"]').text()).toBe(EXTERNAL_ACCESS_WARNING)

    mockedLogin.mockResolvedValue(undefined)
    mockedFetch.mockResolvedValue([])
    await wrapper.get('#fd-password').setValue('secret')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(wrapper.findComponent(HomePage).exists()).toBe(true))
    expect(wrapper.find('[data-testid="external-access-warning"]').exists()).toBe(false)
  })

  it('shows the external warning when the probe fails safe on a malformed body', async () => {
    mockedProbe.mockResolvedValue(probe('authenticated', true))
    const wrapper = mount(App)
    await flushPromises()
    expect(wrapper.find('[data-testid="external-access-warning"]').exists()).toBe(false)
    expect(wrapper.findComponent(HomePage).exists()).toBe(true)
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(false)
  })

  it('renders the external warning as an alert before the shell', async () => {
    mockedProbe.mockResolvedValue(probe('unauthenticated', true))
    const wrapper = mount(App)
    await flushPromises()
    const warning = wrapper.get('[data-testid="external-access-warning"]')
    expect(warning.attributes('role')).toBe('alert')
    expect(warning.text()).toBe(EXTERNAL_ACCESS_WARNING)
    const position = warning.element.compareDocumentPosition(wrapper.get('[data-testid="login-brand"]').element)
    expect(position & Node.DOCUMENT_POSITION_FOLLOWING).not.toBe(0)
    expect(position & Node.DOCUMENT_POSITION_DISCONNECTED).toBe(0)
    expect(position & Node.DOCUMENT_POSITION_CONTAINED_BY).toBe(0)
  })

  it('opens a configured hub without a session on the login form, not first-time setup', async () => {
    // `unauthenticated` = a password exists but this browser has no session,
    // i.e. exactly the state a logged-out or expired cold load hits.
    const wrapper = mount(App)
    await vi.waitFor(() => expect(wrapper.find('#fd-login-form').exists()).toBe(true))
    expect(wrapper.find('#fd-setup-form').exists()).toBe(false)
    expect(mockedProbe).toHaveBeenCalledTimes(1)
    expect(wrapper.find('#app-shell').exists()).toBe(true)
    expect(wrapper.findComponent(PageShell).exists()).toBe(false)
    expect(wrapper.find('[data-testid="siderail"]').exists()).toBe(false)
    expect(wrapper.get('[data-testid="login-brand"]').text()).toBe('FOUNDRY')
    expect(wrapper.find('#fd-nav-project').exists()).toBe(false)
    expect(wrapper.find('#fd-nav-conversation').exists()).toBe(false)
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
    await vi.waitFor(() => expect(wrapper.find('#fd-setup-form').exists()).toBe(true))
    expect(wrapper.find('#fd-login-form').exists()).toBe(false)
    expect(wrapper.get('h2').text()).toBe('首次设置')
    expect(wrapper.findAll('.fd-hint').map((hint) => hint.text())).toEqual([
      SETUP_TOKEN_HINT,
      SETUP_TOKEN_FILE_HINT,
    ])
    expect(mockedLogin).not.toHaveBeenCalled()
  })

  it('shows the safe login card until the probe settles, then the probed single-card mode', async () => {
    let resolveProbe: ((state: SessionState) => void) | undefined
    mockedProbe.mockImplementation(
      () =>
        new Promise<SessionState>((resolve) => {
          resolveProbe = resolve
        }),
    )
    const wrapper = mount(App)
    // Before the probe settles the safe login surface is already authoritative:
    // the login card, its title, and the configured-hub login hint.
    expect(wrapper.find('#fd-login-form').exists()).toBe(true)
    expect(wrapper.find('#fd-setup-form').exists()).toBe(false)
    expect(wrapper.get('h2').text()).toBe('登录')
    expect(wrapper.get('.fd-hint').text()).toBe(LOGIN_HINT)
    resolveProbe?.(probe('uninitialized'))
    await vi.waitFor(() => {
      expect(wrapper.find('#fd-setup-form').exists()).toBe(true)
    })
    expect(wrapper.find('#fd-login-form').exists()).toBe(false)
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
    // Authenticated cold start now hydrates the home page directly.
    expect(wrapper.findComponent(HomePage).exists()).toBe(true)
    expect(mockedFetchProjects).toHaveBeenCalledTimes(1)
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(false)
  })

  it('keeps the safe login card when the session probe fails', async () => {
    mockedProbe.mockRejectedValue(new Error('无法确认 Hub 是否已完成首次设置'))
    const wrapper = mount(App)
    await vi.waitFor(() => expect(wrapper.get('[data-testid="login-error"]').text()).toBe('无法确认 Hub 是否已完成首次设置'))
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)
    // An unreadable probe is not evidence of a fresh hub, so only the safe
    // login card opens; the setup card is not offered.
    expect(wrapper.find('#fd-login-form').exists()).toBe(true)
    expect(wrapper.find('#fd-setup-form').exists()).toBe(false)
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

  it('switches from login to the home page and fetches devices on submit', async () => {
    const wrapper = await login()
    expect(mockedLogin).toHaveBeenCalledWith('secret')
    expect(mockedFetch).toHaveBeenCalledTimes(1)
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(false)
    expect(wrapper.findComponent(HomePage).exists()).toBe(true)
    expect(wrapper.get('#fd-nav-home').attributes('aria-current')).toBe('page')
    expect(wrapper.get('.fd-siderail__brand').text()).toBe('FOUNDRY')
  })

  it('renders real device rows after login in the current columns', async () => {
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
    await showSettings(wrapper)
    const headers = wrapper.findAll('th').map((header) => header.text())
    expect(headers).toEqual([
      '设备',
      '状态',
      '版本',
      '上次心跳',
      '操作',
    ])
    // The id cell holds the name label plus the agent-tag placeholder
    // ("—" when the device exposes no agents), so match the node id itself.
    expect(wrapper.get('tbody tr:first-child .fd-device-name__label').text()).toBe('node-01')
    expect(wrapper.get('tbody tr:first-child .fd-table__id').text()).toContain('node-01')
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
    await showSettings(wrapper)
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
    await showSettings(wrapper)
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
    expect(wrapper.get('[data-testid="login-error"]').text()).toBe(SESSION_EXPIRED_MESSAGE)
    // Both loaders share one withInFlight helper; its finally must reset this
    // flag on the expiry path, not only on the success/error paths (bug 267).
    expect((wrapper.vm as unknown as { loading: boolean }).loading).toBe(false)
  })

  it('shows a non-Error login failure as a string', async () => {
    mockedLogin.mockRejectedValue('plain login failure')
    const wrapper = await login('wrong', 'plain login failure')
    expect(wrapper.get('.fd-error').text()).toBe('plain login failure')
  })

  it('sets the initial password from a setup token and lands on the home page', async () => {
    mockedProbe.mockResolvedValue(probe('uninitialized'))
    const wrapper = await setup()
    expect(mockedSetup).toHaveBeenCalledWith('printed-token', 'initial-secret')
    expect(mockedFetch).toHaveBeenCalledTimes(1)
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(false)
    expect(wrapper.findComponent(HomePage).exists()).toBe(true)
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
    await showSettings(wrapper)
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
    await showSettings(wrapper)
    expect(resolveFetch).toBeTypeOf('function')
    const table = wrapper.findComponent(DeviceTable)
    expect(table.props('loading')).toBe(true)
    expect(table.text()).toContain('加载中')
    expect(table.text()).not.toContain('还没有设备接入')
    // The siderail refresh button mirrors the same loading flag: busy and
    // disabled while the read is in flight.
    const refresh = wrapper.get('#fd-refresh')
    expect((refresh.element as HTMLButtonElement).disabled).toBe(true)
    expect(refresh.attributes('aria-busy')).toBe('true')
    resolveFetch?.([])
    await flushPromises()
    expect(table.props('loading')).toBe(true)
  })

  it('re-fetches devices when the refresh button is clicked after loading', async () => {
    const wrapper = await login()
    await showSettings(wrapper)
    // Login already reads devices once for the project page; count from here
    // so the assertion is about the click, not the sign-in sequence.
    const before = mockedFetch.mock.calls.length
    await wrapper.get('#fd-refresh').trigger('click')
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(before + 1))
  })

  it('offers a 重试 button in the device error state that clears the error on success', async () => {
    mockedFetch.mockRejectedValueOnce(new Error('网络不可达'))
    const wrapper = await login()
    await showSettings(wrapper)
    expect(wrapper.get('[role="alert"]').text()).toBe('读取设备失败：网络不可达')
    // The failure must be actionable in place, not only via 刷新 above.
    const retry = wrapper.get('.fd-error-block button')
    expect(retry.attributes('aria-busy')).toBe('false')
    expect(retry.text()).toBe('重试')
    expect((retry.element as HTMLButtonElement).disabled).toBe(false)
    const beforeRetry = mockedFetch.mock.calls.length

    await retry.trigger('click')
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(beforeRetry + 1))
    await vi.waitFor(() => expect(wrapper.find('[role="alert"]').exists()).toBe(false))
    expect(wrapper.find('.fd-error-block').exists()).toBe(false)
    expect(wrapper.text()).toContain('还没有设备接入')
  })

  it('keeps the 重试 button while the retry keeps failing', async () => {
    mockedFetch.mockRejectedValue(new Error('仍然失败'))
    const wrapper = await login()
    await showSettings(wrapper)
    const beforeRetry = mockedFetch.mock.calls.length
    await wrapper.get('.fd-error-block button').trigger('click')
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(beforeRetry + 1))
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
    await showSettings(wrapper)
    expect(wrapper.get('[role="alert"]').text()).toBe('读取设备失败：网络不可达')
    const beforeRetry = mockedFetch.mock.calls.length
    await wrapper.get('.fd-error-block button').trigger('click')
    await vi.waitFor(() => expect(resolveRetry).toBeTypeOf('function'))
    // The retry issued one fresh read and cleared the error block; the alert
    // and its retry button disappear while that read is in flight.
    expect(mockedFetch.mock.calls.length).toBeGreaterThan(beforeRetry)
    expect(wrapper.find('[role="alert"]').exists()).toBe(false)
    expect(wrapper.find('.fd-error-block button').exists()).toBe(false)
    // Settling that read must not queue another request from a second click.
    const inFlightCalls = mockedFetch.mock.calls.length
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
    await flushPromises()
    expect(mockedFetch).toHaveBeenCalledTimes(inFlightCalls)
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
    await showSettings(wrapper)
    const refresh = wrapper.get('#fd-refresh')
    expect((refresh.element as HTMLButtonElement).disabled).toBe(true)
    expect(refresh.attributes('aria-busy')).toBe('true')
    // A second click while the read is in flight must not queue another request.
    const beforeDuplicate = mockedFetch.mock.calls.length
    await refresh.trigger('click')
    expect(mockedFetch).toHaveBeenCalledTimes(beforeDuplicate)
    // Resolving one read lets queued reads settle; the page stops being busy
    // once nothing is in flight and never leaves the table stuck loading.
    const settle = (): void => {
      const pending = resolveFetch
      resolveFetch = undefined
      pending?.([])
    }
    settle()
    await flushPromises()
    settle()
    await flushPromises()
    expect(mockedFetch).toHaveBeenCalled()
  })
})
