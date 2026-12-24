import { flushPromises, mount } from '@vue/test-utils'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import App from '../src/App.vue'

function response(body: unknown, ok = true): Response {
  return new Response(JSON.stringify(body), { status: ok ? 200 : 500, headers: { 'content-type': 'application/json' } })
}

describe('auth scenes', () => {
  beforeEach(() => vi.restoreAllMocks())

  it('shows setup page when password is not set', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => response({ needs_setup: true, authenticated: false })))
    const wrapper = mount(App)
    await flushPromises()
    expect(wrapper.find('[data-scene="setup-password"]').exists()).toBe(true)
    expect(wrapper.find('[data-scene="setup-password"] .message').exists()).toBe(false)
  })

  it('shows the login page with a readable message when the auth state request fails', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => response({}, false)))
    const wrapper = mount(App)
    await flushPromises()
    expect(wrapper.find('[data-scene="login"]').exists()).toBe(true)
    expect(wrapper.get('[data-scene="login"] .auth-error').text()).toContain('无法读取登录状态')
    await wrapper.get('[data-test="login-password"]').setValue('wrong-password')
    await wrapper.get('[data-test="login-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-scene="login"] .auth-error').text()).toContain('操作失败：500')
  })

  it('shows validation errors during setup', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => response({ needs_setup: true, authenticated: false })))
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-test="setup-password"]').setValue('short')
    await wrapper.get('[data-test="setup-confirm"]').setValue('short')
    await wrapper.get('[data-test="setup-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('密码至少 8 位')
    await wrapper.get('[data-test="setup-password"]').setValue('foundry2026')
    await wrapper.get('[data-test="setup-confirm"]').setValue('other1234')
    await wrapper.get('[data-test="setup-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('两次密码不一致')
  })

  it('logs in and loads the runtime data the workspace needs', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return response({ needs_setup: false, authenticated: false })
      return response({ ok: true })
    }))
    const wrapper = mount(App)
    await flushPromises()
    expect(wrapper.find('[data-scene="login"]').exists()).toBe(true)
    await wrapper.get('[data-test="login-password"]').setValue('foundry2026')
    await wrapper.get('[data-test="login-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-test="view-workspace"]').exists()).toBe(true)

    // Logging in loads the runtime data the workspace view needs.
    const loaded = vi.mocked(fetch).mock.calls.map(([url]) => String(url))
    expect(loaded).toContain('/api/nodes')
    expect(loaded).toContain('/api/sessions')
  })

  it('clears the password and its visibility after login and logout', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return response({ needs_setup: false, authenticated: false })
      if (url === '/api/auth/logout') return response({ ok: true })
      return response({ ok: true })
    }))
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-test="login-password"]').setValue('foundry2026')
    await wrapper.get('[data-test="login-password-toggle"]').trigger('click')
    expect(wrapper.get('[data-test="login-password"]').attributes('type')).toBe('text')
    await wrapper.get('[data-test="login-submit"]').trigger('click')
    await flushPromises()
    await wrapper.get('[data-test="rail-more"]').trigger('click')
    await wrapper.get('[data-test="more-logout"]').trigger('click')
    await wrapper.get('[data-test="logout-submit"]').trigger('click')
    await flushPromises()
    const input = wrapper.get('[data-test="login-password"]').element as HTMLInputElement
    expect(input.value).toBe('')
    expect(input.type).toBe('password')
  })

  it('reports the server message for a plain-text error body', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return response({ needs_setup: false, authenticated: false })
      return new Response('bad', { status: 500 })
    }))
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-test="login-password"]').setValue('foundry2026')
    await wrapper.get('[data-test="login-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('.auth-error').text()).toContain('操作失败：bad')
  })

  it('falls back to the status code when the error body is unreadable', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return response({ needs_setup: false, authenticated: false })
      return {
        ok: false,
        status: 500,
        text: async () => { throw new Error('unreadable') },
      } as unknown as Response
    }))
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-test="login-password"]').setValue('foundry2026')
    await wrapper.get('[data-test="login-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('.auth-error').text()).toContain('操作失败：500')
  })

  it('submits the login form with enter', async () => {
    const calls: string[] = []
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      calls.push(url)
      if (url === '/api/auth/state') return response({ needs_setup: false, authenticated: false })
      return response({ ok: true })
    }))
    const typed = mount(App)
    await flushPromises()
    await typed.get('[data-test="login-password"]').setValue('foundry2026')
    await typed.get('form.auth-form').trigger('submit')
    await flushPromises()
    expect(calls.filter((url) => url === '/api/auth/login')).toHaveLength(1)
    expect(typed.find('[data-test="view-workspace"]').exists()).toBe(true)

    const submitted = mount(App)
    await flushPromises()
    await submitted.get('[data-test="login-password"]').setValue('foundry2026')
    await submitted.get('form.auth-form').trigger('submit')
    await flushPromises()
    expect(submitted.find('[data-test="view-workspace"]').exists()).toBe(true)
  })

  it('shows login failure message', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return response({ needs_setup: false, authenticated: false })
      return response({}, false)
    }))
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-test="login-password"]').setValue('bad')
    await wrapper.get('[data-test="login-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('操作失败')
  })

  it('shows setup failure message', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return response({ needs_setup: true, authenticated: false })
      return response({}, false)
    }))
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-test="setup-password"]').setValue('foundry2026')
    await wrapper.get('[data-test="setup-confirm"]').setValue('foundry2026')
    await wrapper.get('[data-test="setup-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.text()).toContain('操作失败')
  })

  it('completes setup and enters real configuration from each guide', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return response({ needs_setup: true, authenticated: false })
      return response({ ok: true })
    }))
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-test="setup-password"]').setValue('foundry2026')
    await wrapper.get('[data-test="setup-confirm"]').setValue('foundry2026')
    await wrapper.get('[data-test="setup-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-scene="setup-done"]').exists()).toBe(true)
    expect(wrapper.text()).toContain('当前会话已登录')

    expect(wrapper.find('[data-test="guide-environment"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="guide-project"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="guide-node"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="guide-later"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="guide-next"]').exists()).toBe(true)
    await wrapper.get('[data-test="guide-environment"]').trigger('click')
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="form-dialog"]').exists()).toBe(true)
    await wrapper.get('[data-test="form-cancel"]').trigger('click')
    await wrapper.get('[data-test="rail-brand"]').trigger('click')
  })

  it('opens node token view from the guide', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => response({ needs_setup: true, authenticated: false })))
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-test="setup-password"]').setValue('foundry2026')
    await wrapper.get('[data-test="setup-confirm"]').setValue('foundry2026')
    await wrapper.get('[data-test="setup-submit"]').trigger('click')
    await flushPromises()
    await wrapper.get('[data-test="guide-node"]').trigger('click')
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)
    expect(wrapper.text()).toContain('节点与准入')
  })

  it('enters workspace directly from the guide', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return response({ needs_setup: true, authenticated: false })
      return response({ ok: true })
    }))
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-test="setup-password"]').setValue('foundry2026')
    await wrapper.get('[data-test="setup-confirm"]').setValue('foundry2026')
    await wrapper.get('[data-test="setup-submit"]').trigger('click')
    await flushPromises()
    // The guide rows report what already exists, so setup loads the runtime.
    const afterSetup = vi.mocked(fetch).mock.calls.map(([url]) => String(url))
    expect(afterSetup).toContain('/api/nodes')
    expect(afterSetup).toContain('/api/sessions')
    vi.mocked(fetch).mockClear()
    await wrapper.get('[data-test="guide-next"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-test="view-workspace"]').exists()).toBe(true)
    const afterGuide = vi.mocked(fetch).mock.calls.map(([url]) => String(url))
    expect(afterGuide).toContain('/api/nodes')
  })

  it('opens project configuration from the guide', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => response({ needs_setup: true, authenticated: false })))
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-test="setup-password"]').setValue('foundry2026')
    await wrapper.get('[data-test="setup-confirm"]').setValue('foundry2026')
    await wrapper.get('[data-test="setup-submit"]').trigger('click')
    await flushPromises()
    await wrapper.get('[data-test="guide-project"]').trigger('click')
    expect(wrapper.find('[data-test="view-projects"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="form-dialog"]').exists()).toBe(true)
  })

  it('enters environment from the guide later action', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => response({ needs_setup: true, authenticated: false })))
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-test="setup-password"]').setValue('foundry2026')
    await wrapper.get('[data-test="setup-confirm"]').setValue('foundry2026')
    await wrapper.get('[data-test="setup-submit"]').trigger('click')
    await flushPromises()
    await wrapper.get('[data-test="guide-later"]').trigger('click')
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)
  })
})
