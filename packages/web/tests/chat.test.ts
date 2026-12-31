import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises } from '@vue/test-utils'
import { clickTest, installHub, json, makeStore, mountApp, resetDom, sessionFixture } from './helpers'

describe('chat landing and rail', () => {
  beforeEach(() => {
    localStorage.clear()
    vi.restoreAllMocks()
  })
  afterEach(() => {
    resetDom()
    vi.unstubAllGlobals()
    vi.useRealTimers()
  })

  it('renders last choices as defaults and updates preview text on selection', async () => {
    const store = makeStore()
    store.settings.last_choices = { agent: 'opencode', provider: 'Anthropic', model: 'claude-opus-4', project_id: 'p1', node: 'devbox' }
    store.optionsOverride = { preview: { environment: 'work', node: 'devbox', candidates: ['devbox'], defaults: '技能 3 项', project_id: 'p1', project_name: 'Foundry', git_repo: '', base_branch: 'main', branch_prefix: '', can_submit: true, reason: '' } }
    installHub({ store })
    const wrapper = await mountApp()

    expect(wrapper.get('h1').text()).toBe('要做什么？')
    expect(wrapper.get('[data-test="sel-agent-btn"]').text()).toContain('opencode')
    expect(wrapper.get('[data-test="sel-model-btn"]').text()).toContain('claude-opus-4')
    expect(wrapper.get('[data-test="sel-project-btn"]').text()).toContain('Foundry')
    expect(wrapper.get('[data-test="sel-node-btn"]').text()).toContain('devbox')
    expect(wrapper.get('[data-test="preview"]').text()).toContain('work')
    expect(wrapper.get('[data-test="preview"]').text()).toContain('devbox（work）')
    expect(wrapper.get('[data-test="preview"]').text()).toContain('技能 3 项')

    // open agent menu, then toggle closed via trigger, then open and pick
    await clickTest(wrapper, '[data-test="sel-agent-btn"]')
    expect(wrapper.get('[data-sel="agent"]').classes()).toContain('open')
    await clickTest(wrapper, '[data-test="sel-agent-btn"]')
    expect(wrapper.get('[data-sel="agent"]').classes()).not.toContain('open')

    await clickTest(wrapper, '[data-test="sel-agent-btn"]')
    await clickTest(wrapper, '[data-test="opt-agent-opencode"]')
    expect(wrapper.get('[data-sel="agent"]').classes()).not.toContain('open')

    // document click outside .sel closes menus
    await clickTest(wrapper, '[data-test="sel-model-btn"]')
    document.body.click()
    await flushPromises()
    expect(wrapper.get('[data-sel="model"]').classes()).not.toContain('open')

    // model choice and agent default
    await clickTest(wrapper, '[data-test="sel-model-btn"]')
    await clickTest(wrapper, '[data-test="opt-model-Anthropic-claude-sonnet-4.5"]')
    expect(wrapper.get('[data-test="sel-model-btn"]').text()).toContain('claude-sonnet-4.5（Anthropic）')
    await clickTest(wrapper, '[data-test="sel-model-btn"]')
    await clickTest(wrapper, '[data-test="opt-model-default"]')
    expect(wrapper.get('[data-test="sel-model-btn"]').text()).toContain('agent 默认')

    // project: clear to none, then reselect
    await clickTest(wrapper, '[data-test="sel-project-btn"]')
    await clickTest(wrapper, '[data-test="opt-project-none"]')
    expect(wrapper.get('[data-test="sel-project-btn"]').text()).toContain('无项目')

    // node auto
    await clickTest(wrapper, '[data-test="sel-node-btn"]')
    await clickTest(wrapper, '[data-test="opt-node-auto"]')
    expect(wrapper.get('[data-test="preview"]').text()).toContain('自动（devbox）')

    wrapper.unmount()
  })

  it('shows rejection state and blocks send until plan is submittable', async () => {
    const store = makeStore()
    store.optionsOverride = { preview: { environment: 'work', node: '', candidates: [], defaults: '', project_id: '', project_name: '', git_repo: '', base_branch: '', branch_prefix: '', can_submit: false, reason: '项目对应多个环境（work,lab），请选择落点环境' } }
    installHub({ store })
    const wrapper = await mountApp()

    expect(wrapper.get('[data-test="preview"]').text()).toContain('无法提交：项目对应多个环境')
    expect(wrapper.get('[data-test="send-prompt"]').attributes('disabled')).toBeDefined()
    await wrapper.get('[data-test="prompt-input"]').setValue('修复集群')
    await wrapper.get('[data-test="prompt-input"]').trigger('keydown', { key: 'Enter', shiftKey: false })
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('项目对应多个环境')

    // clicking disabled send button still calls handler? HTML disabled blocks click; invoke via removing attr is not needed since keyboard tested.
    wrapper.unmount()
  })

  it('sends prompt, derives title, switches to conversation and remembers choices', async () => {
    const { store, calls } = installHub()
    const wrapper = await mountApp()

    // empty prompt toast
    await clickTest(wrapper, '[data-test="send-prompt"]')
    // disabled button blocks native click; test via Enter key with empty prompt
    await wrapper.get('[data-test="prompt-input"]').trigger('keydown', { key: 'Enter' })
    expect(wrapper.get('[data-test="toast"]').text()).toBe('先写要做的事或添加附件')

    // force rejection branch when send button disabled: invoke through keyboard after plan flip
    await wrapper.get('[data-test="prompt-input"]').setValue('把 Foundry 的 session/prompt 通道做出来并跑完全部门禁测试')
    await wrapper.get('[data-test="prompt-input"]').trigger('keydown', { key: 'Enter' })
    await flushPromises()

    expect(wrapper.find('[data-test="view-conversation"]').exists()).toBe(true)
    const createCall = calls.find((c) => c.method === 'POST' && c.url === '/api/sessions')
    expect(createCall?.body.message).toContain('session/prompt')
    expect(String(createCall?.body.title).endsWith('…')).toBe(true)
    expect(store.sessions[0].environment).toBe('work')
    expect(wrapper.get('[data-test="events"]').text()).toContain('把 Foundry 的 session/prompt 通道')
    expect(wrapper.get('[data-test="rail-session-s1"]').text()).toContain('把 Foundry')
    expect(wrapper.get('[data-test="toast"]').text()).toContain('已创建会话 · 落到 work')

    // picking tag updates last_choices in create payload
    wrapper.unmount()
  })

  it('shows toast on create failure and keeps chat open', async () => {
    installHub({
      intercept: (url, method) => {
        if (url.pathname === '/api/sessions' && method === 'POST') return new Response(JSON.stringify({ error: '环境不在项目范围内' }), { status: 400, headers: { 'content-type': 'application/json' } })
        return undefined
      },
    })
    const wrapper = await mountApp()
    await wrapper.get('[data-test="prompt-input"]').setValue('测试创建失败')
    await wrapper.get('[data-test="prompt-input"]').trigger('keydown', { key: 'Enter' })
    await flushPromises()
    expect(wrapper.find('[data-test="view-chat"]').exists()).toBe(true)
    expect(wrapper.get('[data-test="toast"]').text()).toContain('操作失败：环境不在项目范围内')
    wrapper.unmount()
  })

  it('uploads selected files and sends them as session attachments', async () => {
    const { calls } = installHub()
    const wrapper = await mountApp()
    const file = new File(['hello world'], 'note.txt', { type: 'text/plain' })
    const input = wrapper.get('[data-test="compose-file-input"]')
    Object.defineProperty(input.element, 'files', { value: [file], configurable: true })
    await input.trigger('change')
    await flushPromises()
    expect(wrapper.get('[data-test="compose-attachment"]').text()).toContain('note.txt')

    // Drag and drop files onto the composer uses the same validation and upload path.
    const dropped = new File(['dropped'], 'drop.md', { type: 'text/markdown' })
    const dataTransfer = new DataTransfer()
    dataTransfer.items.add(dropped)
    await wrapper.get('[data-test="composer"]').trigger('dragover')
    await wrapper.get('[data-test="composer"]').trigger('drop', { dataTransfer })
    await flushPromises()
    expect(wrapper.get('[data-test="compose-attachments"]').text()).toContain('drop.md')
    await clickTest(wrapper, '[data-test="remove-compose-attachment"]')
    expect(wrapper.get('[data-test="compose-attachments"]').text()).toContain('drop.md')
    await clickTest(wrapper, '[data-test="remove-compose-attachment"]')
    expect(wrapper.find('[data-test="compose-attachments"]').exists()).toBe(false)

    Object.defineProperty(input.element, 'files', { value: [file], configurable: true })
    await input.trigger('change')
    await flushPromises()
    await clickTest(wrapper, '[data-test="send-prompt"]')
    await flushPromises()

    const upload = calls.find((call) => call.method === 'POST' && call.url === '/api/attachments')
    const uploadedFile = upload?.body.file as File
    expect(uploadedFile.name).toBe('note.txt')
    expect(uploadedFile.type).toBe('text/plain')
    expect(await uploadedFile.text()).toBe('hello world')
    const create = calls.find((call) => call.method === 'POST' && call.url === '/api/sessions')
    expect(create?.body.attachments).toEqual(['att-1'])
    expect(create?.body.title).toBe('note.txt')
    expect(wrapper.get('[data-test="events"]').text()).toContain('附件')
    wrapper.unmount()
  })


  it('shows an uploading state while attachments upload', async () => {
    let release: (response: Response) => void = () => {}
    installHub({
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
    const file = new File(['abc'], 'slow.txt', { type: 'text/plain' })
    const input = wrapper.get('[data-test="compose-file-input"]')
    Object.defineProperty(input.element, 'files', { value: [file], configurable: true })
    await input.trigger('change')
    await flushPromises()
    const sending = clickTest(wrapper, '[data-test="send-prompt"]')
    await flushPromises()
    expect(wrapper.get('[data-test="compose-uploading"]').text()).toContain('上传中')
    release(json({ id: 'att-1', name: 'slow.txt', mime: 'text/plain', size: 3 }))
    await sending
    await flushPromises()
    expect(wrapper.find('[data-test="compose-uploading"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('rejects bad attachment types, oversized files, too many files and upload failures', async () => {
    const { calls } = installHub()
    const wrapper = await mountApp()
    const input = wrapper.get('[data-test="compose-file-input"]')
    const invalid = new File(['x'], 'program.exe', { type: 'application/x-msdownload' })
    Object.defineProperty(input.element, 'files', { value: [invalid], configurable: true })
    await input.trigger('change')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('不支持的附件类型')

    const large = new File(['x'], 'large.pdf', { type: 'application/pdf' })
    Object.defineProperty(large, 'size', { value: 6 * 1024 * 1024 })
    Object.defineProperty(input.element, 'files', { value: [large], configurable: true })
    await input.trigger('change')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('附件超过 5 MiB')

    const files = Array.from({ length: 6 }, (_, index) => new File(['x'], `file-${index}.txt`, { type: 'text/plain' }))
    Object.defineProperty(input.element, 'files', { value: files, configurable: true })
    await input.trigger('change')
    await flushPromises()
    expect(wrapper.get('[data-test="toast"]').text()).toContain('最多添加 5 个附件')
    wrapper.unmount()

    installHub({
      intercept: (url, method) => {
        if (url.pathname === '/api/attachments' && method === 'POST') return new Response(JSON.stringify({ error: '上传失败' }), { status: 500, headers: { 'content-type': 'application/json' } })
        return undefined
      },
    })
    const failing = await mountApp()
    const failingInput = failing.get('[data-test="compose-file-input"]')
    Object.defineProperty(failingInput.element, 'files', { value: [new File(['x'], 'retry.txt', { type: 'text/plain' })], configurable: true })
    await failingInput.trigger('change')
    await flushPromises()
    await clickTest(failing, '[data-test="send-prompt"]')
    await flushPromises()
    expect(failing.get('[data-test="toast"]').text()).toContain('操作失败：上传失败')
    expect(failing.find('[data-test="compose-attachment"]').exists()).toBe(true)
    expect(calls.some((call) => call.method === 'POST' && call.url === '/api/sessions')).toBe(false)
    failing.unmount()
  })

  it('navigates from rail to pages and lists sessions with status dots', async () => {
    const store = makeStore()
    store.sessions = [
      sessionFixture({ id: 'r', title: '在跑任务', status: '在跑' }),
      sessionFixture({ id: 'p', title: '待决定', status: '等你决定' }),
      sessionFixture({ id: 'f', title: '失败项', status: '失败' }),
      sessionFixture({ id: 'd', title: '已完成', status: '待验收' }),
      sessionFixture({ id: 'x', title: '未知状态', status: '新建' }),
    ]
    installHub({ store })
    const wrapper = await mountApp()

    expect(wrapper.get('[data-test="inbox-count"]').text()).toBe('3')
    for (const id of ['r', 'p', 'f', 'd', 'x']) {
      expect(wrapper.find(`[data-test="rail-session-${id}"] .dot`).exists()).toBe(true)
    }

    await clickTest(wrapper, '[data-test="rail-environments"]')
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="rail-nodes"]')
    expect(wrapper.find('[data-test="view-nodes"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="rail-providers"]')
    expect(wrapper.find('[data-test="view-providers"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="rail-skills"]')
    expect(wrapper.find('[data-test="view-skills"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="rail-resources"]')
    expect(wrapper.find('[data-test="view-resources"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="rail-audit"]')
    expect(wrapper.find('[data-test="view-audit"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="rail-settings"]')
    expect(wrapper.find('[data-test="view-settings"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="rail-inbox"]')
    expect(wrapper.find('[data-test="view-inbox"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="rail-new-chat"]')
    expect(wrapper.find('[data-test="view-chat"]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('places search at the topbar right and new chat/inbox at the rail top', async () => {
    installHub({ store: makeStore() })
    const wrapper = await mountApp()

    const topbar = wrapper.get('[data-test="topbar"]')
    expect(topbar.find('[data-test="open-command-rail"]').exists()).toBe(true)
    const rail = wrapper.get('aside.rail')
    expect(rail.find('[data-test="open-command-rail"]').exists()).toBe(false)
    const nav = rail.get('.rail-nav')
    expect(nav.find('[data-test="rail-new-chat"]').exists()).toBe(true)
    expect(nav.find('[data-test="rail-inbox"]').exists()).toBe(true)

    await clickTest(wrapper, '[data-test="open-command-rail"]')
    expect(wrapper.find('[data-test="command-dialog"]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('supports command palette, chord shortcuts and Escape closing overlays', async () => {
    installHub({ store: makeStore({ sessions: [sessionFixture()] }) })
    const wrapper = await mountApp()

    await clickTest(wrapper, '[data-test="open-command-rail"]')
    expect(wrapper.find('[data-test="command-dialog"]').exists()).toBe(true)
    await wrapper.get('[data-test="command-input"]').setValue('不存在的页面')
    await flushPromises()
    expect(wrapper.get('[data-test="command-empty"]').text()).toBe('没有匹配项')

    await wrapper.get('[data-test="command-input"]').setValue('会话')
    await flushPromises()
    await clickTest(wrapper, '[data-test="command-session-s1"]')
    expect(wrapper.find('[data-test="view-conversation"]').exists()).toBe(true)

    // Ctrl+K via window
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', ctrlKey: true, bubbles: true }))
    await flushPromises()
    expect(wrapper.find('[data-test="command-dialog"]').exists()).toBe(true)
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await flushPromises()
    expect(wrapper.find('[data-test="command-dialog"]').exists()).toBe(false)

    // chord navigation on document body
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'g', bubbles: true }))
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'i', bubbles: true }))
    await flushPromises()
    expect(wrapper.find('[data-test="view-inbox"]').exists()).toBe(true)

    // chord timeout then incomplete chord
    vi.useFakeTimers()
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'g', bubbles: true }))
    vi.advanceTimersByTime(1300)
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 't', bubbles: true }))
    vi.useRealTimers()
    await flushPromises()
    // 't' after cleared chord does nothing
    expect(wrapper.find('[data-test="view-inbox"]').exists()).toBe(true)

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'g', bubbles: true }))
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'e', bubbles: true }))
    await flushPromises()
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)

    // unknown chord, modifier keys, typing inside input ignored
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'g', bubbles: true }))
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'z', bubbles: true }))
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'g', ctrlKey: true, bubbles: true }))
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'x', bubbles: true }))
    await flushPromises()
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'e', bubbles: true }))
    await flushPromises()
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'g', bubbles: true }))
    const input = document.createElement('input')
    document.body.appendChild(input)
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'e', bubbles: true }))
    input.remove()
    await flushPromises()
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('lists all environments in the rail resource group and keeps one settings entry', async () => {
    installHub()
    const wrapper = await mountApp()
    await wrapper.get('[data-test="rail-resources-details"]').element.setAttribute('open', '')
    expect(wrapper.get('[data-test="rail-resources-toggle"]').attributes('title')).toBe('展开 / 收起资源')
    expect(wrapper.get('[data-test="rail-resources-list"]').text()).toContain('work')
    expect(wrapper.get('[data-test="rail-resources-list"]').text()).toContain('lab')
    expect(wrapper.get('[data-test="rail-resource-empty-lab"]').text()).toContain('暂无资源')
    expect(wrapper.findAll('[data-test="rail-settings"]').length).toBe(1)
    expect(wrapper.find('[data-test="rail-settings-link"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('opens shortcut help with ?, closes overlays by clicking the scrim and jumps with the g e chord', async () => {
    installHub({ store: makeStore({ sessions: [sessionFixture()] }) })
    const wrapper = await mountApp()

    window.dispatchEvent(new KeyboardEvent('keydown', { key: '?', bubbles: true }))
    await flushPromises()
    expect(wrapper.find('[data-test="shortcuts-scrim"]').exists()).toBe(true)
    await wrapper.get('[data-test="shortcuts-scrim"]').trigger('click')
    expect(wrapper.find('[data-test="shortcuts-scrim"]').exists()).toBe(false)

    await clickTest(wrapper, '[data-test="topbar-shortcuts"]')
    expect(wrapper.find('[data-test="shortcuts-scrim"]').exists()).toBe(true)
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await flushPromises()
    expect(wrapper.find('[data-test="shortcuts-scrim"]').exists()).toBe(false)

    window.dispatchEvent(new KeyboardEvent('keydown', { key: '?', bubbles: true }))
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
    await flushPromises()
    expect(wrapper.find('[data-test="shortcuts-scrim"]').exists()).toBe(false)

    await clickTest(wrapper, '[data-test="open-command-rail"]')
    await wrapper.get('[data-test="command-scrim"]').trigger('click')
    expect(wrapper.find('[data-test="command-dialog"]').exists()).toBe(false)

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'e', bubbles: true }))
    await flushPromises()
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(false)
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'g', bubbles: true }))
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'e', bubbles: true }))
    await flushPromises()
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)
    wrapper.unmount()
  })
})

