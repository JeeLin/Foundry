import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises } from '@vue/test-utils'
import { clickTest, installHub, json, makeStore, mountApp, resetDom, sessionFixture } from './helpers'

describe('object pages and inbox', () => {
  beforeEach(() => vi.restoreAllMocks())
  afterEach(() => {
    resetDom()
    vi.unstubAllGlobals()
  })

  it('groups inbox into pending, failed and done and opens sessions on card click', async () => {
    const store = makeStore({
      sessions: [
        sessionFixture({ id: 'p1', title: '待批', status: '等你决定', project_id: 'p1' }),
        sessionFixture({ id: 'p2', title: '待批2', status: '等你决定', project_id: '' }),
        sessionFixture({ id: 'f1', title: '失败单', status: '失败', project_id: 'p1' }),
        sessionFixture({ id: 'd1', title: '完成单', status: '待验收', project_id: '' }),
        sessionFixture({ id: 'run', title: '在跑单', status: '在跑' }),
      ],
    })
    installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-inbox"]')
    expect(wrapper.get('[data-test="view-inbox"]').text()).toContain('等你决定')
    expect(wrapper.findAll('[data-test="inbox-pending"]').length).toBe(2)
    expect(wrapper.findAll('[data-test="inbox-failed"]').length).toBe(1)
    expect(wrapper.findAll('[data-test="inbox-review"]').length).toBe(1)

    await wrapper.get('[data-test="inbox-project-filter"]').setValue('p1')
    expect(wrapper.findAll('[data-test="inbox-pending"]').length).toBe(1)
    expect(wrapper.findAll('[data-test="inbox-failed"]').length).toBe(1)
    expect(wrapper.findAll('[data-test="inbox-review"]').length).toBe(0)
    await wrapper.get('[data-test="inbox-project-filter"]').setValue('none')
    expect(wrapper.findAll('[data-test="inbox-pending"]').length).toBe(1)
    await wrapper.get('[data-test="inbox-project-filter"]').setValue('all')

    await wrapper.findAll('[data-test="inbox-pending"]')[0].trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-test="view-conversation"]').exists()).toBe(true)
    wrapper.unmount()

    // empty inbox hints
    installHub({ store: makeStore() })
    const empty = await mountApp()
    await clickTest(empty, '[data-test="rail-inbox"]')
    expect(empty.get('[data-test="view-inbox"]').text()).toContain('没有等你决定的会话')
    expect(empty.get('[data-test="view-inbox"]').text()).toContain('没有失败的会话')
    expect(empty.get('[data-test="view-inbox"]').text()).toContain('没有待验收的会话')
    await clickTest(empty, '[data-test="inbox-read-all"]')
    expect(empty.get('[data-test="toast"]').text()).toContain('全部通知已标为已读')
    empty.unmount()
  })

  it('filters sessions by project and shows project names', async () => {
    const store = makeStore({
      sessions: [
        sessionFixture({ id: 's1', title: '项目会话', status: '待验收', project_id: 'p1' }),
        sessionFixture({ id: 's2', title: '无项目会话', status: '待验收', project_id: '' }),
      ],
    })
    installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="open-command-rail"]')
    await clickTest(wrapper, '[data-test="command-page-sessions"]')
    expect(wrapper.findAll('[data-test="session-row-s1"]').length).toBe(1)
    expect(wrapper.findAll('[data-test="session-row-s2"]').length).toBe(1)
    await wrapper.get('[data-test="sessions-project-filter"]').setValue('p1')
    expect(wrapper.findAll('[data-test="session-row-s1"]').length).toBe(1)
    expect(wrapper.findAll('[data-test="session-row-s2"]').length).toBe(0)
    await wrapper.get('[data-test="sessions-project-filter"]').setValue('none')
    expect(wrapper.findAll('[data-test="session-row-s1"]').length).toBe(0)
    expect(wrapper.findAll('[data-test="session-row-s2"]').length).toBe(1)
    wrapper.unmount()
  })

  it('manages providers with write-only credentials', async () => {
    const { store } = installHub()
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-providers"]')
    expect(wrapper.get('[data-test="provider-credential"]').text()).toContain('已保存')
    expect(wrapper.get('[data-test="view-providers"]').html()).not.toContain('super-secret')

    await clickTest(wrapper, '[data-test="provider-new"]')
    await wrapper.get('[data-test="provider-name-input"]').setValue('Ollama')
    await wrapper.get('[data-test="provider-endpoint-input"]').setValue('http://devbox:11434')
    await wrapper.get('[data-test="provider-default-input"]').setValue('qwen3')
    await wrapper.get('[data-test="provider-models-input"]').setValue('qwen3, llama3')
    await wrapper.get('[data-test="provider-credential-input"]').setValue('super-secret')
    await clickTest(wrapper, '[data-test="provider-save"]')
    const row = store.providers.find((p) => p.name === 'Ollama')
    expect(row?.models).toEqual(['qwen3', 'llama3'])
    await clickTest(wrapper, '[data-test="rail-new-chat"]')
    expect(wrapper.find('[data-test="opt-model-Ollama-qwen3"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="rail-providers"]')

    await clickTest(wrapper, '[data-test="provider-edit-Ollama"]')
    await wrapper.get('[data-test="provider-credential-input"]').setValue('new-secret')
    await clickTest(wrapper, '[data-test="provider-save"]')
    expect(store.providers.find((p) => p.name === 'Ollama')?.has_credential).toBe(true)

    // edit existing without credential keeps stored credential flag
    await clickTest(wrapper, '[data-test="provider-new"]')
    await clickTest(wrapper, '[data-test="provider-edit-Anthropic"]')
    await clickTest(wrapper, '[data-test="provider-save"]')

    await clickTest(wrapper, '[data-test="provider-del-Ollama"]')
    expect(store.providers.map((p) => p.name)).not.toContain('Ollama')
    wrapper.unmount()
  })

  it('manages skills, preferences, settings and theme toggle', async () => {
    const { store } = installHub()
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-skills"]')
    await clickTest(wrapper, '[data-test="skill-new"]')
    await wrapper.get('[data-test="skill-name-input"]').setValue('sql-review')
    await wrapper.get('[data-test="skill-body-input"]').setValue('只读评审')
    await clickTest(wrapper, '[data-test="skill-save"]')
    expect(store.skills.map((s) => s.name)).toContain('sql-review')
    await clickTest(wrapper, '[data-test="skill-edit-sql-review"]')
    await clickTest(wrapper, '[data-test="skill-save"]')
    await clickTest(wrapper, '[data-test="skill-new"]')
    await clickTest(wrapper, '[data-test="skill-del-sql-review"]')
    expect(store.skills.map((s) => s.name)).not.toContain('sql-review')

    await clickTest(wrapper, '[data-test="rail-settings"]')
    // default environment select
    await wrapper.get('[data-test="default-env-select"]').setValue('lab')
    expect(store.settings.default_environment).toBe('lab')

    // add pref (disabled when blank -> test after typing)
    await clickTest(wrapper, '[data-test="pref-new"]')
    await wrapper.get('[data-test="pref-tag-input"]').setValue('提交')
    await wrapper.get('[data-test="pref-text-input"]').setValue('英文 ASCII')
    await clickTest(wrapper, '[data-test="pref-add"]')
    expect(store.preferences.length).toBe(2)

    await clickTest(wrapper, '[data-test="pref-edit-1"]')
    const saveBtn = wrapper.get('[data-test="pref-save-1"]')
    await saveBtn.trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-test="pref-save-1"]').exists()).toBe(false)
    await clickTest(wrapper, '[data-test="pref-del-2"]')
    expect(store.preferences.length).toBe(1)

    // theme toggle dark->light->dark
    expect(document.documentElement.dataset.theme).toBe('dark')
    await clickTest(wrapper, '[data-test="theme-toggle"]')
    expect(document.documentElement.dataset.theme).toBe('light')
    await clickTest(wrapper, '[data-test="theme-toggle"]')
    expect(document.documentElement.dataset.theme).toBe('dark')

    // settings shortcut
    await wrapper.get('[data-test="settings-renew"]').trigger('click')
    await flushPromises()
    expect(wrapper.get('[data-test="renew-dialog"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="renew-cancel"]')
    expect(wrapper.find('[data-test="renew-dialog"]').exists()).toBe(false)

    await clickTest(wrapper, '[data-test="settings-logout"]')
    expect(wrapper.find('[data-scene="login"]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('renders empty preference rules and empty settings gracefully', async () => {
    installHub({ store: makeStore({ preferences: [], approvalRules: [], providers: [], skills: [] }) })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-settings"]')
    await clickTest(wrapper, '[data-test="rail-providers"]')
    expect(wrapper.get('[data-test="view-providers"]').text()).toContain('暂无模型提供商')
    await clickTest(wrapper, '[data-test="rail-skills"]')
    expect(wrapper.get('[data-test="view-skills"]').text()).toContain('暂无技能')
    wrapper.unmount()
  })

  it('manages nodes list, bin and scan; env page hosts tokens, rules and resources', async () => {
    const { store } = installHub()
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-nodes"]')
    expect(wrapper.findAll('[data-test="node-row"]').length).toBe(2)
    expect(wrapper.get('[data-test="view-nodes"]').text()).toContain('devbox')
    expect(wrapper.get('[data-test="view-nodes"]').text()).toContain('opencode')
    expect(wrapper.get('[data-test="node-ready-agents"]').text()).toContain('opencode')
    expect(wrapper.get('[data-test="node-ready-agents"]').text()).not.toContain('missing-agent')
    expect(wrapper.findAll('[data-test="node-unavailable-summary"]')[0].text()).toContain('1 个 agent 没找到可执行文件')
    expect(wrapper.findAll('[data-test="node-unavailable-summary"]')[1].text()).toContain('1 个 agent 起不来')
    expect(wrapper.get('[data-test="view-nodes"]').text()).toContain('fdnode --hub')
    expect(wrapper.findAll('[data-test="node-row"]').at(0)?.text()).toContain('work')
    expect(wrapper.findAll('[data-test="node-machine"]').at(0)?.text()).toBe('devbox · linux/x86_64 · fdnode 0.1.15')
    expect(wrapper.findAll('[data-test="node-machine"]').at(1)?.text()).toBe('mac-mini · macos/aarch64 · fdnode 0.1.14')

    await clickTest(wrapper, '[data-test="bin-new"]')
    await wrapper.get('[data-test="bin-input"]').setValue('/usr/local/bin/my-agent')
    await clickTest(wrapper, '[data-test="bin-add"]')
    expect(wrapper.get('[data-test="toast"]').text()).toContain('已添加手填 bin')

    await clickTest(wrapper, '[data-test="nodes-scan"]')
    expect(wrapper.get('[data-test="toast"]').text()).toContain('已通知节点重新扫描')

    expect(wrapper.findAll('[data-test="registry-row"]').length).toBe(1)
    await clickTest(wrapper, '[data-test="registry-refresh"]')
    expect(wrapper.get('[data-test="toast"]').text()).toContain('Registry 已更新：1 个 Agent')

    await clickTest(wrapper, '[data-test="rail-environments"]')
    expect(wrapper.findAll('[data-test="env-node-row"]').length).toBe(1)
    expect(wrapper.findAll('[data-test="env-resource-row"]').length).toBe(1)
    expect(wrapper.findAll('[data-test="rule-row"]').length).toBe(1)
    await clickTest(wrapper, '[data-test="token-create-work"]')
    expect(store.tokens.length).toBe(1)
    expect(wrapper.findAll('[data-test="env-token-row"]').length).toBe(1)
    await clickTest(wrapper, '[data-test="token-copy"]')
    expect(wrapper.get('[data-test="toast"]').text()).toContain('接入命令已复制')
    expect(wrapper.get('[data-test="admission-prompt"]').text()).toContain(`FDJOIN_TOKEN=${store.tokens[0].token}`)
    expect(wrapper.get('[data-test="admission-prompt"]').text()).toContain(window.location.origin)
    await clickTest(wrapper, '[data-test="copy-admission-prompt"]')
    expect(wrapper.get('[data-test="toast"]').text()).toContain('已复制接入提示词')
    await clickTest(wrapper, '[data-test="token-copy-prompt"]')
    expect(wrapper.get('[data-test="toast"]').text()).toContain('已复制接入提示词')
    await clickTest(wrapper, '[data-test="token-revoke"]')
    expect(store.tokens[0].revoked).toBe(true)

    await clickTest(wrapper, '[data-test="env-tab-lab"]')
    expect(wrapper.get('[data-test="env-pane-lab"]').text()).toContain('mac-mini')
    expect(wrapper.get('[data-test="env-pane-lab"]').text()).toContain('没有规则；会话内照常确认')
    expect(wrapper.get('[data-test="env-pane-lab"]').text()).toContain('暂无准入令牌')

    // empty nodes state
    wrapper.unmount()
    installHub({ store: makeStore({ nodes: [] }) })
    const empty = await mountApp()
    await clickTest(empty, '[data-test="rail-nodes"]')
    expect(empty.get('[data-test="view-nodes"]').text()).toContain('暂无接入节点')
    empty.unmount()

    const unknown = makeStore()
    unknown.nodes = [{ ...unknown.nodes[0], agents: [{ id: 'odd', name: 'odd', status: '待探测' }] }]
    installHub({ store: unknown })
    const extra = await mountApp()
    await clickTest(extra, '[data-test="rail-nodes"]')
    expect(extra.get('[data-test="node-unavailable-summary"]').text()).toContain('1 个 agent 待探测')
    extra.unmount()
  })

  it('opens node logs, paginates, copies and downloads them', async () => {
    installHub({
      intercept: (url, method) => {
        if (url.pathname === '/api/nodes/devbox/logs' && method === 'GET') {
          const offset = Number(url.searchParams.get('offset') ?? 0)
          const page = offset === 0
            ? { lines: ['second line'], total: 2, offset: 0, limit: 1, has_more: true }
            : { lines: ['first line'], total: 2, offset: 1, limit: 1, has_more: false }
          return json({ node: 'devbox', ...page })
        }
        return undefined
      },
    })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-nodes"]')
    await clickTest(wrapper, '[data-test="node-logs-open"]')
    expect(wrapper.get('[data-test="node-logs-content"]').text()).toContain('second line')
    await clickTest(wrapper, '[data-test="node-logs-more"]')
    expect(wrapper.get('[data-test="node-logs-content"]').text()).toContain('first line')
    expect(wrapper.get('[data-test="node-logs-content"]').text()).toContain('second line')
    expect(wrapper.get('[data-test="node-logs-total"]').text()).toContain('2')

    const writeText = vi.fn(async () => undefined)
    vi.stubGlobal('navigator', { clipboard: { writeText } })
    await clickTest(wrapper, '[data-test="node-logs-copy"]')
    expect(writeText).toHaveBeenCalledWith('first line\nsecond line')
    expect(wrapper.get('[data-test="toast"]').text()).toContain('已复制节点日志')

    const createObjectURL = vi.fn(() => 'blob:logs')
    const revokeObjectURL = vi.fn()
    vi.stubGlobal('URL', class extends URL {
      static createObjectURL = createObjectURL
      static revokeObjectURL = revokeObjectURL
    })
    await clickTest(wrapper, '[data-test="node-logs-download"]')
    expect(URL.createObjectURL).toHaveBeenCalled()

    await clickTest(wrapper, '[data-test="node-logs-refresh"]')
    expect(wrapper.get('[data-test="node-logs-content"]').text()).toContain('second line')
    await wrapper.get('[data-test="node-logs-dialog"] [data-test="dialog-close"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-test="node-logs-dialog"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('shows node activity timeline, empty state and errors', async () => {
    installHub()
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-nodes"]')
    await clickTest(wrapper, '[data-test="node-activity-open"]')
    await flushPromises()
    const rows = wrapper.findAll('[data-test="node-activity-row"]')
    expect(rows.length).toBe(2)
    expect(rows[0].text()).toContain('同步 Git')
    expect(rows[0].text()).toContain('fetch failed')
    expect(rows[1].text()).toContain('启动会话')
    await wrapper.get('[data-test="node-activity-dialog"] [data-test="dialog-close"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-test="node-activity-dialog"]').exists()).toBe(false)
    wrapper.unmount()

    installHub({
      intercept: (url, method) => {
        if (url.pathname === '/api/nodes/devbox/activity' && method === 'GET') {
          return json({ node: 'devbox', items: [] })
        }
        return undefined
      },
    })
    const empty = await mountApp()
    await clickTest(empty, '[data-test="rail-nodes"]')
    await clickTest(empty, '[data-test="node-activity-open"]')
    await flushPromises()
    expect(empty.get('[data-test="node-activity-empty"]').text()).toContain('暂无交互记录')
    empty.unmount()

    installHub({
      intercept: (url, method) => {
        if (url.pathname === '/api/nodes/devbox/activity' && method === 'GET') {
          return json({ error: '节点活动不可用' }, 500)
        }
        return undefined
      },
    })
    const failed = await mountApp()
    await clickTest(failed, '[data-test="rail-nodes"]')
    await clickTest(failed, '[data-test="node-activity-open"]')
    await flushPromises()
    expect(failed.get('[data-test="node-activity-error"]').text()).toContain('节点活动不可用')
    failed.unmount()
  })

  it('shows node log errors inside the log dialog', async () => {
    installHub({
      intercept: (url, method) => {
        if (url.pathname === '/api/nodes/devbox/logs' && method === 'GET') return json({ error: '节点日志不可用' }, 500)
        return undefined
      },
    })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-nodes"]')
    await clickTest(wrapper, '[data-test="node-logs-open"]')
    expect(wrapper.get('[data-test="node-logs-error"]').text()).toContain('节点日志不可用')
    wrapper.unmount()
  })

  it('opens create forms in dialogs and closes them with Escape or cancel', async () => {
    installHub()
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-environments"]')
    expect(wrapper.find('[data-test="env-form"]').exists()).toBe(false)
    expect(wrapper.find('[data-test="env-name-input"]').exists()).toBe(false)
    await clickTest(wrapper, '[data-test="env-new"]')
    expect(wrapper.find('[data-test="env-name-input"]').exists()).toBe(true)
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))
    await flushPromises()
    expect(wrapper.find('[data-test="env-form"]').exists()).toBe(false)
    await clickTest(wrapper, '[data-test="env-new"]')
    await clickTest(wrapper, '[data-test="env-cancel"]')
    expect(wrapper.find('[data-test="env-form"]').exists()).toBe(false)

    await clickTest(wrapper, '[data-test="rail-resources"]')
    await clickTest(wrapper, '[data-test="resource-new"]')
    await clickTest(wrapper, '[data-test="resource-cancel"]')
    expect(wrapper.find('[data-test="resource-form"]').exists()).toBe(false)
    await clickTest(wrapper, '[data-test="resource-new"]')
    await wrapper.get('[data-test="dialog-scrim"]').trigger('click')
    expect(wrapper.find('[data-test="resource-form"]').exists()).toBe(false)

    await clickTest(wrapper, '[data-test="rail-settings"]')
    await clickTest(wrapper, '[data-test="pref-new"]')
    await clickTest(wrapper, '[data-test="pref-cancel"]')
    expect(wrapper.find('[data-test="pref-form"]').exists()).toBe(false)
    await clickTest(wrapper, '[data-test="pref-new"]')
    await wrapper.get('[data-test="dialog-close"]').trigger('click')
    expect(wrapper.find('[data-test="pref-form"]').exists()).toBe(false)

    await clickTest(wrapper, '[data-test="rail-nodes"]')
    await clickTest(wrapper, '[data-test="bin-new"]')
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))
    await flushPromises()
    expect(wrapper.find('[data-test="bin-form"]').exists()).toBe(false)
    await clickTest(wrapper, '[data-test="bin-new"]')
    await wrapper.get('[data-test="bin-input"]').setValue('/usr/local/bin/agent')
    await clickTest(wrapper, '[data-test="bin-add"]')
    await flushPromises()
    expect(wrapper.find('[data-test="bin-form"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('manages environments tabs, creation, deletion and resources CRUD', async () => {
    const { store } = installHub()
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-environments"]')
    expect(wrapper.findAll('[data-test^="env-pane-"]').length).toBe(1)
    expect(wrapper.find('[data-test="env-pane-work"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="env-tab-lab"]')
    expect(wrapper.find('[data-test="env-pane-lab"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="env-pane-work"]').exists()).toBe(false)
    expect(wrapper.find('[data-test="env-tab-all"]').exists()).toBe(false)

    await clickTest(wrapper, '[data-test="env-new"]')
    await wrapper.get('[data-test="env-name-input"]').setValue('prod')
    await wrapper.get('[data-test="env-purpose-input"]').setValue('生产')
    await clickTest(wrapper, '[data-test="env-create"]')
    expect(store.environments.map((e) => e.name)).toContain('prod')
    expect(wrapper.find('[data-test="env-pane-prod"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="env-tab-lab"]')
    await clickTest(wrapper, '[data-test="env-tab-prod"]')
    await clickTest(wrapper, '[data-test="env-del-prod"]')
    expect(store.environments.map((e) => e.name)).not.toContain('prod')
    expect(wrapper.find('[data-test="env-tab-prod"]').exists()).toBe(false)
    expect(wrapper.find('[data-test="env-pane-work"]').exists()).toBe(true)
    wrapper.unmount()

    const { store: resStore } = installHub()
    const res = await mountApp()
    await clickTest(res, '[data-test="rail-resources"]')
    expect(res.findAll('[data-test="resource-row"]').length).toBe(1)
    await clickTest(res, '[data-test="resource-tab-lab"]')
    expect(res.findAll('[data-test="resource-row"]').length).toBe(0)
    expect(res.get('[data-test="resource-env-lab"]').text()).toContain('暂无资源')
    await clickTest(res, '[data-test="resource-tab-work"]')
    expect(res.findAll('[data-test="resource-row"]').length).toBe(1)

    await clickTest(res, '[data-test="resource-open-1"]')
    expect(res.find('[data-test="view-conversation"]').exists()).toBe(true)
    expect(res.find('[data-test="dock"]').exists()).toBe(true)
    expect(res.find('[data-test="workbench-pane-sql"]').exists()).toBe(true)
    expect(res.get('[data-test="dock-head"]').text()).toContain('staging-mysql')
    expect(res.get('[data-test="dock-head"]').text()).toContain('仅你可见')
    expect(res.get('[data-test="resource-workbench-panel"]').text()).toContain('work')
    expect(res.get('[data-test="resource-workbench-panel"]').text()).toContain('只读')
    await clickTest(res, '[data-test="pane-tab-close"]')
    expect(res.find('[data-test="pane-empty"]').exists()).toBe(true)
    await clickTest(res, '[data-test="rail-resources"]')

    await clickTest(res, '[data-test="resource-new"]')
    await res.get('[data-test="resource-name-input"]').setValue('redis-1')
    await res.get('[data-test="resource-address-input"]').setValue('127.0.0.1:6379')
    await res.get('[data-test="resource-username-input"]').setValue('redis-user')
    await res.get('[data-test="resource-credential-input"]').setValue('super-secret-password')
    await clickTest(res, '[data-test="resource-save"]')
    await flushPromises()
    const added = resStore.environments.find((e) => e.name === 'work')?.resources[1]
    expect(added?.fd_username).toBe('redis-user')
    expect(added?.fd_credential_hint).toContain('已保存')
    expect(JSON.stringify(added)).not.toContain('super-secret-password')
    expect(res.text()).toContain('redis-user')
    expect(res.text()).toContain('已保存')

    await clickTest(res, '[data-test="resource-open-2"]')
    expect(res.find('[data-test="view-conversation"]').exists()).toBe(true)
    expect(res.get('[data-test="dock"]').text()).toContain('redis-1')
    expect(res.get('[data-test="view-conversation"]').html()).not.toContain('super-secret-password')
    await clickTest(res, '[data-test="pane-tab-close"]')
    await clickTest(res, '[data-test="rail-resources"]')

    // remove resource id 1
    await clickTest(res, '[data-test="resource-del-1"]')
    expect(resStore.environments.find((e) => e.name === 'work')?.resources.map((r) => r.name)).not.toContain('staging-mysql')
    res.unmount()

    installHub({ store: makeStore({ environments: [] }) })
    const empty = await mountApp()
    await clickTest(empty, '[data-test="rail-environments"]')
    expect(empty.get('[data-test="view-environments"]').text()).toContain('暂无环境')
    await clickTest(empty, '[data-test="rail-resources"]')
    expect(empty.find('[data-test="view-resources"]').exists()).toBe(true)
    empty.unmount()
  })

  it('opens ssh, s3 and sql resources as workspace tabs and in sessions', async () => {
    const store = makeStore()
    store.environments[0].resources = [
      { ...store.environments[0].resources[0], id: 1, name: 'staging-mysql', fd_kind: 'SQL' },
      { ...store.environments[0].resources[0], id: 2, name: 'devbox shell', fd_kind: 'SSH', mcp: false },
      { ...store.environments[0].resources[0], id: 3, name: 'nas-s3', fd_kind: 'S3', mcp: false },
    ]
    store.sessions = [sessionFixture({ id: 's1', environment: 'work' })]
    installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-resources"]')
    await clickTest(wrapper, '[data-test="resource-open-2"]')
    expect(wrapper.find('[data-test="view-conversation"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="workbench-pane-ssh"]').exists()).toBe(true)
    expect(wrapper.get('[data-test="dock"]').text()).toContain('重新连接')
    expect(wrapper.findAll('[data-test="pane-tab-resource"]').length).toBe(1)
    await clickTest(wrapper, '[data-test="rail-resources"]')
    await clickTest(wrapper, '[data-test="resource-open-3"]')
    expect(wrapper.find('[data-test="workbench-pane-s3"]').exists()).toBe(true)
    expect(wrapper.get('[data-test="dock-head"]').text()).toContain('只读')
    expect(wrapper.findAll('[data-test="pane-tab-resource"]').length).toBe(2)

    // 在会话中打开：exists only for MCP resources
    await clickTest(wrapper, '[data-test="rail-resources"]')
    expect(wrapper.find('[data-test="resource-session-2"]').exists()).toBe(false)
    await clickTest(wrapper, '[data-test="resource-session-1"]')
    expect(wrapper.find('[data-test="view-conversation"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="dock"]').exists()).toBe(true)
    expect(wrapper.findAll('[data-test="pane-tab-resource"]').at(-1)?.text()).toContain('staging-mysql')
    // clicking again with the same active session skips re-opening
    await clickTest(wrapper, '[data-test="rail-resources"]')
    await clickTest(wrapper, '[data-test="resource-session-1"]')
    expect(wrapper.find('[data-test="view-conversation"]').exists()).toBe(true)
    wrapper.unmount()

    // no session in that environment -> error toast for the explicit session entry
    installHub({ store: makeStore() })
    const empty = await mountApp()
    await clickTest(empty, '[data-test="rail-resources"]')
    await clickTest(empty, '[data-test="resource-session-1"]')
    expect(empty.get('[data-test="toast"]').text()).toContain('这个环境还没有会话')
    empty.unmount()

    // clicking a rail resource without any session opens a workspace resource tab directly
    installHub({ store: makeStore() })
    const direct = await mountApp()
    await clickTest(direct, '[data-test="rail-resource-1"]')
    expect(direct.find('[data-test="view-conversation"]').exists()).toBe(true)
    expect(direct.find('[data-test="dock"]').exists()).toBe(true)
    expect(direct.find('[data-test="resource-workbench-panel"]').exists()).toBe(true)
    expect(direct.findAll('[data-test="pane-tab-resource"]').length).toBe(1)
    direct.unmount()
  })

  it('renders audit view rows', async () => {
    installHub()
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-audit"]')
    expect(wrapper.get('[data-test="view-audit"]').text()).toContain('会话创建')
    expect(wrapper.get('[data-test="view-audit"]').text()).toContain('项目 demo')
    wrapper.unmount()
    installHub({ store: makeStore({ audit: [] }) })
    const empty = await mountApp()
    await clickTest(empty, '[data-test="rail-audit"]')
    expect(empty.get('[data-test="view-audit"]').text()).toContain('暂无审计记录')
    empty.unmount()
  })

  it('opens sessions view from command palette and opens a row', async () => {
    installHub({ store: makeStore({ sessions: [sessionFixture()] }) })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="open-command-rail"]')
    await clickTest(wrapper, '[data-test="command-page-sessions"]')
    expect(wrapper.find('[data-test="view-sessions"]').exists()).toBe(true)
    await wrapper.get('[data-test="session-row-s1"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-test="view-conversation"]').exists()).toBe(true)
    wrapper.unmount()

    installHub({ store: makeStore() })
    const empty = await mountApp()
    await clickTest(empty, '[data-test="open-command-rail"]')
    await clickTest(empty, '[data-test="command-page-sessions"]')
    expect(empty.get('[data-test="view-sessions"]').text()).toContain('暂无会话')
    await clickTest(empty, '[data-test="sessions-new"]')
    expect(empty.find('[data-test="view-chat"]').exists()).toBe(true)
    empty.unmount()
  })

  it('imports a session discovered by a node from the sessions view', async () => {
    const store = makeStore({
      sessions: [sessionFixture({ id: 'existing' })],
      importable: [
        { id: 'agent-old', title: '节点旧会话', node: 'devbox', agent: 'opencode', environment: 'work', updated_at: 1_700_000_000 },
      ],
    })
    installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="open-command-rail"]')
    await clickTest(wrapper, '[data-test="command-page-sessions"]')
    await flushPromises()
    expect(wrapper.get('[data-test="importable-panel"]').text()).toContain('节点旧会话')
    await clickTest(wrapper, '[data-test="import-session-agent-old"]')
    await flushPromises()
    expect(wrapper.find('[data-test="view-conversation"]').exists()).toBe(true)
    expect(store.sessions.some((row) => row.agent_session_id === 'agent-old')).toBe(true)
    expect(store.importable).toHaveLength(0)
    wrapper.unmount()
  })

  it('archives sessions from rail and sessions list, restores them, and deletes only after confirmation', async () => {
    const store = makeStore({
      sessions: [
        sessionFixture({ id: 'a1', title: '归档候选', status: '待验收', project_id: 'p1' }),
        sessionFixture({ id: 'a2', title: '已归档会话', status: '待验收', project_id: 'p1', archived: true }),
        sessionFixture({ id: 'a3', title: '列表归档候选', status: '待验收', project_id: 'p1' }),
      ],
    })
    const { calls } = installHub({ store })
    const wrapper = await mountApp()

    // Archived sessions are hidden from the rail by default.
    expect(wrapper.find('[data-test="rail-session-a1"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="rail-session-a2"]').exists()).toBe(false)

    // Archive from the rail inline menu.
    await clickTest(wrapper, '[data-test="rail-session-menu-a1"]')
    expect(wrapper.find('[data-test="rail-session-menu-panel-a1"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="rail-session-archive-a1"]')
    expect(store.sessions.find((s) => s.id === 'a1')?.archived).toBe(true)
    expect(wrapper.find('[data-test="rail-session-a1"]').exists()).toBe(false)
    expect(wrapper.get('[data-test="toast"]').text()).toContain('会话已归档')

    // Sessions view hides archived unless toggled, then shows restore/delete.
    await clickTest(wrapper, '[data-test="open-command-rail"]')
    await clickTest(wrapper, '[data-test="command-page-sessions"]')
    expect(wrapper.find('[data-test="session-row-a1"]').exists()).toBe(false)
    expect(wrapper.find('[data-test="session-row-a2"]').exists()).toBe(false)
    expect(wrapper.find('[data-test="session-row-a3"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="session-archive-a3"]')
    expect(store.sessions.find((s) => s.id === 'a3')?.archived).toBe(true)
    expect(wrapper.find('[data-test="session-row-a3"]').exists()).toBe(false)

    await wrapper.get('[data-test="sessions-show-archived"]').setValue(true)
    await flushPromises()
    expect(wrapper.find('[data-test="session-row-a1"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="session-row-a2"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="session-row-a3"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="session-archived-badge"]').exists()).toBe(true)
    expect(wrapper.find('[data-test="session-archive-a1"]').exists()).toBe(false)

    // Delete requires a second confirmation; closing or cancelling keeps the session.
    await clickTest(wrapper, '[data-test="session-delete-a1"]')
    expect(wrapper.find('[data-test="session-delete-confirm"]').exists()).toBe(true)
    expect(wrapper.get('[data-test="session-delete-note"]').text()).toContain('删除后不可恢复')
    await clickTest(wrapper, '[data-test="session-delete-cancel"]')
    expect(wrapper.find('[data-test="session-delete-confirm"]').exists()).toBe(false)
    expect(store.sessions.some((s) => s.id === 'a1')).toBe(true)
    await clickTest(wrapper, '[data-test="session-delete-a1"]')
    await clickTest(wrapper, '[data-test="session-delete-cancel-btn"]')
    expect(wrapper.find('[data-test="session-delete-confirm"]').exists()).toBe(false)
    expect(store.sessions.some((s) => s.id === 'a1')).toBe(true)

    await clickTest(wrapper, '[data-test="session-delete-a1"]')
    await clickTest(wrapper, '[data-test="session-delete-submit"]')
    expect(calls.some((c) => c.method === 'DELETE' && c.url === '/api/sessions/a1')).toBe(true)
    expect(store.sessions.some((s) => s.id === 'a1')).toBe(false)
    expect(wrapper.get('[data-test="toast"]').text()).toContain('会话已删除')

    // Restore brings an archived session back into the normal list.
    await clickTest(wrapper, '[data-test="session-restore-a2"]')
    expect(store.sessions.find((s) => s.id === 'a2')?.archived).toBe(false)
    expect(wrapper.get('[data-test="toast"]').text()).toContain('会话已恢复')
    wrapper.unmount()
  })

  it('archives and deletes from the conversation actions and closes its tabs', async () => {
    // Running sessions cannot be archived from the UI.
    installHub({
      store: makeStore({
        sessions: [sessionFixture({ id: 'c1', title: '会话操作', status: '在跑', project_id: 'p1' })],
        events: { c1: [] },
      }),
    })
    const running = await mountApp()
    await clickTest(running, '[data-test="rail-session-c1"]')
    expect((running.get('[data-test="conv-archive"]').element as HTMLButtonElement).disabled).toBe(true)
    running.unmount()

    const store = makeStore({
      sessions: [sessionFixture({ id: 'c1', title: '会话操作', status: '待验收', project_id: 'p1' })],
      events: { c1: [] },
    })
    installHub({ store })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-session-c1"]')
    expect(wrapper.find('[data-test="session-tab"]').exists()).toBe(true)
    // Keep another tab in the same pane so archiving closes only the session tab.
    await clickTest(wrapper, '[data-test="rail-resource-1"]')
    expect(wrapper.findAll('[data-test="pane-tab-session"]').length).toBe(1)
    await clickTest(wrapper, '[data-test="pane-tab-session"]')
    await clickTest(wrapper, '[data-test="conv-archive"]')
    expect(store.sessions[0].archived).toBe(true)
    expect(wrapper.find('[data-test="pane-tab-session"]').exists()).toBe(false)
    expect(wrapper.find('[data-test="pane-tab-resource"]').exists()).toBe(true)

    // Open the archived session again via the sessions list, then delete it.
    await clickTest(wrapper, '[data-test="open-command-rail"]')
    await clickTest(wrapper, '[data-test="command-page-sessions"]')
    await wrapper.get('[data-test="sessions-show-archived"]').setValue(true)
    await flushPromises()
    await wrapper.get('[data-test="session-row-c1"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-test="conv-delete"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="conv-restore"]')
    expect(store.sessions[0].archived).toBe(false)
    expect(wrapper.find('[data-test="conv-archive"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="conv-archive"]')
    expect(store.sessions[0].archived).toBe(true)
    expect(wrapper.find('[data-test="pane-tab-session"]').exists()).toBe(false)

    await clickTest(wrapper, '[data-test="open-command-rail"]')
    await clickTest(wrapper, '[data-test="command-page-sessions"]')
    await wrapper.get('[data-test="sessions-show-archived"]').setValue(true)
    await flushPromises()
    await wrapper.get('[data-test="session-row-c1"]').trigger('click')
    await flushPromises()
    await clickTest(wrapper, '[data-test="conv-delete"]')
    expect(wrapper.find('[data-test="session-delete-confirm"]').exists()).toBe(true)
    await clickTest(wrapper, '[data-test="session-delete-submit"]')
    expect(store.sessions.some((s) => s.id === 'c1')).toBe(false)
    expect(wrapper.find('[data-test="pane-tab-session"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('exposes project CRUD and session completion APIs', async () => {
    const { calls } = installHub({
      store: makeStore({
        sessions: [
          sessionFixture({ id: 'p1', status: '待验收' }),
          sessionFixture({ id: 'p2', status: '待验收', archived: true }),
        ],
      }),
    })
    const api = await import('../src/api')
    await api.listProjects()
    await api.getProject('p1')
    await api.createProject({ name: 'New', environments: ['work'], defaults: { agent: 'opencode', provider: '', model: '', skills: '' } })
    await api.updateProject('p1', { name: 'Renamed', environments: ['work'] })
    await api.archiveProject('p1', true)
    await api.restoreProject('p1')
    await api.completeSession('p1')
    await api.handoffSession('p1', { project_id: '', node: 'devbox', environment: 'work', message: '继续' })
    await api.syncSessionBranch('p1')
    await api.mergeSession('p1')
    await api.mergeSession('p1', 'pr_auto')
    await api.cleanupWorktree('p1', true)
    await api.listSessions(true)
    await api.archiveSession('p1')
    await api.deleteSession('p1')
    await api.restoreSession('p2')
    expect(calls.map((c) => `${c.method} ${c.url}`)).toEqual([
      'GET /api/projects',
      'GET /api/projects/p1',
      'POST /api/projects',
      'PUT /api/projects/p1',
      'POST /api/projects/p1/archive',
      'POST /api/projects/p1/restore',
      'POST /api/sessions/p1/complete',
      'POST /api/sessions/p1/handoff',
      'POST /api/sessions/p1/sync-branch',
      'POST /api/sessions/p1/merge',
      'POST /api/sessions/p1/merge',
      'POST /api/sessions/p1/cleanup-worktree',
      'GET /api/sessions?include_archived=1',
      'POST /api/sessions/p1/archive',
      'DELETE /api/sessions/p1',
      'POST /api/sessions/p2/restore',
    ])
    expect(calls[10].body).toEqual({ strategy: 'pr_auto' })
    expect(calls[11].body).toEqual({ confirm_force: true })
    expect(calls[4].body).toEqual({ confirm_running: true })
  })
})
