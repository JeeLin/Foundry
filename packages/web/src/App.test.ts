import { mount } from '@vue/test-utils'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import App from './App.vue'
import DeviceTable from './components/DeviceTable.vue'
import LoginPanel from './components/LoginPanel.vue'
import type { DeviceView } from './components/DeviceTable.vue'

vi.mock('./api', () => ({
  login: vi.fn(),
  setup: vi.fn(),
  fetchDevices: vi.fn(),
}))

const api = await import('./api')
const mockedLogin = vi.mocked(api.login)
const mockedSetup = vi.mocked(api.setup)
const mockedFetch = vi.mocked(api.fetchDevices)

async function login() {
  const wrapper = mount(App, { attachTo: document.body })
  const input = wrapper.get('#af-password')
  ;(input.element as HTMLInputElement).value = 'secret'
  await input.trigger('input')
  await wrapper.get('form').trigger('submit')
  await vi.waitFor(() => expect(wrapper.findComponent(DeviceTable).exists()).toBe(true))
  return wrapper
}

async function setup() {
  const wrapper = mount(App, { attachTo: document.body })
  await wrapper.get('#af-setup-tab').trigger('click')
  const token = wrapper.get('#af-setup-token')
  ;(token.element as HTMLInputElement).value = 'printed-token'
  await token.trigger('input')
  const password = wrapper.get('#af-setup-password')
  ;(password.element as HTMLInputElement).value = 'initial-secret'
  await password.trigger('input')
  await wrapper.get('form').trigger('submit')
  await vi.waitFor(() => expect(wrapper.findComponent(DeviceTable).exists()).toBe(true))
  return wrapper
}

