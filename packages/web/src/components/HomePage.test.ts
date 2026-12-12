import { flushPromises, mount } from '@vue/test-utils'
import { describe, expect, it, vi } from 'vitest'
vi.mock('../api', async (importOriginal) => {
  const actual = await importOriginal<typeof ApiModule>()
  return { ...actual, fetchProfiles: vi.fn(async () => []) }
})
import HomePage, { formatHomeTime } from './HomePage.vue'
import { fetchProfiles, type HomeView } from '../api'
import type * as ApiModule from '../api'

const emptyView: HomeView = { pending: [], running: [], review: [], recent: [] }

const projects = [
  { project_id: 'proj-1', name: 'Alpha', has_code: false, status: 'active', created_at: 1, archived_at: null },
]

function card(overrides: Partial<HomeView['pending'][number]> = {}) {
  return {
    session_id: 'sess-1',
    project_id: 'proj-1',
    title: '写周报',
    prompt: '汇总本周进展',
    done_when_description: '周报已发',
    needs_human_acceptance: true,
    state: 'pending',
    updated_at: 1700000000000,
    ...overrides,
  }
}

describe('HomePage', () => {
  it('renders backend home rows with project lookup and does not crash on empty buckets', () => {
    const view: HomeView = { ...emptyView, pending: [card()], recent: [card({ session_id: 'sess-2', title: '旧会话' })] }
    const wrapper = mount(HomePage, { props: { projects, view } })
    expect(wrapper.find('[data-testid="home-page"]').exists()).toBe(true)
    const text = wrapper.text()
    expect(text).toContain('写周报')
    expect(text).toContain('Alpha')
    expect(text).toContain('汇总本周进展')
    expect(text).toContain('周报已发')
    expect(text).toContain('暂无在跑')
    expect(text).toContain('旧会话')
  })

  it('falls back to the draft bucket when the project is unknown', () => {
    const view: HomeView = { ...emptyView, pending: [card({ project_id: 'missing' })] }
    const wrapper = mount(HomePage, { props: { projects, view } })
    expect(wrapper.text()).toContain('未归入项目 / 草稿')
  })

  it('treats a view without a recent bucket as an empty recent list', () => {
    // Older payloads / partial mocks may omit `recent`; the recent panel
    // must fall back to its empty state instead of crashing the render.
    const view = { pending: [], running: [], review: [] } as unknown as HomeView
    const wrapper = mount(HomePage, { props: { projects, view } })
    expect(wrapper.find('[data-state="home-recent-empty"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="home-recent"]').exists()).toBe(false)
  })

  it('emits the parsed draft on submit and clears the composer', async () => {
    const wrapper = mount(HomePage, { props: { projects, view: emptyView } })
    await wrapper.get('#fd-home-prompt').setValue('写周报')
    await wrapper.get('[data-testid="home-composer"]').trigger('submit')
    expect(wrapper.emitted('submit')).toEqual([[{ prompt: '写周报', projectId: '' }]])
    expect((wrapper.get('#fd-home-prompt').element as HTMLInputElement).value).toBe('')
  })

  it('routes a slash project through the composer select and prompt parse', async () => {
    const wrapper = mount(HomePage, { props: { projects, view: emptyView } })
    await wrapper.get('#fd-home-project').setValue('proj-1')
    await wrapper.get('#fd-home-prompt').setValue('/Alpha 汇总进展')
    await wrapper.get('[data-testid="home-composer"]').trigger('submit')
    expect(wrapper.emitted('submit')).toEqual([[{ prompt: '汇总进展', projectId: 'proj-1' }]])
  })

  it('shows the draft error instead of emitting an invalid submit', async () => {
    const wrapper = mount(HomePage, { props: { projects, view: emptyView } })
    await wrapper.get('[data-testid="home-composer"]').trigger('submit')
    expect(wrapper.find('[data-state="home-draft-error"]').text()).toBe('先写清楚今天要做什么')
    expect(wrapper.emitted('submit')).toBeUndefined()
  })

  it('emits open-new-session from the direct conversation action', async () => {
    const wrapper = mount(HomePage, { props: { projects, view: emptyView } })
    await wrapper.get('#fd-nav-conversation').trigger('click')
    expect(wrapper.emitted('open-new-session')).toHaveLength(1)
  })

  it('emits open-session from a home card and from a recent row', async () => {
    const view: HomeView = {
      ...emptyView,
      pending: [card()],
      recent: [card({ session_id: 'sess-2', title: '旧会话' })],
    }
    const wrapper = mount(HomePage, { props: { projects, view } })
    await wrapper.get('[data-column="pending"] [data-session-id="sess-1"]').trigger('click')
    expect(wrapper.emitted('open-session')).toEqual([['sess-1']])
    await wrapper.get('[data-testid="home-recent"] [data-session-id="sess-2"]').trigger('click')
    expect(wrapper.emitted('open-session')).toEqual([['sess-1'], ['sess-2']])
  })

  it('renders the feedback line and skips the failure line for an empty acceptance text', async () => {
    const view: HomeView = { ...emptyView, pending: [card({ done_when_description: '' })] }
    const wrapper = mount(HomePage, { props: { projects, view, feedback: '已放到所选项目' } })
    expect(wrapper.find('[data-state="home-feedback"]').text()).toBe('已放到所选项目')
    expect(wrapper.find('[data-state="home-draft-error"]').exists()).toBe(false)
    expect(wrapper.find('.fd-home__card-failure').exists()).toBe(false)
  })

  it('formats home timestamps in seconds and milliseconds, with a dash fallback', () => {
    expect(formatHomeTime(1_700_000_000)).toBe('2023-11-14T22:13:20.000Z')
    expect(formatHomeTime(1_700_000_000_000)).toBe('2023-11-14T22:13:20.000Z')
    expect(formatHomeTime(Number.NaN)).toBe('—')
  })

  it('shows loading and error states without rendering columns', () => {
    const loading = mount(HomePage, { props: { projects, view: emptyView, loading: true } })
    expect(loading.find('[data-state="home-loading"]').exists()).toBe(true)
    const failed = mount(HomePage, { props: { projects, view: emptyView, error: '读取首页失败' } })
    expect(failed.find('[data-state="home-error"]').text()).toBe('读取首页失败')
    expect(failed.find('.fd-home__columns').exists()).toBe(false)
  })
})

