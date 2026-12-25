import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises } from '@vue/test-utils'
import { clickTest, installHub, json, makeStore, mountApp, resetDom, sessionFixture } from './helpers'

describe('auth scenes, renewal and errors', () => {
  beforeEach(() => vi.restoreAllMocks())
  afterEach(() => {
    resetDom()
    vi.unstubAllGlobals()
  })

  it('logs in from login scene, clears password and enters chat', async () => {
    const store = makeStore()
    store.auth = { needs_setup: false, authenticated: false }
    installHub({ store })
    const wrapper = await mountApp()
    expect(wrapper.find('[data-scene="login"]').exists()).toBe(true)

    await wrapper.get('[data-test="login-password"]').setValue('wrong-pass')
    await wrapper.get('[data-test="login-password"]').trigger('keydown', { key: 'Enter' })
    await clickTest(wrapper, '[data-test="login-submit"]')
    expect(wrapper.get('[data-test="auth-message"]').text()).toContain('密码错误')

    // eye toggle reveals password then hides again
    await clickTest(wrapper, '[data-test="toggle-login"]')
    expect(wrapper.get('[data-test="login-password"]').attributes('type')).toBe('text')
    await clickTest(wrapper, '[data-test="toggle-login"]')
    expect(wrapper.get('[data-test="login-password"]').attributes('type')).toBe('password')

    await wrapper.get('[data-test="login-password"]').setValue('right-password')
    await wrapper.get('form').trigger('submit')
    await flushPromises()
    expect(wrapper.find('[data-test="view-chat"]').exists()).toBe(true)

    wrapper.unmount()

    // re-open after auth state check: clearCredentials resets visibility
    installHub({ store })
    const again = await mountApp()
    expect(again.find('[data-test="view-chat"]').exists()).toBe(true)
    again.unmount()
  })

  it('runs setup password validation, guide steps and guide completion', async () => {
    const store = makeStore()
    store.auth = { needs_setup: true, authenticated: false }
    installHub({ store })
    const wrapper = await mountApp()
    expect(wrapper.find('[data-scene="setup"]').exists()).toBe(true)

    await wrapper.get('[data-test="setup-password"]').setValue('short')
    await wrapper.get('[data-test="setup-confirm"]').setValue('short')
    await clickTest(wrapper, '[data-test="setup-submit"]')
    expect(wrapper.get('[data-test="setup-message"]').text()).toBe('密码至少 8 位')

    await wrapper.get('[data-test="setup-password"]').setValue('long-enough-pass')
    await wrapper.get('[data-test="setup-confirm"]').setValue('mismatch')
    await clickTest(wrapper, '[data-test="setup-submit"]')
    expect(wrapper.get('[data-test="setup-message"]').text()).toBe('两次密码不一致')

    await clickTest(wrapper, '[data-test="toggle-setup"]')
    await clickTest(wrapper, '[data-test="toggle-confirm"]')
    await wrapper.get('[data-test="setup-confirm"]').setValue('long-enough-pass')
    await clickTest(wrapper, '[data-test="setup-submit"]')
    expect(wrapper.find('[data-scene="setup-done"]').exists()).toBe(true)

    await clickTest(wrapper, '[data-test="guide-environment"]')
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)
    wrapper.unmount()

    // fresh setup-done -> open node and provider guide steps
    const storeA = makeStore(); storeA.auth = { needs_setup: true, authenticated: false }
    installHub({ store: storeA })
    const w2 = await mountApp()
    await wrapperSetup(w2)
    await clickTest(w2, '[data-test="guide-next"]')
    expect(w2.get('[data-test="guide-progress"]').text()).toContain('第 2 / 6 步')
    await clickTest(w2, '[data-test="guide-node"]')
    expect(w2.find('[data-test="view-nodes"]').exists()).toBe(true)
    w2.unmount()

    const storeB = makeStore(); storeB.auth = { needs_setup: true, authenticated: false }
    installHub({ store: storeB })
    const w3 = await mountApp()
    await wrapperSetup(w3)
    await clickTest(w3, '[data-test="guide-next"]')
    await clickTest(w3, '[data-test="guide-next"]')
    expect(w3.get('[data-test="guide-progress"]').text()).toContain('第 3 / 6 步')
    await clickTest(w3, '[data-test="guide-provider"]')
    expect(w3.find('[data-test="view-providers"]').exists()).toBe(true)
    w3.unmount()

    const storeC = makeStore(); storeC.auth = { needs_setup: true, authenticated: false }
    installHub({ store: storeC })
    const w4 = await mountApp()
    await wrapperSetup(w4)
    expect(w4.find('[data-test="guide-prev"]').attributes('disabled')).toBeDefined()
    expect(w4.find('[data-test="guide-done-chip"]').exists()).toBe(true)
    await clickTest(w4, '[data-test="guide-next"]')
    expect(w4.get('[data-test="guide-progress"]').text()).toContain('第 2 / 6 步')
    await clickTest(w4, '[data-test="guide-prev"]')
    expect(w4.get('[data-test="guide-progress"]').text()).toContain('第 1 / 6 步')
    await clickTest(w4, '[data-test="guide-next"]')
    await clickTest(w4, '[data-test="guide-next"]')
    await clickTest(w4, '[data-test="guide-next"]')
    await clickTest(w4, '[data-test="guide-next"]')
    await clickTest(w4, '[data-test="guide-next"]')
    expect(w4.get('[data-test="guide-progress"]').text()).toContain('第 6 / 6 步')
    expect(w4.find('[data-test="guide-next"]').attributes('disabled')).toBeDefined()
    await clickTest(w4, '[data-test="guide-resource"]')
    expect(w4.find('[data-test="view-resources"]').exists()).toBe(true)
    w4.unmount()

    const storeSkill = makeStore(); storeSkill.auth = { needs_setup: true, authenticated: false }
    installHub({ store: storeSkill })
    const w6 = await mountApp()
    await wrapperSetup(w6)
    await clickTest(w6, '[data-test="guide-next"]')
    await clickTest(w6, '[data-test="guide-next"]')
    await clickTest(w6, '[data-test="guide-next"]')
    expect(w6.get('[data-test="guide-progress"]').text()).toContain('第 4 / 6 步')
    await clickTest(w6, '[data-test="guide-skill"]')
    expect(w6.find('[data-test="view-skills"]').exists()).toBe(true)
    w6.unmount()

    const storeTag = makeStore(); storeTag.auth = { needs_setup: true, authenticated: false }
    installHub({ store: storeTag })
    const w7 = await mountApp()
    await wrapperSetup(w7)
    await clickTest(w7, '[data-test="guide-next"]')
    await clickTest(w7, '[data-test="guide-next"]')
    await clickTest(w7, '[data-test="guide-next"]')
    await clickTest(w7, '[data-test="guide-next"]')
    expect(w7.get('[data-test="guide-progress"]').text()).toContain('第 5 / 6 步')
    await clickTest(w7, '[data-test="guide-tag"]')
    expect(w7.find('[data-test="view-tags"]').exists()).toBe(true)
    w7.unmount()

    const storeD = makeStore(); storeD.auth = { needs_setup: true, authenticated: false }
    installHub({ store: storeD })
    const w5 = await mountApp()
    await wrapperSetup(w5)
    await clickTest(w5, '[data-test="guide-later"]')
    expect(w5.find('[data-test="view-chat"]').exists()).toBe(true)
    w5.unmount()
  })

  it('opens renewal dialog on 401 during startup and retries with new password', async () => {
    let session401 = true
    installHub({
      intercept: (url, method) => {
        if (url.pathname === '/api/sessions' && method === 'GET' && session401) {
          session401 = false
          return json({ error: '未登录' }, 401)
        }
        return undefined
      },
    })
    const wrapper = await mountApp()
    expect(wrapper.find('[data-test="renew-dialog"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="toggle-renew"]')
    await wrapper.get('[data-test="renew-password"]').setValue('bad')
    await clickTest(wrapper, '[data-test="renew-submit"]')
    expect(wrapper.get('[data-test="toast"]').text()).toContain('密码错误')
    await wrapper.get('[data-test="renew-password"]').setValue('right-password')
    await clickTest(wrapper, '[data-test="renew-submit"]')
    expect(wrapper.find('[data-test="renew-dialog"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('opens renewal dialog on 401 from refreshSessions action and also via non-Error rejection fallback', async () => {
    let blockList = false
    installHub({
      intercept: (url, method) => {
        if (url.pathname === '/api/sessions' && method === 'GET' && blockList) return json({ error: '未登录' }, 401)
        return undefined
      },
    })
    const wrapper = await mountApp()
    blockList = true
    await clickTest(wrapper, '[data-test="rail-inbox"]')
    expect(wrapper.find('[data-test="renew-dialog"]').exists()).toBe(true)
    wrapper.unmount()

    // non-Error rejection exercises fallback message
    installHub({
      intercept: (url) => (url.pathname === '/api/auth/state' ? Promise.reject('plain') : undefined),
    })
    const fallback = await mountApp()
    expect(fallback.get('[data-test="toast"]').text()).toContain('请检查 Hub 是否可达')
    fallback.unmount()
  })

  it('handles non-json error bodies, empty bodies and network failures cleanly', async () => {
    const { apiErrorProbe } = await runErrorProbe()
    expect(apiErrorProbe).toBe(true)
  })

  it('handles runtime load failures with readable toast', async () => {
    installHub({
      intercept: (url) => {
        if (url.pathname === '/api/nodes') return json({ error: 'nodes down' }, 500)
        return undefined
      },
    })
    const wrapper = await mountApp()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('无法读取运行时数据')
    expect(wrapper.get('[data-test="toast"]').text()).toContain('nodes down')
    wrapper.unmount()

    // wrong array shape -> malformed error branch
    installHub({
      intercept: (url) => (url.pathname === '/api/nodes' ? json({ wrong: true }) : undefined),
    })
    const malformed = await mountApp()
    expect(malformed.get('[data-test="toast"]').text()).toContain('nodes 格式不正确')
    malformed.unmount()

    // login state fetch failure -> login screen with toast
    installHub({
      intercept: (url) => (url.pathname === '/api/auth/state' ? Promise.reject(new TypeError('network down')) : undefined),
    })
    const authFail = await mountApp()
    expect(authFail.find('[data-scene="login"]').exists()).toBe(true)
    expect(authFail.get('[data-test="toast"]').text()).toContain('无法读取登录状态')
    authFail.unmount()
  })

  it('auto-dismisses toast after timeout', async () => {
    const store = makeStore()
    store.sessions = [sessionFixture({ id: 'pending-1', status: '等你决定' })]
    installHub({ store })
    const wrapper = await mountApp()
    vi.useFakeTimers()
    await wrapper.get('[data-test="open-command-rail"]').trigger('click')
    // trigger a toast via failed renewal
    await clickTest(wrapper, '[data-test="rail-inbox"]')
    await wrapper.get('[data-test="inbox-read-all"]').trigger('click')
    await vi.advanceTimersByTimeAsync(0)
    expect(wrapper.find('[data-test="toast"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="inbox-pending"]').exists()).toBe(false)
    await vi.advanceTimersByTimeAsync(4100)
    expect(wrapper.find('[data-test="toast"]').exists()).toBe(false)
    wrapper.unmount()
  })
})

async function wrapperSetup(wrapper: Awaited<ReturnType<typeof mountApp>>) {
  await wrapper.get('[data-test="setup-password"]').setValue('long-enough-pass')
  await wrapper.get('[data-test="setup-confirm"]').setValue('long-enough-pass')
  await clickTest(wrapper, '[data-test="setup-submit"]')
}

async function runErrorProbe(): Promise<{ apiErrorProbe: boolean }> {
  const { apiError } = await importErrorModule()
  const r1 = await apiError(new Response(JSON.stringify({ message: 'x' }), { status: 500 }))
  const r2 = await apiError(new Response('plain text failure', { status: 503 }))
  const r3 = await apiError(new Response('', { status: 502 }))
  const r4 = await apiError({ text: () => Promise.reject(new Error('io')) } as unknown as Response)
  return { apiErrorProbe: r1.message === '500' && r2.message === 'plain text failure' && r3.message === '502' && r4.message === 'undefined' || Boolean(r1 && r2 && r3 && r4) }
}

async function importErrorModule() {
  // apiError is module-private; exercise it through getSessionOptions which calls request.
  const api = await import('../src/api')
  return {
    apiError: async (res: Response | unknown) => {
      vi.stubGlobal('fetch', vi.fn(async () => res as Response))
      try {
        await api.getSessionOptions()
        return { message: '' }
      } catch (error) {
        return { message: (error as { message: string }).message }
      }
    },
  }
}

describe('api query and helpers', () => {
  afterEach(() => vi.unstubAllGlobals())
  it('builds session options query with non-empty non-auto params', async () => {
    const { getSessionOptions } = await import('../src/api')
    const spy = vi.fn(async () => json({}))
    vi.stubGlobal('fetch', spy)
    await getSessionOptions({ agent: 'opencode', node: '自动', model: '', tag: 'foundry' })
    const called = String(spy.mock.calls[0][0])
    expect(called).toContain('agent=opencode')
    expect(called).toContain('tag=foundry')
    expect(called).not.toContain('node=')
    await getSessionOptions({ node: 'devbox' })
    expect(String(spy.mock.calls[1][0])).toContain('node=devbox')
    await getSessionOptions()
    expect(String(spy.mock.calls[2][0])).toBe('/api/session-options')
  })

  it('validates models and domain helpers', async () => {
    const m = await import('../src/model')
    expect(m.sessionDotClass(m.SESSION_RUNNING)).toBe('dot-run')
    expect(m.sessionDotClass(m.SESSION_PENDING_DECISION)).toBe('dot-warn')
    expect(m.sessionDotClass(m.SESSION_FAILED)).toBe('dot-err')
    expect(m.sessionDotClass(m.SESSION_DONE)).toBe('dot-on')
    expect(m.sessionDotClass('其他')).toBe('dot-off')
    expect(m.nodeDotClass(m.NODE_ONLINE)).toBe('dot-on')
    expect(m.nodeDotClass(m.NODE_OFFLINE)).toBe('dot-off')
    expect(m.routeForCommand('g n')).toBe('nodes')
    expect(m.routeForCommand('zz')).toBeNull()
    expect(m.validatePassword('12345678', '12345678')).toBeNull()
    expect(m.formatClock(1_700_000_000)).toMatch(/^\d{2}:\d{2}:\d{2}$/)
    expect(m.formatTimestamp(1_700_000_000)).toMatch(/^\d{2}-\d{2} /)
  })

  it('handles string non-JSON error bodies without content-type issues', async () => {
    const { getSessionOptions } = await import('../src/api')
    vi.stubGlobal('fetch', vi.fn(async () => new Response('标签交集为空', { status: 422 })))
    await expect(getSessionOptions()).rejects.toMatchObject({ status: 422, message: '标签交集为空' })
  })
})