describe('App', () => {
  beforeEach(() => {
    mockedLogin.mockReset()
    mockedSetup.mockReset()
    mockedFetch.mockReset()
    mockedLogin.mockResolvedValue(undefined)
    mockedSetup.mockResolvedValue(undefined)
    mockedFetch.mockResolvedValue([])
  })

  it('mounts the shell with the product title and login panel', () => {
    const wrapper = mount(App, { attachTo: document.body })
    expect(wrapper.find('#app-shell').exists()).toBe(true)
    expect(wrapper.get('h1').text()).toBe('AgentFleet')
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(false)
    wrapper.unmount()
  })

  it('shows the login error and keeps the login panel when the password is empty', async () => {
    const wrapper = mount(App, { attachTo: document.body })
    await wrapper.get('form').trigger('submit')
    expect(wrapper.get('[role="alert"]').text()).toBe('密码不能为空')
    expect(mockedLogin).not.toHaveBeenCalled()
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(false)
  })

  it('shows the API error and stays on the login panel when login fails', async () => {
    mockedLogin.mockRejectedValue(new Error('密码错误'))
    const wrapper = mount(App, { attachTo: document.body })
    const input = wrapper.get('#af-password')
    ;(input.element as HTMLInputElement).value = 'wrong'
    await input.trigger('input')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(wrapper.get('[role="alert"]').text()).toBe('密码错误'))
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
    expect(wrapper.get('h1').text()).toBe('AgentFleet')
  })

  it('renders real device rows after login', async () => {
    const devices: DeviceView[] = [
      {
        node_id: 'node-01',
        fingerprint: 'ab:cd:ef:01',
        status: 'online',
        last_heartbeat: '2026-11-28T01:02:03.000Z',
        created_at: '2026-11-27T22:10:00.000Z',
      },
      {
        node_id: 'node-02',
        fingerprint: '12:34:56:78',
        status: 'offline',
        last_heartbeat: '—',
        created_at: '2026-11-27T22:14:00.000Z',
      },
    ]
    mockedFetch.mockResolvedValue(devices)
    const wrapper = await login()
    const headers = wrapper.findAll('th').map((header) => header.text())
    expect(headers).toEqual(['节点 ID', '指纹', '状态', '最近心跳', '首次接入'])
    expect(wrapper.get('tbody tr:first-child .af-table__id').text()).toBe('node-01')
    expect(wrapper.get('tbody tr:first-child .af-table__fingerprint').text()).toBe('ab:cd:ef:01')
    expect(wrapper.get('tbody tr:first-child .af-table__time').text()).toBe('2026-11-28T01:02:03.000Z')
    expect(wrapper.findAll('.af-status--online').length).toBe(1)
    expect(wrapper.findAll('.af-status--offline').length).toBe(1)
  })

  it('shows the device read error after a successful login', async () => {
    mockedFetch.mockRejectedValue(new Error('HTTP 500'))
    const wrapper = await login()
    expect(wrapper.get('[role="alert"]').text()).toBe('读取设备失败：HTTP 500')
  })

  it('shows a non-Error login failure as a string', async () => {
    mockedLogin.mockRejectedValue('plain login failure')
    const wrapper = mount(App, { attachTo: document.body })
    const input = wrapper.get('#af-password')
    ;(input.element as HTMLInputElement).value = 'wrong'
    await input.trigger('input')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(wrapper.get('[role="alert"]').text()).toBe('plain login failure'))
  })

  it('sets the initial password from a setup token and fetches devices', async () => {
    const wrapper = await setup()
    expect(mockedSetup).toHaveBeenCalledWith('printed-token', 'initial-secret')
    expect(mockedFetch).toHaveBeenCalledTimes(1)
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(false)
    expect(wrapper.findComponent(DeviceTable).exists()).toBe(true)
  })

  it('shows setup validation errors without calling the API', async () => {
    const wrapper = mount(App, { attachTo: document.body })
    await wrapper.get('#af-setup-tab').trigger('click')
    await wrapper.get('form').trigger('submit')
    expect(wrapper.get('[role="alert"]').text()).toBe('设置令牌和密码不能为空')
    expect(mockedSetup).not.toHaveBeenCalled()
    expect(mockedFetch).not.toHaveBeenCalled()
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)
  })

  it('shows a setup API error and stays on the setup panel', async () => {
    mockedSetup.mockRejectedValue(new Error('密码错误'))
    const wrapper = mount(App, { attachTo: document.body })
    await wrapper.get('#af-setup-tab').trigger('click')
    const token = wrapper.get('#af-setup-token')
    ;(token.element as HTMLInputElement).value = 'wrong-token'
    await token.trigger('input')
    const password = wrapper.get('#af-setup-password')
    ;(password.element as HTMLInputElement).value = 'pw'
    await password.trigger('input')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(wrapper.get('[role="alert"]').text()).toBe('密码错误'))
    expect(mockedSetup).toHaveBeenCalledWith('wrong-token', 'pw')
    expect(mockedFetch).not.toHaveBeenCalled()
    expect(wrapper.findComponent(LoginPanel).exists()).toBe(true)
  })

  it('shows a non-Error setup failure as a string', async () => {
    mockedSetup.mockRejectedValue('plain setup failure')
    const wrapper = mount(App, { attachTo: document.body })
    await wrapper.get('#af-setup-tab').trigger('click')
    const token = wrapper.get('#af-setup-token')
    ;(token.element as HTMLInputElement).value = 'token'
    await token.trigger('input')
    const password = wrapper.get('#af-setup-password')
    ;(password.element as HTMLInputElement).value = 'pw'
    await password.trigger('input')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(wrapper.get('[role="alert"]').text()).toBe('plain setup failure'))
  })

  it('shows a non-Error device failure as a string', async () => {
    mockedFetch.mockRejectedValue('plain device failure')
    const wrapper = await login()
    await vi.waitFor(() => expect(wrapper.findComponent(DeviceTable).exists()).toBe(true))
    expect(wrapper.get('[role="alert"]').text()).toBe('读取设备失败：plain device failure')
  })

  it('re-fetches devices when the refresh button is clicked', async () => {
    const wrapper = await login()
    expect(mockedFetch).toHaveBeenCalledTimes(1)
    const refresh = wrapper.get('button.af-button--quiet')
    expect((refresh.element as HTMLButtonElement).disabled).toBe(false)
    expect(refresh.attributes('disabled')).toBeUndefined()
    await refresh.trigger('click')
    await vi.waitFor(() => expect(mockedFetch).toHaveBeenCalledTimes(2))
  })

  it('does not render the refresh button before authentication', () => {
    const wrapper = mount(App, { attachTo: document.body })
    expect(wrapper.find('button.af-button--quiet').exists()).toBe(false)
  })

  it('focus order is password input then login button', async () => {
    const wrapper = mount(App, { attachTo: document.body })
    const input = wrapper.get('#af-password') as ReturnType<typeof wrapper.get>
    const button = wrapper.get('button[type="submit"]') as ReturnType<typeof wrapper.get>
    ;(input.element as HTMLInputElement).focus()
    expect(document.activeElement).toBe(input.element)
    expect(input.element.compareDocumentPosition(button.element) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
    expect((button.element as HTMLButtonElement).type).toBe('submit')
    expect((button.element as HTMLButtonElement).disabled).toBe(false)
    wrapper.unmount()
  })
})

