import { flushPromises, mount } from '@vue/test-utils'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import App from '../src/App.vue'
import { openRenewDialog } from './helpers'

function json(body: unknown): Response {
  return new Response(JSON.stringify(body), { status: 200, headers: { 'content-type': 'application/json' } })
}

beforeEach(() => {
  vi.restoreAllMocks()
  vi.stubGlobal('fetch', vi.fn(async (url: string) => {
    if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
    return json({ ok: true })
  }))
})

describe('App shell', () => {
  it('shows the app after authentication state loads', async () => {
    const wrapper = mount(App)
    await flushPromises()
    expect(wrapper.find('[data-scene="app"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="view-workspace"]').exists()).toBe(true)
  })

  it('navigates through rail, more menu and command palette', async () => {
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-test="rail-environments"]').trigger('click')
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)
    await wrapper.get('[data-test="open-registry"]').trigger('click')
    expect(wrapper.find('[data-test="view-registry"]').exists()).toBe(true)
    await wrapper.get('[data-test="rail-more"]').trigger('click')
    await wrapper.get('[data-test="more-audit"]').trigger('click')
    expect(wrapper.find('[data-test="view-audit"]').exists()).toBe(true)
    await wrapper.get('[data-test="open-command-rail"]').trigger('click')
    await wrapper.get('[data-test="command-settings"]').trigger('click')
    expect(wrapper.find('[data-test="view-settings"]').exists()).toBe(true)
    await wrapper.get('[data-test="rail-more"]').trigger('click')
    await wrapper.get('[data-test="more-shortcuts"]').trigger('click')
    expect(wrapper.find('[data-test="shortcuts-dialog"]').exists()).toBe(true)
    await wrapper.get('[data-test="shortcuts-close"]').trigger('click')
    expect(wrapper.find('[data-test="shortcuts-dialog"]').exists()).toBe(false)
    await wrapper.get('[data-test="rail-notifications"]').trigger('click')
    expect(wrapper.find('[data-test="view-notifications"]').exists()).toBe(true)
    await wrapper.get('[data-test="rail-brand"]').trigger('click')
    expect(wrapper.find('[data-test="view-workspace"]').exists()).toBe(true)
  })

  it('opens and closes mobile drawer by button and scrim', async () => {
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-test="open-drawer"]').trigger('click')
    expect(wrapper.find('[data-test="drawer-scrim"]').exists()).toBe(true)
    expect(wrapper.get('[data-test="rail"]').classes()).toContain('open')
    await wrapper.get('[data-test="drawer-scrim"]').trigger('click')
    expect(wrapper.find('[data-test="drawer-scrim"]').exists()).toBe(false)
    await wrapper.get('[data-test="open-drawer"]').trigger('click')
    await wrapper.get('[data-test="open-drawer"]').trigger('click')
    expect(wrapper.find('[data-test="drawer-scrim"]').exists()).toBe(false)
    await wrapper.get('[data-test="open-drawer"]').trigger('click')
    await wrapper.get('[data-test="rail-sessions"]').trigger('click')
    expect(wrapper.find('[data-test="view-sessions"]').exists()).toBe(true)
  })

  it('renews token in place and confirms logout', async () => {
    const wrapper = mount(App)
    await flushPromises()
    await openRenewDialog(wrapper)
    await wrapper.get('[data-test="renew-password"]').setValue('foundry2026')
    await wrapper.get('[data-test="renew-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-test="renew-dialog"]').exists()).toBe(false)
    await wrapper.get('[data-test="rail-more"]').trigger('click')
    await wrapper.get('[data-test="more-logout"]').trigger('click')
    await wrapper.get('[data-test="logout-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-scene="login"]').exists()).toBe(true)
  })

  it('keeps the session and reports the error when logout fails', async () => {
    vi.stubGlobal('fetch', vi.fn(async (url: string) => {
      if (url === '/api/auth/state') return json({ needs_setup: false, authenticated: true })
      if (url === '/api/auth/logout') {
        return new Response(JSON.stringify({ error: 'boom' }), { status: 500, headers: { 'content-type': 'application/json' } })
      }
      return json({ ok: true })
    }))
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-test="rail-more"]').trigger('click')
    await wrapper.get('[data-test="more-logout"]').trigger('click')
    await wrapper.get('[data-test="logout-submit"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-scene="login"]').exists()).toBe(false)
    expect(wrapper.get('[data-test="toast"]').text()).toContain('boom')
  })

  it('covers command palette filtering and direct shortcut navigation', async () => {
    const wrapper = mount(App)
    await flushPromises()
    await wrapper.get('[data-test="open-command-rail"]').trigger('click')
    await wrapper.get('[data-test="command-input"]').setValue('工作')
    expect(wrapper.find('[data-test="command-workspace"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="command-projects"]').exists()).toBe(false)
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'g' }))
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'p' }))
    await flushPromises()
    expect(wrapper.find('[data-test="view-projects"]').exists()).toBe(true)
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'g' }))
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'e' }))
    await flushPromises()
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)
  })

  it('handles keyboard shortcuts and ignores typing context', async () => {
    const wrapper = mount(App, { attachTo: document.body })
    await flushPromises()
    window.dispatchEvent(new KeyboardEvent('keydown', { key: '?' }))
    await flushPromises()
    expect(wrapper.find('[data-test="shortcuts-dialog"]').exists()).toBe(true)
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))
    await flushPromises()
    expect(wrapper.find('[data-test="shortcuts-dialog"]').exists()).toBe(false)
    await wrapper.get('[data-test="open-command-rail"]').trigger('click')
    const input = wrapper.get('[data-test="command-input"]').element
    input.dispatchEvent(new KeyboardEvent('keydown', { key: '?', bubbles: true }))
    await flushPromises()
    expect(wrapper.find('[data-test="shortcuts-dialog"]').exists()).toBe(false)
    wrapper.unmount()
  })
})
