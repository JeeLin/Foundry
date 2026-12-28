import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { defineComponent } from 'vue'
import { clickTest, installHub, makeStore, mountApp, resetDom, sessionFixture } from './helpers'
import { injectApp } from '../src/app-context'
import { copyText } from '../src/clipboard'

describe('remaining UI coverage branches', () => {
  beforeEach(() => vi.restoreAllMocks())
  afterEach(() => {
    resetDom()
    vi.unstubAllGlobals()
    delete (navigator as unknown as Record<string, unknown>).clipboard
  })

  it('covers brand, command search, project/node pickers and send button click', async () => {
    installHub()
    const wrapper = await mountApp()

    await clickTest(wrapper, '[data-test="sel-project-btn"]')
    await clickTest(wrapper, '[data-test="opt-project-p1"]')
    expect(wrapper.get('[data-test="sel-project-btn"]').text()).toContain('Foundry')

    await clickTest(wrapper, '[data-test="sel-node-btn"]')
    await clickTest(wrapper, '[data-test="opt-node-devbox"]')
    expect(wrapper.get('[data-test="sel-node-btn"]').text()).toContain('devbox')

    await clickTest(wrapper, '.brand')
    expect(wrapper.find('[data-test="view-chat"]').exists()).toBe(true)

    await clickTest(wrapper, '[data-test="open-command-rail"]')
    await wrapper.get('[data-test="command-input"]').setValue('项目')
    expect(wrapper.get('[data-test="command-input"]').element).toHaveProperty('value', '项目')
    // close command dialog via Escape
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))
    await flushPromises()

    await wrapper.get('[data-test="prompt-input"]').setValue('点按钮发送')
    await clickTest(wrapper, '[data-test="send-prompt"]')
    expect(wrapper.find('[data-test="view-conversation"]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('covers AppContext error when injected outside provider', () => {
    const Orphan = defineComponent({ setup: () => { injectApp(); return {} } })
    expect(() => mount(Orphan)).toThrow('Foundry app context is not available')
  })

  it('covers clipboard success and fallback paths and dialog close button', async () => {
    vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText: vi.fn(async () => undefined) } })
    expect(await copyText('hello')).toBe(true)
    vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText: vi.fn(async () => Promise.reject(new Error('denied'))) } })
    const originalExec = document.execCommand
    const exec = vi.fn(() => true)
    Object.defineProperty(document, 'execCommand', { value: exec, configurable: true })
    expect(await copyText('hello')).toBe(true)
    expect(exec).toHaveBeenCalledWith('copy')
    exec.mockReturnValueOnce(false)
    expect(await copyText('hello')).toBe(false)
    Object.defineProperty(document, 'execCommand', { value: () => { throw new Error('nope') }, configurable: true })
    expect(await copyText('hello')).toBe(false)
    Object.defineProperty(document, 'execCommand', { value: originalExec, configurable: true })

    installHub()
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-settings"]')
    await clickTest(wrapper, '[data-test="settings-renew"]')
    await wrapper.get('[data-test="closeTest"], [data-test="dialog-close"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-test="renew-dialog"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('covers inbox failed/done card clicks, nodes environment shortcut and resources selects', async () => {
    installHub({ store: makeStore({ sessions: [sessionFixture({ id: 'f', status: '失败' }), sessionFixture({ id: 'd', status: '待验收' })] }) })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-inbox"]')
    await wrapper.find('[data-test="inbox-failed"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-test="view-conversation"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="rail-inbox"]')
    await wrapper.find('[data-test="inbox-review"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-test="view-conversation"]').exists()).toBe(true)

    await clickTest(wrapper, '[data-test="rail-nodes"]')
    await wrapper.findAll('button').find((b) => b.text() === '环境页')?.trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)

    await clickTest(wrapper, '[data-test="rail-resources"]')
    await clickTest(wrapper, '[data-test="resource-new"]')
    await wrapper.get('[data-test="resource-add-env"]').setValue('work')
    await wrapper.get('[data-test="resource-kind-input"]').setValue('SSH')
    await wrapper.get('[data-test="resource-mode-input"]').setValue('可写')
    await wrapper.get('[data-test="resource-name-input"]').setValue('box-ssh')
    await wrapper.get('[data-test="resource-address-input"]').setValue('devbox:22')
    await clickTest(wrapper, '[data-test="resource-save"]')
    expect(wrapper.get('[data-test="toast"]').text()).toContain('已登记资源 box-ssh')
    wrapper.unmount()
  })

  it('covers preference edit save through real DOM', async () => {
    installHub()
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-settings"]')
    await clickTest(wrapper, '[data-test="pref-edit-1"]')
    await wrapper.get('[data-test="pref-save-1"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-test="pref-save-1"]').exists()).toBe(false)
    expect(wrapper.get('[data-test="toast"]').text()).toContain('偏好已保存')
    wrapper.unmount()
  })

  it('covers unauthorized runtime reload and readable error banner via real DOM', async () => {
    let rejectWith: unknown = { status: 401, message: '' }
    installHub({
      intercept: (url, method) => {
        if (method === 'GET' && (url.pathname === '/api/projects' || url.pathname === '/api/providers' || url.pathname === '/api/skills' || url.pathname === '/api/preferences' || url.pathname === '/api/approval-rules')) {
          return Promise.reject(rejectWith)
        }
        return undefined
      },
    })
    const wrapper = await mountApp()
    expect(wrapper.find('[data-test="renew-dialog"]').exists()).toBe(true)
    expect(wrapper.get('[data-test="toast"]').text()).toContain('登录已过期')
    wrapper.unmount()

    rejectWith = { status: 400, message: '直接原因' }
    installHub({
      intercept: (url, method) => {
        if (method === 'GET' && url.pathname === '/api/projects') return Promise.reject(rejectWith)
        return undefined
      },
    })
    const other = await mountApp()
    expect(other.get('[data-test="toast"]').text()).toContain('直接原因')
    other.unmount()
  })
})