describe('DeviceTable', () => {
  const devices: DeviceView[] = [
    {
      node_id: 'node-a',
      fingerprint: 'aa:bb',
      status: 'online',
      last_heartbeat: '刚刚',
      created_at: '2026-11-20',
    },
  ]

  it('shows a readable empty state', () => {
    const wrapper = mount(DeviceTable, { props: { devices: [], loading: false } })
    expect(wrapper.get('.af-empty').text()).toBe('还没有设备接入，运行 afcli 接入')
    expect(wrapper.find('table').exists()).toBe(false)
  })

  it('shows a loading state', () => {
    const wrapper = mount(DeviceTable, { props: { devices, loading: true } })
    expect(wrapper.get('.af-empty').text()).toBe('加载中…')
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

  it('offline status has a ring dot and online status has a filled dot', () => {
    const wrapper = mount(DeviceTable, {
      props: {
        devices: [
          ...devices,
          { ...devices[0]!, node_id: 'node-b', status: 'offline' as const },
        ],
        loading: false,
      },
    })
    expect(wrapper.findAll('.af-status--online').length).toBe(1)
    expect(wrapper.findAll('.af-status--offline').length).toBe(1)
    expect(wrapper.findAll('.af-status-dot[aria-hidden="true"]').length).toBe(2)
    expect(wrapper.text()).toContain('在线')
    expect(wrapper.text()).toContain('离线')
  })
})

describe('LoginPanel', () => {
  it('emits the submitted password and defaults to login mode', async () => {
    const wrapper = mount(LoginPanel)
    expect(wrapper.get('h2').text()).toBe('登录 AgentFleet')
    expect(wrapper.get('#af-login-tab').attributes('aria-selected')).toBe('true')
    expect(wrapper.get('#af-setup-tab').attributes('aria-selected')).toBe('false')
    expect(wrapper.find('.af-hint').exists()).toBe(false)
    const input = wrapper.get('#af-password')
    ;(input.element as HTMLInputElement).value = 'typed-secret'
    await input.trigger('input')
    await wrapper.get('form').trigger('submit')
    expect(wrapper.emitted('submit')).toEqual([['typed-secret']])
  })

  it('emits setup credentials and explains first-run setup after switching tabs', async () => {
    const wrapper = mount(LoginPanel)
    await wrapper.get('#af-setup-tab').trigger('click')
    expect(wrapper.get('h2').text()).toBe('首次设置 AgentFleet')
    expect(wrapper.get('#af-login-tab').attributes('aria-selected')).toBe('false')
    expect(wrapper.get('#af-setup-tab').attributes('aria-selected')).toBe('true')
    expect(wrapper.get('.af-hint').text()).toBe('输入 Hub 启动时输出的 setup token 并设置新密码')
    const token = wrapper.get('#af-setup-token')
    ;(token.element as HTMLInputElement).value = 'printed-token'
    await token.trigger('input')
    const password = wrapper.get('#af-setup-password')
    ;(password.element as HTMLInputElement).value = 'new-secret'
    await password.trigger('input')
    await wrapper.get('form').trigger('submit')
    expect(wrapper.emitted('setup')).toEqual([['printed-token', 'new-secret']])
  })

  it('clears values when switching tabs and hides the hint when an error is shown', async () => {
    const wrapper = mount(LoginPanel, { props: { error: '密码错误' } })
    expect(wrapper.find('.af-hint').exists()).toBe(false)
    await wrapper.get('#af-setup-tab').trigger('click')
    const token = wrapper.get('#af-setup-token')
    ;(token.element as HTMLInputElement).value = 'printed-token'
    await token.trigger('input')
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
