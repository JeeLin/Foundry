import {
  registerAppTestReset,
  mockedFetchSessionEvents,
  mockedFetchSessions,
  mockedLogout,
  showSettings,
  login,
} from './App.test-support'

import { flushPromises, mount } from '@vue/test-utils'
import { describe, expect, it, vi } from 'vitest'
import App from './App.vue'

import ProjectPage from './components/ProjectPage.vue'
import ConversationWorkspace from './components/ConversationWorkspace.vue'
import SettingsPage from './components/SettingsPage.vue'
import LoginPanel from './components/LoginPanel.vue'

import { PAGE_LABELS } from './page-key'
import { PAGE_SHORTCUTS } from './page-key'
import { SHORTCUT_SEQUENCE_TIMEOUT_MS } from './shortcuts'
registerAppTestReset()

describe('App', () => {
  it('keeps the left siderail without a collapsible sidebar', async () => {
    window.localStorage.clear()
    const wrapper = await login()
    expect(wrapper.find('#fd-sidebar-toggle').exists()).toBe(false)
    expect(wrapper.find('.fd-sidenav').exists()).toBe(false)
    expect(wrapper.find('[data-group="conversations"]').exists()).toBe(false)
    expect(wrapper.find('.fd-siderail').exists()).toBe(true)
    expect(wrapper.find('.fd-topbar').exists()).toBe(false)
  })

  it('moves between scenes with g-prefixed keys and opens help with ?', async () => {
    const wrapper = await login()
    const press = async (key: string, target?: Element): Promise<void> => {
      const event = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true })
      ;(target ?? window).dispatchEvent(event)
      await flushPromises()
    }

    await press('g')
    await press('d')
    expect(wrapper.get('#fd-nav-devices').attributes('aria-current')).toBe('page')
    expect(wrapper.findComponent(SettingsPage).exists()).toBe(true)
    expect(wrapper.find('[data-page="device-overview"]').exists()).toBe(true)

    await press('g')
    await press('p')
    expect(wrapper.get('#fd-nav-projects').attributes('aria-current')).toBe('page')
    expect(wrapper.findComponent(ProjectPage).exists()).toBe(true)

    await press('?')
    expect(wrapper.find('[data-testid="shortcut-help"]').exists()).toBe(true)
    await press('Escape')
    expect(wrapper.find('[data-testid="shortcut-help"]').exists()).toBe(false)

    await press('?')
    await wrapper.get('#fd-help-close').trigger('click')
    expect(wrapper.find('[data-testid="shortcut-help"]').exists()).toBe(false)
  })

  it('jumps to the chat composer with Cmd+K and from the rail search box', async () => {
    // Detached mounts never take focus in happy-dom; attach so the prompt
    // box can actually become document.activeElement.
    const wrapper = mount(App, { attachTo: document.body })
    await vi.waitFor(() => expect(wrapper.find('#fd-login-form').exists()).toBe(true))
    await flushPromises()
    await wrapper.get('#fd-password').setValue('secret')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(wrapper.findComponent(ConversationWorkspace).exists()).toBe(true))
    await flushPromises()
    await showSettings(wrapper)
    expect(wrapper.get('#fd-nav-devices').attributes('aria-current')).toBe('page')

    // Open a session so the composer (and its textarea) actually renders.
    mockedFetchSessions.mockResolvedValue([
      { session_id: 'sess-1', node_id: 'mac-mini', agent_id: 'dsh', created_at: 1, updated_at: 2 },
    ])
    mockedFetchSessionEvents.mockResolvedValue([])
    await (wrapper.vm as unknown as { loadSessions(): Promise<void> }).loadSessions()
    await (wrapper.vm as unknown as { openSession(id: string): Promise<void> }).openSession('sess-1')
    await flushPromises()
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', metaKey: true, bubbles: true, cancelable: true }))
    await flushPromises()
    expect(wrapper.get('#fd-nav-chat').attributes('aria-current')).toBe('page')
    expect(wrapper.findComponent(ConversationWorkspace).exists()).toBe(true)
    expect(document.activeElement?.id).toBe('fd-conversation-input')

    await wrapper.get('#fd-nav-devices').trigger('click')
    await flushPromises()
    expect(wrapper.get('#fd-nav-devices').attributes('aria-current')).toBe('page')

    const search = wrapper.get('#fd-rail-search')
    await search.trigger('click')
    await flushPromises()
    expect(wrapper.get('#fd-nav-chat').attributes('aria-current')).toBe('page')
    expect(document.activeElement?.id).toBe('fd-conversation-input')

    await wrapper.get('#fd-open-help').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="shortcut-help"]').exists()).toBe(true)
    expect(wrapper.text()).toContain('⌘K')

    wrapper.unmount()
  })

  it('does nothing for Cmd+K before login so the guard branch stays covered', async () => {
    // App.vue:1360 — the unauthenticated Ctrl/Cmd-K guard returns before
    // preventDefault/focus. Without this case the branch is uncovered.
    const wrapper = mount(App, { attachTo: document.body })
    try {
      await vi.waitFor(() => expect(wrapper.find('#fd-login-form').exists()).toBe(true))
      await flushPromises()
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', metaKey: true, bubbles: true, cancelable: true }))
      await flushPromises()
      expect(wrapper.find('#fd-login-form').exists()).toBe(true)
      expect(document.activeElement?.id).not.toBe('fd-conversation-input')
    } finally {
      wrapper.unmount()
    }
  })

  it('ignores scene keys typed into a field and when a modifier is held', async () => {
    const wrapper = await login()
    await showSettings(wrapper)
    const field = document.createElement('input')
    document.body.appendChild(field)
    field.dispatchEvent(new KeyboardEvent('keydown', { key: 'g', bubbles: true }))
    field.dispatchEvent(new KeyboardEvent('keydown', { key: 'p', bubbles: true }))
    await flushPromises()
    expect(wrapper.get('#fd-nav-devices').attributes('aria-current')).toBe('page')
    field.remove()

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'g', ctrlKey: true, bubbles: true }))
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'p', bubbles: true }))
    await flushPromises()
    expect(wrapper.get('#fd-nav-devices').attributes('aria-current')).toBe('page')
  })

  it('forgets a half-typed sequence after the shortcut window', async () => {
    vi.useFakeTimers()
    try {
      const wrapper = await login()
      await showSettings(wrapper)
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'g', bubbles: true }))
      vi.advanceTimersByTime(SHORTCUT_SEQUENCE_TIMEOUT_MS)
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'p', bubbles: true }))
      await flushPromises()
      expect(wrapper.get('#fd-nav-devices').attributes('aria-current')).toBe('page')
      expect(wrapper.findComponent(ProjectPage).exists()).toBe(false)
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
    await vi.waitFor(() => expect(wrapper.find('#fd-login-form').exists()).toBe(true))
    await flushPromises()
    await wrapper.get('#fd-password').setValue('secret')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(wrapper.findComponent(ConversationWorkspace).exists()).toBe(true))
    await flushPromises()

    const trigger = wrapper.get('#fd-nav-projects').element as HTMLElement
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
    await vi.waitFor(() => expect(wrapper.find('#fd-login-form').exists()).toBe(true))
    await flushPromises()
    await wrapper.get('#fd-password').setValue('secret')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(wrapper.findComponent(ConversationWorkspace).exists()).toBe(true))
    await flushPromises()
    const trigger = wrapper.get('#fd-nav-projects').element as HTMLElement
    trigger.focus()

    window.dispatchEvent(new KeyboardEvent('keydown', { key: '?', bubbles: true, cancelable: true }))
    await flushPromises()
    const close = wrapper.get('#fd-help-close').element as HTMLButtonElement
    expect(document.activeElement).toBe(close)
    expect(wrapper.get('.fd-app').attributes('inert')).toBe('')
    expect(wrapper.get('.fd-app').attributes('aria-hidden')).toBe('true')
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
    expect(wrapper.get('.fd-app').attributes('inert')).toBeUndefined()
    expect(wrapper.get('.fd-app').attributes('aria-hidden')).toBeUndefined()
    wrapper.unmount()
  })

  it('cycles Tab between the first and last focusable help controls', async () => {
    const wrapper = mount(App, { attachTo: document.body })
    await vi.waitFor(() => expect(wrapper.find('#fd-login-form').exists()).toBe(true))
    await flushPromises()
    await wrapper.get('#fd-password').setValue('secret')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(wrapper.findComponent(ConversationWorkspace).exists()).toBe(true))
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
    await vi.waitFor(() => expect(wrapper.find('#fd-login-form').exists()).toBe(true))
    await flushPromises()
    await wrapper.get('#fd-password').setValue('secret')
    await wrapper.get('form').trigger('submit')
    await vi.waitFor(() => expect(wrapper.findComponent(ConversationWorkspace).exists()).toBe(true))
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
    await vi.waitFor(() => expect(wrapper.find('#fd-login-form').exists()).toBe(true))
    expect(wrapper.find('#fd-setup-form').exists()).toBe(false)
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
    expect(wrapper.find('[data-page="device-overview"]').exists()).toBe(false)

    mockedLogout.mockRejectedValue(new Error('退出登录失败：HTTP 500'))
    const second = await login()
    await second.get('#fd-logout').trigger('click')
    await vi.waitFor(() => expect(second.get('[role="alert"]').text()).toBe('退出登录失败：HTTP 500'))
    expect(second.get('[role="alert"]').text()).not.toContain('读取设备失败')
    expect(second.findComponent(ConversationWorkspace).exists()).toBe(true)
  })
})
