import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises } from '@vue/test-utils'
import { clickTest, installHub, json, makeStore, mountApp, resetDom, resourceFixture, sessionFixture } from './helpers'
import type { SessionEvent, SessionStep } from '../src/api'
import '../src/styles.css'

function ev(id: number, kind: string, body: string, extra: Partial<SessionEvent> = {}): SessionEvent {
  return { id, session_id: 's1', kind, body, tool_name: '', tool_detail: '', diff: '', created_at: 1_700_000_000 + id * 10, ...extra }
}

function step(seq: number, title: string, status: string, extra: Partial<SessionStep> = {}): SessionStep {
  return { session_id: 's1', seq, title, status, started_at: 1_700_000_000, finished_at: status === 'completed' ? 1_700_000_010 : null, attempt: 1, fd_detail: {}, ...extra }
}

describe('conversation detail', () => {
  beforeEach(() => vi.restoreAllMocks())
  afterEach(() => {
    resetDom()
    vi.unstubAllGlobals()
  })

  it('grants a sensitive resource to the active session from the dock', async () => {
    const store = makeStore({
      sessions: [sessionFixture({ status: '在跑' })],
      environments: [
        {
          name: 'work',
          purpose: '日常环境',
          admission: '一次性令牌',
          resources: [resourceFixture(1, 'staging-mysql', { fd_sensitive: true, fd_session_grants: '' })],
          available_resources: [{ resource: resourceFixture(1, 'staging-mysql', { fd_sensitive: true, fd_session_grants: '' }), enabled: true }],
          next_resource_id: 2,
          nodes: ['devbox'],
          agents: ['opencode'],
        },
      ],
    })
    const { calls } = installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    await clickTest(wrapper, '[data-test="rail-resource-1"]')
    expect(wrapper.get('[data-test="dock-grant-chip"]').text()).toContain('未授权')
    await clickTest(wrapper, '[data-test="dock-grant"]')
    expect(calls.some((c) => c.method === 'POST' && c.url === '/api/sessions/s1/resources/1/grant')).toBe(true)
    expect(wrapper.get('[data-test="dock-grant-chip"]').text()).toContain('已授权本会话')
    expect(wrapper.find('[data-test="dock-grant"]').exists()).toBe(false)
    expect(wrapper.get('[data-test="toast"]').text()).toContain('已授权本会话')
    wrapper.unmount()
  })

  it('uploads draft attachments, removes them and renders attachment event metadata', async () => {
    const store = makeStore({
      sessions: [sessionFixture()],
      events: { s1: [ev(1, 'user', '看这个文件', { tool_name: 'fd.attachments', tool_detail: 'note.txt · text/plain · 3 B' })] },
    })
    const { calls } = installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    expect(wrapper.get('[data-test="event-attachments"]').text()).toContain('note.txt · text/plain · 3 B')

    const file = new File(['abc'], 'note.txt', { type: 'text/plain' })
    const input = wrapper.get('[data-test="draft-file-input"]')
    Object.defineProperty(input.element, 'files', { value: [file], configurable: true })
    await input.trigger('change')
    await flushPromises()
    expect(wrapper.get('[data-test="draft-attachment"]').text()).toContain('note.txt')

    await clickTest(wrapper, '[data-test="remove-draft-attachment"]')
    expect(wrapper.find('[data-test="draft-attachments"]').exists()).toBe(false)

    const dropped = new File(['dropped'], 'drop.md', { type: 'text/markdown' })
    const dataTransfer = new DataTransfer()
    dataTransfer.items.add(dropped)
    await wrapper.get('.compose-foot').trigger('dragover')
    await wrapper.get('.compose-foot').trigger('drop', { dataTransfer })
    await flushPromises()
    expect(wrapper.get('[data-test="draft-attachment"]').text()).toContain('drop.md')
    await clickTest(wrapper, '[data-test="remove-draft-attachment"]')

    Object.defineProperty(input.element, 'files', { value: [file], configurable: true })
    await input.trigger('change')
    await flushPromises()
    await clickTest(wrapper, '[data-test="send-draft"]')
    await flushPromises()
    const upload = calls.find((call) => call.method === 'POST' && call.url === '/api/attachments')
    expect((upload?.body.file as File).name).toBe('note.txt')
    const resume = calls.find((call) => call.method === 'POST' && call.url === '/api/sessions/resume')
    expect(resume?.body.attachments).toEqual(['att-1'])
    expect(wrapper.find('[data-test="draft-attachment"]').exists()).toBe(false)
    wrapper.unmount()
  })


  it('shows an uploading state while draft attachments upload', async () => {
    let release: (response: Response) => void = () => {}
    installHub({
      store: makeStore({ sessions: [sessionFixture()] }),
      intercept: (url, method) => {
        if (url.pathname === '/api/attachments' && method === 'POST') {
          return new Promise<Response>((resolve) => {
            release = resolve
          })
        }
        return undefined
      },
    })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    const file = new File(['abc'], 'slow.txt', { type: 'text/plain' })
    const input = wrapper.get('[data-test="draft-file-input"]')
    Object.defineProperty(input.element, 'files', { value: [file], configurable: true })
    await input.trigger('change')
    await flushPromises()
    const sending = clickTest(wrapper, '[data-test="send-draft"]')
    await flushPromises()
    expect(wrapper.get('[data-test="draft-uploading"]').text()).toContain('上传中')
    release(json({ id: 'att-1', name: 'slow.txt', mime: 'text/plain', size: 3 }))
    await sending
    await flushPromises()
    expect(wrapper.find('[data-test="draft-uploading"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('keeps draft attachments when uploading them fails', async () => {
    const store = makeStore({ sessions: [sessionFixture()] })
    const { calls } = installHub({
      store,
      intercept: (url, method) => {
        if (url.pathname === '/api/attachments' && method === 'POST') {
          return new Response(JSON.stringify({ error: '上传失败' }), { status: 500, headers: { 'content-type': 'application/json' } })
        }
        return undefined
      },
    })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    const file = new File(['abc'], 'retry.txt', { type: 'text/plain' })
    const input = wrapper.get('[data-test="draft-file-input"]')
    Object.defineProperty(input.element, 'files', { value: [file], configurable: true })
    await input.trigger('change')
    await flushPromises()
    await clickTest(wrapper, '[data-test="send-draft"]')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('操作失败：上传失败')
    expect(wrapper.get('[data-test="draft-attachment"]').text()).toContain('retry.txt')
    expect(calls.some((call) => call.method === 'POST' && call.url === '/api/sessions/resume')).toBe(false)
    wrapper.unmount()
  })

  it('renders meta, events, collapsible steps, tool cards and diff lines', async () => {
    const store = makeStore({
      sessions: [sessionFixture({ status: '在跑' })],
      steps: {
        s1: [step(1, '分析', 'completed'), step(2, '实现', 'in_progress', { attempt: 2 })],
      },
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
    expect(wrapper.get('.conv-head .meta').text()).toContain('devbox')
    expect(wrapper.get('[data-test="events"]').text()).toContain('查一下慢查询')
    expect(wrapper.get('[data-test="events"]').text()).toContain('写好迁移脚本')
    expect(wrapper.get('.diff').text()).toContain('+ CREATE INDEX x;')

    // steps: 1/2 done; toggle closed and open
    expect(wrapper.get('[data-test="steps"]').text()).toContain('1 / 2 步')
    expect(wrapper.get('[data-test="steps"]').text()).toContain('completed')
    expect(wrapper.get('[data-test="steps"]').text()).toContain('in_progress')
    expect(wrapper.get('[data-test="steps"]').text()).toContain('×2')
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
    expect(second.find('[data-test="steps"]').exists()).toBe(false)
    second.unmount()
  })

  it('handles permission actions, dock tabs and follow-up prompts', async () => {
    const store = makeStore({
      sessions: [sessionFixture({ status: '等你决定', project_id: '' })],
      steps: { s1: [step(1, '等待批准', 'in_progress'), step(2, '待处理', 'pending')] },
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
    expect(wrapper.findAll('[data-test="step-item"]')[0].text()).toContain('in_progress')
    expect(wrapper.findAll('[data-test="step-item"]')[0].text()).toContain('等待批准')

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
    expect(wrapper.get('[data-test="sql-input"]').text()).toContain('SELECT')
    expect(wrapper.get('[data-test="pane-tab-resource"]').text()).toContain('staging-mysql')
    expect(wrapper.get('[data-test="dock-grant-chip"]').text()).toContain('未授权')
    await clickTest(wrapper, '[data-test="dock-grant"]')
    expect(wrapper.get('[data-test="dock-grant-chip"]').text()).toContain('已授权本会话')
    expect(wrapper.find('[data-test="dock-grant"]').exists()).toBe(false)
    await clickTest(wrapper, '[data-test="pane-tab-close"]')
    expect(wrapper.find('[data-test="dock"]').exists()).toBe(false)

    expect(wrapper.find('[data-test="view-conversation"] [data-test="open-dock"]').exists()).toBe(false)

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

  it('only auto-scrolls the event stream when the user is at the bottom', async () => {
    vi.useFakeTimers()
    const store = makeStore({
      sessions: [sessionFixture({ status: '在跑' })],
      events: { s1: [ev(1, 'user', '开始')] },
    })
    installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    const el = wrapper.get('[data-test="events"]').element as HTMLElement
    let scrollTop = 0
    Object.defineProperty(el, 'scrollHeight', { configurable: true, value: 600 })
    Object.defineProperty(el, 'clientHeight', { configurable: true, value: 300 })
    Object.defineProperty(el, 'scrollTop', {
      configurable: true,
      get: () => scrollTop,
      set: (value: number) => { scrollTop = value },
    })
    scrollTop = 0
    el.dispatchEvent(new Event('scroll'))
    store.events.s1 = [ev(1, 'user', '开始'), ev(2, 'agent', '新回复')]
    await vi.advanceTimersByTimeAsync(1500)
    await flushPromises()
    expect(wrapper.get('[data-test="events"]').text()).toContain('新回复')
    expect(scrollTop).toBe(0)
    await clickTest(wrapper, '[data-test="jump-bottom"]')
    expect(scrollTop).toBe(600)
    expect(wrapper.find('[data-test="jump-bottom"]').exists()).toBe(false)

    scrollTop = 300
    el.dispatchEvent(new Event('scroll'))
    store.events.s1 = [ev(1, 'user', '开始'), ev(2, 'agent', '新回复'), ev(3, 'agent', '再来一条')]
    await vi.advanceTimersByTimeAsync(1500)
    await flushPromises()
    expect(scrollTop).toBe(600)
    wrapper.unmount()
  })

  it('polls active conversation for new events and permission requests', async () => {
    vi.useFakeTimers()
    const store = makeStore({
      sessions: [sessionFixture({ status: '在跑' })],
      events: { s1: [ev(1, 'user', '开始')] },
    })
    let pollCount = 0
    installHub({
      store,
      intercept: (url) => {
        if (url.pathname === '/api/sessions/s1/events' && pollCount > 0) {
          pollCount += 1
          return undefined
        }
        return undefined
      },
    })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    expect(wrapper.get('[data-test="events"]').text()).toContain('开始')
    await clickTest(wrapper, '[data-test="rail-environments"]')
    await vi.advanceTimersByTimeAsync(1500)
    await flushPromises()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    store.events.s1 = [ev(1, 'user', '开始'), ev(2, 'agent', '新回复')]
    pollCount = 1
    await vi.advanceTimersByTimeAsync(1500)
    await flushPromises()
    expect(wrapper.get('[data-test="events"]').text()).toContain('新回复')
    await clickTest(wrapper, '[data-test="rail-new-chat"]')
    await vi.advanceTimersByTimeAsync(1500)
    await flushPromises()
    expect(wrapper.find('[data-test="view-chat"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    await clickTest(wrapper, '[data-test="rail-inbox"]')
    await vi.advanceTimersByTimeAsync(1500)
    await flushPromises()
    wrapper.unmount()
  })
})


describe('multi-pane workspace', () => {
  afterEach(() => {
    resetDom()
    vi.unstubAllGlobals()
  })

  function twoSessionStore() {
    const store = makeStore({
      sessions: [
        sessionFixture({ id: 's1', title: '会话一', status: '在跑' }),
        sessionFixture({ id: 's2', title: '会话二', status: '等你决定', environment: 'work', agent: 'opencode', agent_session_id: 'agent-s2' }),
      ],
      events: {
        s1: [ev(1, 'user', '第一会话消息')],
        s2: [
          { ...ev(1, 'user', '第二会话消息'), session_id: 's2' },
          { ...ev(2, 'agent', '第二会话回复'), session_id: 's2' },
        ],
      },
      permissions: {
        s2: { request_id: 'req-s2', session_id: 's2', title: '写第二会话文件', tool_name: 'edit', options: [], status: '待批准', decision: '', auto: false },
      },
    })
    return store
  }

  it('shows two sessions side by side in separate panes with isolated event streams', async () => {
    installHub({ store: twoSessionStore() })
    const wrapper = await mountApp()

    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    expect(wrapper.findAll('[data-test="pane"]').length).toBe(1)
    expect(wrapper.get('[data-test="events"]').text()).toContain('第一会话消息')

    await clickTest(wrapper, '[data-test="new-pane"]')
    expect(wrapper.findAll('[data-test="pane"]').length).toBe(2)
    expect(wrapper.get('.ws-panes').classes()).toContain('multi')
    await wrapper.findAll('[data-test="pane"]')[0].trigger('click')
    await wrapper.findAll('[data-test="pane"]')[1].trigger('click')

    await clickTest(wrapper, '[data-test="rail-session-s2"]')
    const panes = wrapper.findAll('[data-test="pane"]')
    expect(panes[0].get('[data-test="events"]').text()).toContain('第一会话消息')
    expect(panes[1].get('[data-test="events"]').text()).toContain('第二会话消息')
    expect(panes[1].get('[data-test="events"]').text()).toContain('第二会话回复')
    expect(panes[0].get('[data-test="events"]').text()).not.toContain('第二会话消息')
    expect(panes[0].find('[data-test="perm-card"]').exists()).toBe(false)
    expect(panes[1].get('[data-test="perm-card"]').text()).toContain('写第二会话文件')

    // closing the second pane keeps the first pane and its session
    await wrapper.findAll('[data-test="close-pane"]')[1].trigger('click')
    await flushPromises()
    expect(wrapper.findAll('[data-test="pane"]').length).toBe(1)
    expect(wrapper.get('.ws-panes').classes()).toContain('single')
    expect(wrapper.get('[data-test="events"]').text()).toContain('第一会话消息')
    wrapper.unmount()
  })

  it('opens resource tabs next to session tabs in the same pane and scopes grants per session', async () => {
    const store = twoSessionStore()
    installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    await clickTest(wrapper, '[data-test="rail-resource-1"]')
    expect(wrapper.find('[data-test="dock"]').exists()).toBe(true)
    expect(wrapper.findAll('[data-test="pane-tab-session"]').length).toBe(1)
    expect(wrapper.findAll('[data-test="pane-tab-resource"]').length).toBe(1)

    // switch to session tab then back to resource tab
    await clickTest(wrapper, '[data-test="pane-tab-session"]')
    expect(wrapper.find('[data-test="events"]').exists()).toBe(true)
    // closing the session tab leaves the resource tab open and keeps the dock visible
    await clickTest(wrapper, '[data-test="pane-tab-close"]')
    expect(wrapper.find('[data-test="dock"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="pane-tab-resource"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="pane-tab-close"]')
    expect(wrapper.find('[data-test="pane-empty"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="pane-empty"] button')
    expect(wrapper.find('[data-test="view-chat"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    await clickTest(wrapper, '[data-test="workspace-new-chat"]')
    expect(wrapper.find('[data-test="view-chat"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    await clickTest(wrapper, '[data-test="rail-resource-1"]')
    expect(wrapper.find('[data-test="dock"]').exists()).toBe(true)

    // switch to session tab then back to resource tab
    await clickTest(wrapper, '[data-test="pane-tab-session"]')
    expect(wrapper.find('[data-test="events"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="pane-tab-resource"]')
    expect(wrapper.find('[data-test="dock"]').exists()).toBe(true)

    // the resource tab renders a single pane tab bar, not a nested dock bar
    expect(wrapper.find('[data-test="dock-tab-sql"]').exists()).toBe(false)
    expect(wrapper.get('[data-test="pane-tab-resource"]').text()).toContain('staging-mysql')

    // close the resource tab, session tab stays
    await clickTest(wrapper, '[data-test="pane-tab-close"]')
    expect(wrapper.find('[data-test="dock"]').exists()).toBe(false)
    expect(wrapper.find('[data-test="events"]').exists()).toBe(true)

    // close the last tab empties the pane
    await clickTest(wrapper, '[data-test="pane-tab-close"]')
    expect(wrapper.find('[data-test="pane-empty"]').exists()).toBe(true)

    // opening a resource from the rail with no active session still opens in the session of that env
    await clickTest(wrapper, '[data-test="rail-resource-1"]')
    expect(wrapper.find('[data-test="view-conversation"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="dock"]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('aligns user events right and other events left, and renders readable probe summary', async () => {
    const store = makeStore({
      sessions: [sessionFixture({ id: 's1' })],
      events: { s1: [ev(1, 'user', '我的输入'), ev(2, 'agent', 'agent 回复'), ev(3, 'warn', '警告')] },
    })
    installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    const items = wrapper.findAll('[data-test="event-item"]')
    expect(items[0].classes()).toContain('user')
    expect(items[1].classes()).toContain('agent')
    expect(getComputedStyle(items[0].element).textAlign).toBe('right')
    expect(getComputedStyle(items[1].element).textAlign).toBe('left')
    expect(getComputedStyle(items[0].element).flexDirection).toBe('row-reverse')

    await clickTest(wrapper, '[data-test="rail-nodes"]')
    expect(wrapper.findAll('[data-test="node-unavailable-summary"]')[0].text()).toContain('1 个 agent 没找到可执行文件')
    expect(wrapper.findAll('[data-test="node-unavailable-summary"]')[1].text()).toContain('1 个 agent 起不来')
    wrapper.unmount()
  })

  it('shows a readable toast when opening sql from a permission card has no MCP resource', async () => {
    const store = makeStore({
      sessions: [sessionFixture({ id: 's1', environment: 'lab' })],
      permissions: {
        s1: { request_id: 'req-lab', session_id: 's1', title: '写 lab 文件', tool_name: 'edit', options: [], status: '待批准', decision: '', auto: false },
      },
    })
    installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    await clickTest(wrapper, '[data-test="perm-open-res"]')
    expect(wrapper.get('[data-test="toast"]').text()).toContain('这个环境还没有可用的 MCP 资源')
    wrapper.unmount()
  })

  it('keeps separate drafts per pane and sends follow-ups to the pane session', async () => {
    const { calls } = installHub({ store: twoSessionStore() })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    await clickTest(wrapper, '[data-test="new-pane"]')
    await clickTest(wrapper, '[data-test="rail-session-s2"]')

    const inputs = wrapper.findAll('[data-test="draft-input"]')
    await inputs[0].setValue('草稿一')
    await inputs[1].setValue('草稿二')
    expect((inputs[0].element as HTMLTextAreaElement).value).toBe('草稿一')
    expect((inputs[1].element as HTMLTextAreaElement).value).toBe('草稿二')

    await wrapper.findAll('[data-test="send-draft"]')[1].trigger('click')
    await flushPromises()
    const resume = calls.find((c) => c.method === 'POST' && c.url === '/api/sessions/resume')
    expect(resume?.body.fd_message).toBe('草稿二')
    expect(resume?.body.session_id).toBe('agent-s2')

    // keyboard Enter on pane 0 sends pane 0 draft
    await inputs[0].trigger('keydown', { key: 'Enter' })
    await flushPromises()
    expect(calls.filter((c) => c.url === '/api/sessions/resume').length).toBe(2)
    wrapper.unmount()
  })

  it('toggles steps, tool cards and bypass independently per pane', async () => {
    const store = makeStore({
      sessions: [sessionFixture({ id: 's1' }), sessionFixture({ id: 's2' })],
      steps: {
        s1: [step(1, 'one', 'completed'), step(2, 'two', 'in_progress')],
        s2: [step(1, 'other', 'completed', { session_id: 's2' }), step(2, 'other2', 'in_progress', { session_id: 's2' })],
      },
      events: {
        s1: [
          ev(1, 'tool', 'one', { tool_name: 'sql.query', tool_detail: 'completed' }),
          ev(2, 'tool', 'two', { tool_name: 'sql.write', tool_detail: 'in_progress' }),
        ],
        s2: [
          { ...ev(1, 'tool', 'other', { tool_name: 'bash', tool_detail: 'completed' }), session_id: 's2' },
          { ...ev(2, 'tool', 'other2', { tool_name: 'edit', tool_detail: 'in_progress' }), session_id: 's2' },
        ],
      },
    })
    installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    await clickTest(wrapper, '[data-test="new-pane"]')
    await clickTest(wrapper, '[data-test="rail-session-s2"]')

    const panes = wrapper.findAll('[data-test="pane"]')
    await panes[0].get('[data-test="steps-toggle"]').trigger('click')
    await flushPromises()
    expect(panes[0].get('[data-test="steps"]').classes()).toContain('closed')
    expect(panes[1].get('[data-test="steps"]').classes()).not.toContain('closed')

    const tool0 = panes[0].findAll('[data-test="toolcard"]')[0]
    await tool0.get('.th').trigger('click')
    await flushPromises()
    expect(wrapper.findAll('[data-test="pane"]')[0].findAll('[data-test="toolcard"]')[0].classes()).toContain('open')
    expect(wrapper.findAll('[data-test="pane"]')[1].findAll('[data-test="toolcard"]')[0].classes()).not.toContain('open')

    await wrapper.findAll('[data-test="pane"]')[1].get('[data-test="bypass-toggle"]').trigger('click')
    await flushPromises()
    expect(wrapper.findAll('[data-test="pane"]')[1].get('[data-test="perm-chip"]').text()).toBe('权限：自动放行')
    expect(wrapper.findAll('[data-test="pane"]')[0].get('[data-test="perm-chip"]').text()).toBe('权限：需要批准')
    wrapper.unmount()
  })
  it('shows project, branch and node chips with base commit tooltip and opens the project board', async () => {
    const store = makeStore({
      sessions: [
        sessionFixture({ status: '待验收', work_dir: '/var/lib/foundry/worktrees/foundry/s1', base_commit: '9f2c1ab', fd_work_branch: 'fd/session-s1' }),
        sessionFixture({ id: 's2', title: '无基线', status: '待验收', fd_work_branch: 'fd/fallback' }),
      ],
    })
    installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    expect(wrapper.get('[data-test="conv-project-chip"]').text()).toContain('Foundry')
    expect(wrapper.get('[data-test="conv-node-chip"]').text()).toBe('devbox')
    const branch = wrapper.get('[data-test="conv-branch-chip"]')
    expect(branch.text()).toBe('fd/session-s1')
    expect(branch.attributes('title')).toContain('base_commit: 9f2c1ab')
    expect(branch.attributes('title')).toContain('工作目录: /var/lib/foundry/worktrees/foundry/s1')

    await clickTest(wrapper, '[data-test="rail-session-s2"]')
    expect(wrapper.get('[data-test="conv-branch-chip"]').attributes('title')).toContain('base_commit: 未锁定')

    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    await clickTest(wrapper, '[data-test="conv-project-chip"]')
    expect(wrapper.find('[data-test="view-project"]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('completes a no-project session and resumes it back to running', async () => {
    const store = makeStore({ sessions: [sessionFixture({ project_id: '', status: '待验收' })], events: { s1: [] } })
    const { calls } = installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')

    expect(wrapper.find('[data-test="merge-btn"]').exists()).toBe(false)
    expect(wrapper.get('[data-test="merge-hint"]').text()).toContain('未绑定 Git 仓库')
    await clickTest(wrapper, '[data-test="complete-session"]')
    expect(calls.some((c) => c.method === 'POST' && c.url === '/api/sessions/s1/complete')).toBe(true)
    expect(wrapper.get('[data-test="toast"]').text()).toContain('已标记完成')
    expect(store.sessions[0].status).toBe('已完成')
    expect(wrapper.get('[data-test="rail-session-s1"] .dot').classes()).toContain('dot-on')
    expect(wrapper.get('[data-test="complete-session"]').attributes('disabled')).toBeDefined()

    await wrapper.get('[data-test="draft-input"]').setValue('继续处理')
    await clickTest(wrapper, '[data-test="send-draft"]')
    expect(calls.some((c) => c.method === 'POST' && c.url === '/api/sessions/resume')).toBe(true)
    expect(store.sessions[0].status).toBe('在跑')
    expect(wrapper.get('[data-test="rail-session-s1"] .dot').classes()).toContain('dot-run')
    wrapper.unmount()
  })

  it('keeps the merge button disabled with a hint when the project has no git binding', async () => {
    const store = makeStore({ sessions: [sessionFixture({ status: '待验收' })] })
    installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    expect(wrapper.get('[data-test="merge-btn"]').attributes('disabled')).toBeDefined()
    expect(wrapper.get('[data-test="merge-hint"]').text()).toBe('该项目未绑定 Git 平台仓库')
    expect(wrapper.find('[data-test="sync-branch"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('merges with the chosen strategy, links the PR and renders all merge states', async () => {
    const base = makeStore()
    const bound = { ...base.projects[0], git_platform_id: 'g1', git_repo: 'acme/foundry' }
    const states = ['pushing', 'creating_pr', 'pr_open', 'merging_local', 'cleaning', '', 'weird']
    const sessions = states.map((state, index) => sessionFixture({
      id: `m${index + 1}`,
      title: `合入 ${index + 1}`,
      status: '待验收',
      fd_merge_state: state,
      fd_pr_url: index === 0 ? 'https://github.com/acme/foundry/pull/7' : '',
      work_dir: '/tmp/work',
      base_commit: 'abc123',
      fd_work_branch: 'fd/m',
    }))
    const store = makeStore({ projects: [bound], sessions })
    const { calls } = installHub({ store })
    const wrapper = await mountApp()

    await clickTest(wrapper, '[data-test="rail-session-m1"]')
    expect(wrapper.get('[data-test="pr-link"]').attributes('href')).toBe('https://github.com/acme/foundry/pull/7')
    expect(wrapper.get('[data-test="merge-state"]').text()).toBe('正在推送分支')
    expect(wrapper.get('[data-test="merge-btn"]').attributes('disabled')).toBeDefined()
    expect(wrapper.find('[data-test="sync-branch"]').exists()).toBe(true)

    const labels = ['正在创建 PR/MR', 'PR/MR 已建，等待合并', '正在本地合并', '正在清理工作目录']
    for (let i = 0; i < labels.length; i++) {
      await clickTest(wrapper, `[data-test="rail-session-m${i + 2}"]`)
      expect(wrapper.get('[data-test="merge-state"]').text()).toBe(labels[i])
      expect(wrapper.get('[data-test="merge-btn"]').attributes('disabled')).toBeDefined()
    }

    await clickTest(wrapper, '[data-test="rail-session-m6"]')
    expect(wrapper.find('[data-test="merge-state"]').exists()).toBe(false)
    const select = wrapper.get('[data-test="merge-strategy-select"]')
    expect(select.attributes('disabled')).toBeUndefined()
    await select.setValue('local_merge')
    await clickTest(wrapper, '[data-test="merge-btn"]')
    const mergeCall = calls.find((c) => c.method === 'POST' && c.url === '/api/sessions/m6/merge')
    expect(mergeCall?.body).toEqual({ strategy: 'local_merge' })
    expect(wrapper.get('[data-test="toast"]').text()).toContain('已提交合入任务')

    await clickTest(wrapper, '[data-test="rail-session-m7"]')
    expect(wrapper.get('[data-test="merge-state"]').text()).toBe('')
    expect(wrapper.get('[data-test="merge-btn"]').attributes('disabled')).toBeDefined()
    wrapper.unmount()
  })

  it('syncs the base branch and confirms worktree cleanup with both force flags', async () => {
    const base = makeStore()
    const bound = { ...base.projects[0], git_platform_id: 'g1', git_repo: 'acme/foundry' }
    const store = makeStore({
      projects: [bound],
      sessions: [sessionFixture({ status: '待验收', work_dir: '/tmp/wd', base_commit: 'abc', fd_work_branch: 'fd/s1' })],
    })
    const { calls } = installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')

    await clickTest(wrapper, '[data-test="sync-branch"]')
    expect(calls.some((c) => c.method === 'POST' && c.url === '/api/sessions/s1/sync-branch')).toBe(true)
    expect(wrapper.get('[data-test="toast"]').text()).toContain('已下发同步主分支任务')

    await clickTest(wrapper, '[data-test="cleanup-btn"]')
    expect(wrapper.find('[data-test="cleanup-dialog"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="cleanup-cancel"]')
    expect(wrapper.find('[data-test="cleanup-dialog"]').exists()).toBe(false)

    await clickTest(wrapper, '[data-test="cleanup-btn"]')
    await clickTest(wrapper, '[data-test="cleanup-clean-btn"]')
    expect(calls.filter((c) => c.url === '/api/sessions/s1/cleanup-worktree').at(-1)?.body).toEqual({ confirm_force: false })
    expect(wrapper.get('[data-test="toast"]').text()).toContain('已下发工作目录清理任务')

    await clickTest(wrapper, '[data-test="cleanup-btn"]')
    await clickTest(wrapper, '[data-test="cleanup-force-btn"]')
    expect(calls.filter((c) => c.url === '/api/sessions/s1/cleanup-worktree').at(-1)?.body).toEqual({ confirm_force: true })
    wrapper.unmount()
  })

  it('shows the offline bar and disables sending when the pinned node is offline', async () => {
    const store = makeStore({ sessions: [sessionFixture({ status: '待验收' })] })
    store.nodes[0].status = '离线'
    installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    expect(wrapper.get('[data-test="node-offline-bar"]').text()).toContain('devbox')
    expect(wrapper.get('[data-test="send-draft"]').attributes('disabled')).toBeDefined()
    wrapper.unmount()
  })

  it('hands off to a new session on another node and opens the transfer target', async () => {
    const base = makeStore()
    const bound = { ...base.projects[0], git_platform_id: 'g1', git_repo: 'acme/foundry' }
    const labProject = { ...base.projects[0], id: 'p2', name: 'Lab', environments: ['lab'], git_platform_id: '', git_repo: '' }
    const store = makeStore({
      projects: [bound, labProject],
      sessions: [sessionFixture({ status: '待验收' })],
      events: { s1: [] },
    })
    const { calls } = installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')

    await clickTest(wrapper, '[data-test="handoff-btn"]')
    expect(wrapper.find('[data-test="handoff-dialog"]').exists()).toBe(true)
    expect(wrapper.get('[data-test="handoff-env-select"]').findAll('option').map((o) => o.text())).toEqual(['work'])
    await clickTest(wrapper, '[data-test="handoff-cancel"]')
    expect(wrapper.find('[data-test="handoff-dialog"]').exists()).toBe(false)

    await clickTest(wrapper, '[data-test="handoff-btn"]')
    await wrapper.get('[data-test="handoff-project-select"]').setValue('')
    await flushPromises()
    expect(wrapper.get('[data-test="handoff-env-select"]').findAll('option').map((o) => o.text())).toEqual(['work', 'lab'])
    await wrapper.get('[data-test="handoff-env-select"]').setValue('lab')
    await flushPromises()
    expect(wrapper.find('[data-test="handoff-no-node"]').exists()).toBe(true)
    await wrapper.get('[data-test="handoff-env-select"]').setValue('work')
    await flushPromises()
    await wrapper.get('[data-test="handoff-node-select"]').setValue('devbox')
    await flushPromises()

    await wrapper.get('[data-test="handoff-project-select"]').setValue('p2')
    await flushPromises()
    expect(wrapper.get('[data-test="handoff-env-select"]').findAll('option').map((o) => o.text())).toEqual(['lab'])
    expect(wrapper.find('[data-test="handoff-no-node"]').exists()).toBe(true)
    expect(wrapper.get('[data-test="handoff-submit"]').attributes('disabled')).toBeDefined()

    await wrapper.get('[data-test="handoff-project-select"]').setValue('p1')
    await flushPromises()
    await wrapper.get('[data-test="handoff-message"]').setValue('请继续处理')
    await clickTest(wrapper, '[data-test="handoff-submit"]')
    const handoffCall = calls.find((c) => c.method === 'POST' && c.url === '/api/sessions/s1/handoff')
    expect(handoffCall?.body).toEqual({ project_id: 'p1', environment: 'work', node: 'devbox', message: '请继续处理' })
    expect(wrapper.get('.conv-head .meta').text()).toContain('h2')
    expect(wrapper.get('[data-test="toast"]').text()).toContain('已创建交接会话')

    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    expect(wrapper.get('[data-test="transfer-chip"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="transfer-chip"]')
    expect(wrapper.get('.conv-head .meta').text()).toContain('h2')
    wrapper.unmount()
  })

})

describe('session model and agent switching', () => {
  beforeEach(() => vi.restoreAllMocks())
  afterEach(() => {
    resetDom()
    vi.unstubAllGlobals()
  })

  const nodes = [
    { name: 'devbox', fingerprint: 'fp-devbox', environment: 'work', status: '在线', last_seen: 1_700_000_000, agents: [{ id: 'opencode', name: 'opencode', status: '能用' }, { id: 'amp', name: 'amp', status: '能用' }, { id: 'missing-agent', name: 'missing-agent', status: '没找到' }], tags: ['linux'], current: '' },
    { name: 'mac-mini', fingerprint: 'fp-mac', environment: 'lab', status: '离线', last_seen: 1_699_000_000, agents: [{ id: 'goose', name: 'goose', status: '起不来' }], tags: ['gpu'], current: '' },
  ]

  it('switches model from the conversation header', async () => {
    const store = makeStore({
      nodes,
      providers: [
        { name: 'Anthropic', endpoint: 'https://api.anthropic.com', default_model: 'claude-sonnet-4.5', models: ['claude-sonnet-4.5', 'claude-opus-4'], credential_hint: 'sk-…', has_credential: true },
        { name: 'OpenAI', endpoint: 'https://api.openai.com', default_model: 'gpt-4', models: ['gpt-4'], credential_hint: '', has_credential: false },
      ],
      sessions: [sessionFixture({ status: '待验收', model_provider: 'Anthropic', model: 'claude-sonnet-4.5' })],
    })
    const { calls } = installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    expect(wrapper.get('[data-test="switch-model-btn"]').attributes('disabled')).toBeUndefined()
    await clickTest(wrapper, '[data-test="switch-model-btn"]')
    expect(wrapper.find('[data-test="switch-model-dialog"]').exists()).toBe(true)
    expect((wrapper.get('[data-test="switch-model-provider"]').element as HTMLSelectElement).value).toBe('Anthropic')
    await clickTest(wrapper, '[data-test="switch-model-cancel"]')
    expect(wrapper.find('[data-test="switch-model-dialog"]').exists()).toBe(false)
    await clickTest(wrapper, '[data-test="switch-model-btn"]')
    await wrapper.get('[data-test="switch-model-provider"]').setValue('OpenAI')
    await flushPromises()
    expect(wrapper.get('[data-test="switch-model-select"]').findAll('option').map((option) => option.text())).toEqual(['gpt-4'])
    await wrapper.get('[data-test="switch-model-provider"]').setValue('Anthropic')
    await flushPromises()
    const modelSelect = wrapper.get('[data-test="switch-model-select"]')
    expect(modelSelect.findAll('option').map((option) => option.text())).toContain('claude-opus-4')
    await modelSelect.setValue('claude-opus-4')
    await clickTest(wrapper, '[data-test="switch-model-submit"]')
    await flushPromises()
    const call = calls.find((item) => item.method === 'POST' && item.url === '/api/sessions/s1/switch-model')
    expect(call?.body).toEqual({ model: 'claude-opus-4', provider: 'Anthropic' })
    expect(wrapper.get('[data-test="toast"]').text()).toContain('已下发切换模型任务')
    expect(wrapper.get('.conv-head .meta').text()).toContain('claude-opus-4')
    expect(wrapper.get('[data-test="conv-switch-chip"]').text()).toContain('切换模型中')
    expect(wrapper.get('[data-test="switch-model-btn"]').attributes('disabled')).toBeDefined()
    expect(wrapper.get('[data-test="send-draft"]').attributes('disabled')).toBeDefined()
    expect(wrapper.get('[data-test="complete-session"]').attributes('disabled')).toBeDefined()
    wrapper.unmount()
  })

  it('offers a custom model input when the provider lists no models', async () => {
    const store = makeStore({
      nodes,
      providers: [{ name: 'Local', endpoint: 'http://localhost', default_model: '', models: [], credential_hint: '', has_credential: false }],
      sessions: [sessionFixture({ status: '待验收', model_provider: '', model: 'custom-model' })],
    })
    const { calls } = installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    await clickTest(wrapper, '[data-test="switch-model-btn"]')
    expect(wrapper.find('[data-test="switch-model-input"]').exists()).toBe(true)
    await wrapper.get('[data-test="switch-model-input"]').setValue('next-model')
    await clickTest(wrapper, '[data-test="switch-model-submit"]')
    await flushPromises()
    const call = calls.find((item) => item.method === 'POST' && item.url === '/api/sessions/s1/switch-model')
    expect(call?.body).toEqual({ model: 'next-model', provider: 'Local' })
    wrapper.unmount()
  })

  it('switches agent on the same node with an optional note', async () => {
    const store = makeStore({
      nodes,
      sessions: [sessionFixture({ status: '待验收', agent: 'opencode' })],
    })
    const { calls } = installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    await clickTest(wrapper, '[data-test="switch-agent-btn"]')
    expect(wrapper.find('[data-test="switch-agent-dialog"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="switch-agent-cancel"]')
    expect(wrapper.find('[data-test="switch-agent-dialog"]').exists()).toBe(false)
    await clickTest(wrapper, '[data-test="switch-agent-btn"]')
    expect(wrapper.get('[data-test="switch-agent-select"]').findAll('option').map((option) => option.text())).toEqual(['opencode', 'amp'])
    await wrapper.get('[data-test="switch-agent-select"]').setValue('amp')
    await wrapper.get('[data-test="switch-agent-message"]').setValue('请继续收尾')
    await clickTest(wrapper, '[data-test="switch-agent-submit"]')
    await flushPromises()
    const call = calls.find((item) => item.method === 'POST' && item.url === '/api/sessions/s1/switch-agent')
    expect(call?.body).toEqual({ agent: 'amp', message: '请继续收尾' })
    expect(wrapper.get('[data-test="toast"]').text()).toContain('已下发切换 agent 任务')
    expect(wrapper.get('[data-test="conv-switch-chip"]').text()).toContain('切换 agent中')
    expect(wrapper.get('[data-test="switch-agent-btn"]').attributes('disabled')).toBeDefined()
    wrapper.unmount()
  })

  it('disables switching while running or when the node is offline', async () => {
    const running = makeStore({
      nodes,
      sessions: [sessionFixture({ status: '在跑' })],
    })
    installHub({ store: running })
    const runningWrapper = await mountApp()
    await clickTest(runningWrapper, '[data-test="rail-session-s1"]')
    expect(runningWrapper.get('[data-test="switch-model-btn"]').attributes('disabled')).toBeDefined()
    expect(runningWrapper.get('[data-test="switch-agent-btn"]').attributes('disabled')).toBeDefined()
    runningWrapper.unmount()
    const offline = makeStore({
      nodes,
      sessions: [sessionFixture({ status: '待验收', node: 'mac-mini' })],
    })
    installHub({ store: offline })
    const offlineWrapper = await mountApp()
    await clickTest(offlineWrapper, '[data-test="rail-session-s1"]')
    expect(offlineWrapper.get('[data-test="switch-model-btn"]').attributes('disabled')).toBeDefined()
    expect(offlineWrapper.get('[data-test="switch-agent-btn"]').attributes('disabled')).toBeDefined()
    offlineWrapper.unmount()
  })

  it('reports switch failures without changing the session', async () => {
    const store = makeStore({
      nodes,
      sessions: [sessionFixture({ status: '待验收' })],
    })
    installHub({
      store,
      intercept: (url, method) => {
        if (url.pathname === '/api/sessions/s1/switch-model' && method === 'POST') return new Response(JSON.stringify({ error: '会话正在运行，不能切换模型' }), { status: 400, headers: { 'content-type': 'application/json' } })
        return undefined
      },
    })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    await clickTest(wrapper, '[data-test="switch-model-btn"]')
    await clickTest(wrapper, '[data-test="switch-model-submit"]')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('操作失败')
    expect(wrapper.find('[data-test="conv-switch-chip"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('lists user inputs in the outline and scrolls to the selected event', async () => {
    const store = makeStore({
      sessions: [sessionFixture({ status: '在跑' })],
      events: {
        s1: [
          ev(1, 'user', '查一下慢查询'),
          ev(2, 'tool', 'SELECT 1', { tool_name: 'sql.query', tool_detail: 'completed' }),
          ev(3, 'agent', '写好迁移脚本'),
          ev(4, 'user', '再看下索引'),
        ],
      },
    })
    installHub({ store })
    const scrollIntoView = vi.fn()
    const original = HTMLElement.prototype.scrollIntoView
    HTMLElement.prototype.scrollIntoView = scrollIntoView
    try {
      const wrapper = await mountApp()
      await clickTest(wrapper, '[data-test="rail-session-s1"]')
      const items = wrapper.findAll('[data-test="conv-outline-item"]')
      expect(items.map((item) => item.text())).toEqual(['查一下慢查询', '再看下索引'])
      await items[1].trigger('click')
      expect(scrollIntoView).toHaveBeenCalledTimes(1)
      const target = scrollIntoView.mock.instances[0] as HTMLElement
      expect(target.dataset.eventId).toBe('4')
      wrapper.unmount()
    } finally {
      HTMLElement.prototype.scrollIntoView = original
    }
  })

  it('shows an empty outline hint when the conversation has no user input yet', async () => {
    const store = makeStore({
      sessions: [sessionFixture({ status: '在跑' })],
      events: { s1: [ev(1, 'agent', '正在准备')] },
    })
    installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    expect(wrapper.findAll('[data-test="conv-outline-item"]')).toHaveLength(0)
    expect(wrapper.get('[data-test="conv-outline-empty"]').text()).toContain('还没有已输入内容')
    wrapper.unmount()
  })

  it('hides the outline when the workspace is split into multiple panes', async () => {
    const store = makeStore({
      sessions: [sessionFixture({ status: '在跑' })],
      events: { s1: [ev(1, 'user', '查一下慢查询')] },
    })
    installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-s1"]')
    expect(wrapper.find('[data-test="conv-outline"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="new-pane"]')
    expect(wrapper.find('[data-test="conv-outline"]').exists()).toBe(false)
    wrapper.unmount()
  })

})
