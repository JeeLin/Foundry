import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises } from '@vue/test-utils'
import { clickTest, installHub, json, makeStore, mountApp, resetDom, sessionFixture, type HubStore } from './helpers'

function issueStore(overrides: Partial<HubStore> = {}): HubStore {
  return makeStore({
    projects: [
      { id: 'p1', name: 'Foundry', environments: ['work'], git_platform_id: 'g1', git_repo: 'acme/foundry', base_branch: 'main', defaults: { agent: 'opencode', provider: 'Anthropic', model: 'sonnet', skills: '' }, merge_strategy: 'pr_manual', archived: false },
      { id: 'p2', name: 'Plain', environments: ['work'], git_platform_id: '', git_repo: '', base_branch: 'main', defaults: { agent: '', provider: '', model: '', skills: '' }, merge_strategy: 'pr_manual', archived: false },
    ],
    sessions: [
      sessionFixture({ id: 's9', title: '关联会话', project_id: 'p1', fd_issue_number: 12, fd_issue_url: 'https://github.com/acme/foundry/issues/12', fd_issue_title: '修复慢查询' }),
    ],
    issues: {
      p1: [
        { number: 12, title: '修复慢查询', body: '详情', state: 'open', labels: ['bug'], url: 'https://github.com/acme/foundry/issues/12' },
      ],
    },
    ...overrides,
  })
}

describe('project issues', () => {
  beforeEach(() => vi.restoreAllMocks())
  afterEach(() => {
    resetDom()
    vi.unstubAllGlobals()
  })

  it('lists issues, starts a session from one and links the issue in conversation and board', async () => {
    const { store, calls } = installHub({ store: issueStore() })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-project-p1"]')
    await flushPromises()

    expect(wrapper.find('[data-test="project-issues"]').exists()).toBe(true)
    const card = wrapper.get('[data-test="project-issue-card"]')
    expect(card.text()).toContain('#12')
    expect(card.text()).toContain('修复慢查询')
    expect(card.text()).toContain('bug')
    expect(wrapper.get('[data-test="project-issue-link"]').attributes('href')).toBe('https://github.com/acme/foundry/issues/12')
    expect(wrapper.get('[data-test="project-card-s9"]').text()).toContain('#12')

    await clickTest(wrapper, '[data-test="project-issue-start"]')
    await flushPromises()
    const create = calls.find((call) => call.method === 'POST' && call.url === '/api/sessions')
    expect(create?.body.issue_number).toBe(12)
    expect(create?.body.project_id).toBe('p1')
    expect(create?.body.agent).toBe('opencode')
    expect(create?.body.message).toBe('')
    expect(store.sessions[0].fd_issue_number).toBe(12)
    expect(wrapper.find('[data-test="view-conversation"]').exists()).toBe(true)
    const chip = wrapper.get('[data-test="conv-issue-chip"]')
    expect(chip.text()).toBe('#12')
    expect(chip.attributes('title')).toBe('修复慢查询')
    expect(chip.attributes('href')).toBe('https://github.com/acme/foundry/issues/12')
    wrapper.unmount()
  })

  it('shows empty state, refreshes, surfaces errors and hides the panel without a git repo', async () => {
    let fail = false
    const { calls } = installHub({
      store: issueStore({ issues: { p1: [] } }),
      intercept: (url, method) => {
        if (url.pathname === '/api/projects/p1/issues' && method === 'GET' && fail) {
          return json({ error: '拉取 issue 失败 (401): denied' }, 400)
        }
        return undefined
      },
    })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-project-p1"]')
    await flushPromises()
    expect(wrapper.find('[data-test="project-issues-empty"]').exists()).toBe(true)

    await clickTest(wrapper, '[data-test="project-issues-refresh"]')
    await flushPromises()
    expect(calls.filter((call) => call.url === '/api/projects/p1/issues').length).toBe(2)

    fail = true
    await clickTest(wrapper, '[data-test="project-issues-refresh"]')
    await flushPromises()
    expect(wrapper.find('[data-test="project-issues-error"]').exists()).toBe(true)
    expect(wrapper.get('[data-test="toast"]').text()).toContain('拉取 issue 失败 (401)')

    await clickTest(wrapper, '[data-test="rail-project-p2"]')
    expect(wrapper.find('[data-test="project-issues"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('ignores a stale issue response after switching projects', async () => {
    let releaseA: (() => void) | undefined
    const gate = new Promise<void>((resolve) => {
      releaseA = resolve
    })
    const store = issueStore()
    store.projects = store.projects.map((project) => (project.id === 'p2' ? { ...project, git_platform_id: 'g1', git_repo: 'acme/plain' } : project))
    installHub({
      store,
      intercept: async (url, method) => {
        if (url.pathname === '/api/projects/p1/issues' && method === 'GET') {
          await gate
          return json([{ number: 99, title: '旧项目 issue', body: '', state: 'open', labels: [], url: 'https://example.invalid/99' }])
        }
        return undefined
      },
    })
    const wrapper = await mountApp()
    await clickTest(wrapper, '[data-test="rail-project-p1"]')
    await clickTest(wrapper, '[data-test="rail-project-p2"]')
    releaseA?.()
    await flushPromises()
    expect(wrapper.find('[data-test="project-issue-card"]').exists()).toBe(false)
    expect(wrapper.find('[data-test="project-issues-empty"]').exists()).toBe(true)
    wrapper.unmount()
  })
})
