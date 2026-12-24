import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises } from '@vue/test-utils'
import { clickTest, installHub, makeStore, mountApp, resetDom, sessionFixture } from './helpers'
import type { SessionEvent } from '../src/api'

function ev(id: number, kind: string, body: string, extra: Partial<SessionEvent> = {}): SessionEvent {
  return { id, session_id: 's1', kind, body, tool_name: '', tool_detail: '', diff: '', created_at: 1_700_000_000 + id * 10, ...extra }
}

describe('conversation detail', () => {
  beforeEach(() => vi.restoreAllMocks())
  afterEach(() => {
    resetDom()
    vi.unstubAllGlobals()
  })

  it('renders meta, events, collapsible steps, tool cards and diff lines', async () => {
    const store = makeStore({
      sessions: [sessionFixture({ status: '在跑' })],
      events: {
        s1: [
          ev(1, 'user', '查一下慢查询'),
          ev(2, 'tool', 'SELECT 1', { tool_name: 'sql.query', tool_detail: 'completed' }),
          ev(3, 'tool', 'ALTER TABLE', { tool_name: 'sql.write', tool_detail: 'in_progress' }),
          ev(4, 'agent', '写好迁移脚本', { diff: '+ CREATE INDEX x;\n- DROP INDEX y;' }),
          ev(5, 'warn', '只读资源警告'),
          ev(6, 'error', '超时错误'),
        ],
      },
    })
    installHub({ store })
    const wrapper = await mountApp()

    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    expect(wrapper.find('[data-test="view-conversation"]').exists()).toBe(true)
    expect(wrapper.get('.conv-head .meta').text()).toContain('s1 · work · opencode')
    expect(wrapper.get('.conv-head .meta').text()).toContain('标签 #foundry')
    expect(wrapper.get('[data-test="events"]').text()).toContain('查一下慢查询')
    expect(wrapper.get('[data-test="events"]').text()).toContain('写好迁移脚本')
    expect(wrapper.get('.diff').text()).toContain('+ CREATE INDEX x;')

    // steps: 1/2 done; toggle closed and open
    expect(wrapper.get('[data-test="steps"]').text()).toContain('1 / 2 步')
    expect(wrapper.get('[data-test="steps"]').classes()).not.toContain('closed')
    await clickTest(wrapper, '[data-test="steps-toggle"]')
    expect(wrapper.get('[data-test="steps"]').classes()).toContain('closed')
    await clickTest(wrapper, '[data-test="steps-toggle"]')
    expect(wrapper.get('[data-test="steps"]').classes()).not.toContain('closed')

    // toolcard expand / collapse
    const cards = wrapper.findAll('[data-test="toolcard"]')
    expect(cards[0].classes()).not.toContain('open')
    await cards[0].get('.th').trigger('click')
    await flushPromises()
    expect(wrapper.findAll('[data-test="toolcard"]')[0].classes()).toContain('open')
    await wrapper.findAll('[data-test="toolcard"]')[0].get('.th').trigger('click')
    await flushPromises()
    expect(wrapper.findAll('[data-test="toolcard"]')[0].classes()).not.toContain('open')

    // permission card hidden while running, bypass chip updates
    expect(wrapper.find('[data-test="perm-card"]').exists()).toBe(false)
    await clickTest(wrapper, '[data-test="bypass-toggle"]')
    expect(wrapper.get('[data-test="perm-chip"]').text()).toBe('权限：自动放行')
    await clickTest(wrapper, '[data-test="bypass-toggle"]')
    expect(wrapper.get('[data-test="perm-chip"]').text()).toBe('权限：需要批准')
    wrapper.unmount()
  })

  it('renders empty events hint when session has no events yet', async () => {
    const emptyStore = makeStore({ sessions: [sessionFixture()], events: {} })
    installHub({ store: emptyStore })
    const second = await mountApp()
    await clickTest(second, '[data-test="rail-session-s1"]')
    expect(second.get('[data-test="events-empty"]').text()).toContain('还没有事件')
    second.unmount()
  })

  it('handles permission actions, dock tabs and follow-up prompts', async () => {
    const store = makeStore({
      sessions: [sessionFixture({ status: '等你决定', tag: '' })],
      events: { s1: [ev(1, 'tool', '', { tool_name: '', tool_detail: 'in_progress' })] },
      permissions: {
        s1: { request_id: 'req-1', session_id: 's1', title: '运行 cargo test', tool_name: 'bash', options: ['allow_once', 'reject_once'], status: '待批准', decision: '', auto: false },
      },
    })
    installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')

    expect(wrapper.get('[data-test="perm-card"]').exists()).toBe(true)
    expect(wrapper.get('[data-test="perm-card"] .pm').text()).toBe('运行 cargo test')
    expect(wrapper.get('.meta').text()).toContain('· devbox') // no tag suffix
    expect(wrapper.findAll('[data-test="step-item"]')[0].text()).toContain('进行中')

    await clickTest(wrapper, '[data-test="perm-approve"]')
    expect(wrapper.get('[data-test="perm-card"]').classes()).toContain('bypassed')
    expect(wrapper.get('[data-test="perm-card"]').text()).toContain('已批准这次')
    await clickTest(wrapper, '[data-test="bypass-toggle"]') // off (still bypassed because permNote set)
    await clickTest(wrapper, '[data-test="perm-session"]')
    expect(wrapper.get('[data-test="perm-card"]').text()).toContain('本会话都允许此类')
    await clickTest(wrapper, '[data-test="perm-reject"]')
    expect(wrapper.get('[data-test="perm-card"]').text()).toContain('已拒绝')

    // dock open via perm card -> tabs -> close
    await clickTest(wrapper, '[data-test="perm-open-res"]')
    expect(wrapper.get('[data-test="dock"]').exists()).toBe(true)
    expect(document.querySelector('.app-root.has-dock')).not.toBeNull()
    await clickTest(wrapper, '[data-test="dock-tab-term"]')
    expect(wrapper.get('.term').text()).toContain('devbox')
    await clickTest(wrapper, '[data-test="dock-tab-sql"]')
    expect(wrapper.get('.sql-editor').text()).toContain('SELECT 1')
    await clickTest(wrapper, '[data-test="dock-close"]')
    expect(wrapper.find('[data-test="dock"]').exists()).toBe(false)

    await clickTest(wrapper, '[data-test="open-dock"]')
    expect(wrapper.find('[data-test="dock"]').exists()).toBe(true)

    // follow-up via button and Enter
    await wrapper.get('[data-test="draft-input"]').setValue('继续看看')
    await clickTest(wrapper, '[data-test="send-draft"]')
    expect(wrapper.get('[data-test="toast"]').text()).toBe('已下发继续消息')
    expect(wrapper.get('[data-test="draft-input"]').element).toHaveProperty('value', '')

    // empty draft does nothing; Shift+Enter newline
    await wrapper.get('[data-test="draft-input"]').trigger('keydown', { key: 'Enter', shiftKey: true })
    await wrapper.get('[data-test="draft-input"]').trigger('keydown', { key: 'Enter' })
    await flushPromises()
    // non-empty then Enter
    await wrapper.get('[data-test="draft-input"]').setValue('再来一条')
    await wrapper.get('[data-test="draft-input"]').trigger('keydown', { key: 'Enter' })
    await flushPromises()
    expect((wrapper.get('[data-test="draft-input"]').element as HTMLTextAreaElement).value).toBe('')

    // leaving conversation hides dock
    await clickTest(wrapper, '[data-test="rail-new-chat"]')
    expect(wrapper.find('[data-test="dock"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('surfaces sessionEvents and resume failures as toasts', async () => {
    installHub({
      store: makeStore({ sessions: [sessionFixture()] }),
      intercept: (url, method) => {
        if (url.pathname === '/api/sessions/s1/events') return new Response(JSON.stringify({ error: '事件读取失败' }), { status: 500, headers: { 'content-type': 'application/json' } })
        if (url.pathname === '/api/sessions/resume' && method === 'POST') return new Response('boom', { status: 503 })
        return undefined
      },
    })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    expect(wrapper.get('[data-test="toast"]').text()).toContain('事件读取失败')

    await wrapper.get('[data-test="draft-input"]').setValue('hi')
    await clickTest(wrapper, '[data-test="send-draft"]')
    expect(wrapper.get('[data-test="toast"]').text()).toContain('boom')
    wrapper.unmount()
  })
})

describe('permission hub integration failures', () => {
  it('keeps card and switch unchanged when Hub rejects permission or bypass calls', async () => {
    const perm = { request_id: 'req-9', session_id: 's1', title: '写文件', tool_name: 'edit', options: [], status: '待批准', decision: '', auto: false }
    const store = makeStore({
      sessions: [sessionFixture({ status: '等你决定' })],
      permissions: { s1: { ...perm } },
    })
    let failNext = false
    installHub({
      store,
      intercept: (url) => {
        if (!url.pathname.includes('/permission') && !url.pathname.includes('/bypass')) return undefined
        if (failNext) return new Response(JSON.stringify({ error: 'boom' }), { status: 500 })
        return undefined
      },
    })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    expect(wrapper.get('[data-test="perm-card"]').text()).toContain('写文件')
    failNext = true
    await clickTest(wrapper, '[data-test="perm-reject"]')
    expect(wrapper.get('[data-test="perm-card"]').classes()).not.toContain('bypassed')
    await clickTest(wrapper, '[data-test="bypass-toggle"]')
    expect(wrapper.get('[data-test="perm-chip"]').text()).toBe('权限：需要批准')

    failNext = true
    // loadPermission failure when opening a session is surfaced via toast.
    await clickTest(wrapper, '[data-test="rail-new-chat"]')
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    expect(wrapper.get('[data-test="toast"]').text()).toContain('boom')

    failNext = false
    await clickTest(wrapper, '[data-test="bypass-toggle"]')
    expect(wrapper.get('[data-test="perm-card"] .auto').text()).toContain('已开启 bypass')
    await clickTest(wrapper, '[data-test="bypass-toggle"]')
    expect(wrapper.get('[data-test="perm-chip"]').text()).toBe('权限：需要批准')

    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    expect(wrapper.get('[data-test="perm-card"]').text()).toContain('写文件')
    await clickTest(wrapper, '[data-test="perm-session"]')
    expect(wrapper.get('[data-test="perm-card"]').text()).toContain('本会话都允许此类')
    wrapper.unmount()
  })
})