describe('HomePage profile loading', () => {
  it('loads profiles for a chosen project and renders their names', async () => {
    vi.mocked(fetchProfiles).mockResolvedValue([
      { profile_id: 'env-1', name: '写作环境', project_id: 'proj-1', agent_id: 'codex', provider_id: null, config_id: null, pre_actions_json: null, mcp_ids: [], skill_ids: [], created_at: 1, updated_at: 1 },
    ])
    const wrapper = mount(HomePage, { props: { projects, view: emptyView } })
    await wrapper.get('#fd-home-project').setValue('proj-1')
    await flushPromises()
    expect(vi.mocked(fetchProfiles)).toHaveBeenCalledWith('proj-1')
    expect(wrapper.find('[data-field="home-profile"]').text()).toContain('写作环境')
    expect((wrapper.get('[data-field="home-profile"]').element as HTMLSelectElement).disabled).toBe(false)
    await wrapper.get('[data-field="home-profile"]').setValue('env-1')
    expect((wrapper.get('[data-field="home-profile"]').element as HTMLSelectElement).value).toBe('env-1')
    await wrapper.get('#fd-home-prompt').setValue('整理资料')
    await wrapper.get('[data-testid="home-composer"]').trigger('submit')
    expect(wrapper.emitted('submit')).toEqual([[{ prompt: '整理资料', projectId: 'proj-1', profileId: 'env-1' }]])
    wrapper.unmount()
  })

  it('clears profiles without fetching when the draft shelf is selected', async () => {
    vi.mocked(fetchProfiles).mockResolvedValue([
      { profile_id: 'env-1', name: '写作环境', project_id: 'proj-1', agent_id: 'codex', provider_id: null, config_id: null, pre_actions_json: null, mcp_ids: [], skill_ids: [], created_at: 1, updated_at: 1 },
    ])
    const wrapper = mount(HomePage, { props: { projects, view: emptyView } })
    await wrapper.get('#fd-home-project').setValue('proj-1')
    await flushPromises()
    expect(wrapper.find('[data-field="home-profile"]').text()).toContain('写作环境')
    const callsBefore = vi.mocked(fetchProfiles).mock.calls.length
    await wrapper.get('#fd-home-project').setValue('')
    await flushPromises()
    expect(vi.mocked(fetchProfiles).mock.calls.length).toBe(callsBefore)
    expect((wrapper.get('[data-field="home-profile"]').element as HTMLSelectElement).disabled).toBe(true)
    wrapper.unmount()
  })

  it('disables the profile select while profiles are loading', async () => {
    let release: (v: Awaited<ReturnType<typeof fetchProfiles>>) => void = () => undefined
    vi.mocked(fetchProfiles).mockImplementation(() => new Promise((resolve) => {
      release = resolve
    }))
    const wrapper = mount(HomePage, { props: { projects, view: emptyView } })
    await wrapper.get('#fd-home-project').setValue('proj-1')
    // Loading in flight: select disabled by profileLoading alone.
    expect((wrapper.get('[data-field="home-profile"]').element as HTMLSelectElement).disabled).toBe(true)
    release([])
    await flushPromises()
    expect((wrapper.get('[data-field="home-profile"]').element as HTMLSelectElement).disabled).toBe(true)
    wrapper.unmount()
  })

  it('falls back to an empty option list when profile loading fails', async () => {
    vi.mocked(fetchProfiles).mockRejectedValue(new Error('boom'))
    const wrapper = mount(HomePage, { props: { projects, view: emptyView } })
    await wrapper.get('#fd-home-project').setValue('proj-1')
    await flushPromises()
    const select = wrapper.get('[data-field="home-profile"]').element as HTMLSelectElement
    expect(select.disabled).toBe(true)
    expect(select.options.length).toBe(1)
    wrapper.unmount()
  })
})