describe('callback coverage', () => {
  afterEach(() => {
    resetDom()
    vi.unstubAllGlobals()
  })

  it('covers filter callbacks, refresh fallbacks and input handlers via real DOM', async () => {
    let failRefresh = false
    installHub({
      store: makeStore({
        sessions: [sessionFixture({ id: 's2', title: '已有同 id 会话' })],
        tokens: [{ id: 99, token: 'old', environment: 'work', revoked: false, used: false }],
        preferences: [{ id: 1, tag: 'bun', text: '原文' }, { id: 2, tag: '提交', text: '英文' }],
      }),
      intercept: (url, method) => {
        if (failRefresh && method === 'GET' && (url.pathname === '/api/projects' || url.pathname === '/api/providers' || url.pathname === '/api/skills' || url.pathname === '/api/preferences')) {
          return new Response('refresh fail', { status: 500 })
        }
        if (method === 'POST' && url.pathname === '/api/sessions') {
          return undefined // default creates s2 because store.sessions has 1 item -> s2
        }
        return undefined
      },
    })
    const wrapper = await mountApp()

    // submit creates session with id s2 -> filter removes existing s2 (predicate runs for old s2)
    await wrapper.get('[data-test="prompt-input"]').setValue('覆盖 filter')
    await clickTest(wrapper, '[data-test="send-prompt"]')
    await clickTest(wrapper, '[data-test="rail-new-chat"]')

    await clickTest(wrapper, '[data-test="rail-environments"]')
    await clickTest(wrapper, '[data-test="token-create-work"]') // filter predicate over existing tokens

    // preferences: edit input v-model, save, then delete (filter over existing prefs)
    await clickTest(wrapper, '[data-test="rail-settings"]')
    await clickTest(wrapper, '[data-test="pref-edit-1"]')
    await wrapper.get('[data-test="pref-text-input"]').setValue('改后文本')
    await clickTest(wrapper, '[data-test="pref-save-1"]')
    await clickTest(wrapper, '[data-test="pref-del-2"]')

    // refresh failure fallback keeps old list
    failRefresh = true
    await clickTest(wrapper, '[data-test="rail-environments"]')
    await clickTest(wrapper, '[data-test="rail-providers"]')
    await clickTest(wrapper, '[data-test="provider-new"]')
    await wrapper.get('[data-test="provider-name-input"]').setValue('p2')
    await clickTest(wrapper, '[data-test="provider-save"]')
    await clickTest(wrapper, '[data-test="rail-skills"]')
    await clickTest(wrapper, '[data-test="skill-new"]')
    await wrapper.get('[data-test="skill-name-input"]').setValue('k2')
    await clickTest(wrapper, '[data-test="skill-save"]')
    await clickTest(wrapper, '[data-test="rail-settings"]')
    await clickTest(wrapper, '[data-test="pref-new"]')
    await wrapper.get('[data-test="pref-text-input"]').setValue('偏好 2')
    await clickTest(wrapper, '[data-test="pref-add"]')

    // dialog scrim click self closes
    await clickTest(wrapper, '[data-test="settings-renew"]')
    await wrapper.get('[data-test="dialog-scrim"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-test="renew-dialog"]').exists()).toBe(false)
    wrapper.unmount()
  })
})
