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
  })

  it('shows login page when auth state request fails', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => response({}, false)))
    const wrapper = mount(App)
    await flushPromises()
    expect(wrapper.find('[data-scene="login"]').exists()).toBe(true)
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

  it('shows login success and setup failure message', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return response({ needs_setup: false, authenticated: false })
      return response({ ok: true })
    }))
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-test="login-password"]').setValue('foundry2026')
    await wrapper.get('[data-test="login-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-test="view-workspace"]').exists()).toBe(true)
  })

  it('toggles login password visibility', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => response({}, false)))
    const wrapper = mount(App)
    await flushPromises()
    const input = wrapper.get('[data-test="login-password"]')
    const toggle = wrapper.get('[data-test="login-toggle"]')
    expect(input.attributes('type')).toBe('password')
    expect(toggle.text()).toBe('显示密码')
    await toggle.trigger('click')
    expect(input.attributes('type')).toBe('text')
    expect(toggle.text()).toBe('隐藏密码')
    await toggle.trigger('click')
    expect(input.attributes('type')).toBe('password')
    expect(toggle.text()).toBe('显示密码')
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
    vi.stubGlobal('fetch', vi.fn(async () => response({ needs_setup: true, authenticated: false })))
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-test="setup-password"]').setValue('foundry2026')
    await wrapper.get('[data-test="setup-confirm"]').setValue('foundry2026')
    await wrapper.get('[data-test="setup-submit"]').trigger('click')
    await flushPromises()
    await wrapper.get('[data-test="guide-next"]').trigger('click')
    expect(wrapper.find('[data-test="view-workspace"]').exists()).toBe(true)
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