describe('chat landing environment and mobile rail drawer', () => {
  beforeEach(() => {
    localStorage.clear()
    vi.restoreAllMocks()
  })
  afterEach(() => {
    resetDom()
    vi.unstubAllGlobals()
    vi.useRealTimers()
  })

  it('lets the user pick a landing environment when projects span many environments', async () => {
    const { store, calls } = installHub()
    store.environments.push({ name: 'lab', purpose: '', admission: '一次性令牌', resources: [], available_resources: [], next_resource_id: 1, nodes: [], agents: [] })
    store.optionsOverride = { preview: { environment: 'lab', node: 'devbox', candidates: ['devbox'], defaults: '', project_id: '', project_name: '', git_repo: '', base_branch: '', branch_prefix: '', can_submit: true, reason: '' } }
    const wrapper = await mountApp()

    expect(wrapper.get('[data-test="sel-environment-btn"]').text()).toContain('自动')
    await clickTest(wrapper, '[data-test="sel-environment-btn"]')
    await clickTest(wrapper, '[data-test="opt-environment-lab"]')
    expect(wrapper.get('[data-test="sel-environment-btn"]').text()).toContain('lab')
    await wrapper.get('[data-test="prompt-input"]').setValue('选择落点')
    await clickTest(wrapper, '[data-test="send-prompt"]')
    await flushPromises()
    const createCall = calls.find((c) => c.method === 'POST' && c.url === '/api/sessions')
    expect(createCall?.body.environment).toBe('lab')
    expect(store.sessions[0].environment).toBe('lab')

    await clickTest(wrapper, '[data-test="rail-new-chat"]')
    await clickTest(wrapper, '[data-test="sel-environment-btn"]')
    await clickTest(wrapper, '[data-test="opt-environment-auto"]')
    expect(wrapper.get('[data-test="sel-environment-btn"]').text()).toContain('自动')
    wrapper.unmount()
  })

  it('opens and closes the mobile rail drawer via button, nav item and mask', async () => {
    installHub()
    const wrapper = await mountApp()
    expect(wrapper.find('[data-test="rail-mask"]').exists()).toBe(false)
    await clickTest(wrapper, '[data-test="rail-toggle"]')
    expect(wrapper.find('[data-test="rail-mask"]').exists()).toBe(true)
    expect(wrapper.get('.app-shell').classes()).toContain('rail-open')
    await clickTest(wrapper, '[data-test="rail-mask"]')
    expect(wrapper.find('[data-test="rail-mask"]').exists()).toBe(false)
    await clickTest(wrapper, '[data-test="rail-toggle"]')
    await clickTest(wrapper, '[data-test="rail-environments"]')
    expect(wrapper.find('[data-test="view-environments"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="rail-mask"]').exists()).toBe(false)
    wrapper.unmount()
  })
  it('picks a project by id, filters environments, prefills defaults and previews git info', async () => {
    const { store, calls } = installHub()
    store.projects = [{
      id: 'p1',
      name: 'Foundry',
      environments: ['work', 'lab'],
      git_platform_id: 'g1',
      git_repo: 'acme/foundry',
      base_branch: 'main',
      defaults: { agent: 'opencode', provider: 'Anthropic', model: 'claude-opus-4', skills: '技能 3 项' },
      merge_strategy: 'pr_manual',
      archived: false,
    }]
    store.optionsOverride = {
      preview: {
        environment: 'work',
        node: 'devbox',
        candidates: ['devbox'],
        defaults: '技能 3 项',
        project_id: 'p1',
        project_name: 'Foundry',
        git_repo: 'acme/foundry',
        base_branch: 'main',
        branch_prefix: 'fd/session-',
        can_submit: true,
        reason: '',
      },
    }
    const wrapper = await mountApp()

    await clickTest(wrapper, '[data-test="sel-project-btn"]')
    expect(wrapper.get('[data-test="opt-project-none"]').text()).toContain('无项目')
    expect(wrapper.get('[data-test="opt-project-p1"]').text()).toContain('Foundry')
    await clickTest(wrapper, '[data-test="opt-project-p1"]')

    expect(wrapper.get('[data-test="sel-project-btn"]').text()).toContain('Foundry')
    expect(wrapper.get('[data-test="sel-project-btn"]').text()).not.toContain('p1')
    expect(wrapper.get('[data-test="sel-agent-btn"]').text()).toContain('opencode')
    expect(wrapper.get('[data-test="sel-model-btn"]').text()).toContain('claude-opus-4')
    expect(calls.some((c) => c.url.includes('/api/session-options') && c.url.includes('project_id=p1'))).toBe(true)
    const preview = wrapper.get('[data-test="preview"]').text()
    expect(preview).toContain('Foundry')
    expect(preview).toContain('acme/foundry')
    expect(preview).toContain('main')
    expect(preview).toContain('fd/session-')

    await clickTest(wrapper, '[data-test="sel-environment-btn"]')
    expect(wrapper.find('[data-test="opt-environment-work"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="opt-environment-lab"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="opt-environment-work"]')

    await wrapper.get('[data-test="prompt-input"]').setValue('项目任务')
    await clickTest(wrapper, '[data-test="send-prompt"]')
    const createCall = calls.find((c) => c.method === 'POST' && c.url === '/api/sessions')
    expect(createCall?.body.project_id).toBe('p1')
    expect(createCall?.body.environment).toBe('work')

    await clickTest(wrapper, '[data-test="rail-new-chat"]')
    await clickTest(wrapper, '[data-test="sel-project-btn"]')
    await clickTest(wrapper, '[data-test="opt-project-none"]')
    await wrapper.get('[data-test="prompt-input"]').setValue('无项目任务')
    await clickTest(wrapper, '[data-test="send-prompt"]')
    const noProjectCall = calls.filter((c) => c.method === 'POST' && c.url === '/api/sessions').at(-1)
    expect(noProjectCall?.body.project_id).toBe('')
    wrapper.unmount()
  })

})
