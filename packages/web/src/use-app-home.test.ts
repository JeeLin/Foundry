import { describe, expect, it, vi } from 'vitest'
import { parseHomeDraft, useAppHome, type HomeDraftPayload } from './use-app-home'
import type { ProjectView } from './api'
import type * as ApiModule from './api'

vi.mock('./api', async (importOriginal) => {
  const actual = await importOriginal<typeof ApiModule>()
  return { ...actual, fetchHome: vi.fn() }
})

import { fetchHome } from './api'

const mockedFetchHome = vi.mocked(fetchHome)

const projects: ProjectView[] = [
  { project_id: 'proj-1', name: 'Alpha', has_code: false, status: 'active', created_at: 1, archived_at: null },
  { project_id: 'proj-2', name: 'Beta', has_code: true, status: 'active', created_at: 2, archived_at: null },
]

describe('parseHomeDraft', () => {
  it('rejects an empty prompt', () => {
    expect(parseHomeDraft('   ', projects, '')).toEqual({ ok: false, message: '先写清楚今天要做什么' })
  })

  it('keeps the selected project when no slash override is given', () => {
    expect(parseHomeDraft(' 写周报 ', projects, 'proj-2')).toEqual({
      ok: true,
      payload: { prompt: '写周报', projectId: 'proj-2' },
    })
  })

  it('resolves a /项目名 override over the selected project', () => {
    expect(parseHomeDraft('/Beta 做点什么', projects, 'proj-1')).toEqual({
      ok: true,
      payload: { prompt: '做点什么', projectId: 'proj-2' },
    })
  })

  it('rejects an unknown slash project', () => {
    expect(parseHomeDraft('/不存在 做点什么', projects, '')).toEqual({
      ok: false,
      message: '没有找到项目「不存在」',
    })
  })

  it('rejects a slash project with no task text', () => {
    expect(parseHomeDraft('/Alpha', projects, '')).toEqual({
      ok: false,
      message: '项目后面还要写要做的事',
    })
  })
})

describe('useAppHome', () => {
  it('stores the fetched home view and records draft feedback by bucket', async () => {
    const view = { pending: [], running: [], review: [], recent: [] }
    mockedFetchHome.mockResolvedValue(view)
    const home = useAppHome()
    await home.loadHome()
    expect(home.view.value).toEqual(view)
    expect(home.loading.value).toBe(false)
    expect(home.error.value).toBeUndefined()

    const draft: HomeDraftPayload = { prompt: '写周报', projectId: '' }
    home.submitDraft(draft)
    expect(home.feedback.value).toBe('已放到未归入项目 / 草稿')
    home.submitDraft({ prompt: '写周报', projectId: 'proj-1' })
    expect(home.feedback.value).toBe('已放到所选项目')
  })

  it('surfaces fetch failures instead of leaving a stale view', async () => {
    mockedFetchHome.mockRejectedValue(new Error('读取首页失败：HTTP 500'))
    const home = useAppHome()
    await home.loadHome()
    expect(home.error.value).toBe('读取首页失败：HTTP 500')
    expect(home.loading.value).toBe(false)

    mockedFetchHome.mockRejectedValue('boom')
    await home.loadHome()
    expect(home.error.value).toBe('读取首页失败')
  })
})
