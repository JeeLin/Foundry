import { ref } from 'vue'
import { fetchHome, type HomeView, type ProjectView } from './api'

/** An empty project id is the explicit “未归入项目 / 草稿” bucket. */
export const DRAFT_PROJECT_ID = ''

export interface HomeDraftPayload {
  prompt: string
  projectId: string
  /** Optional environment profile forwarded to createSession; empty = none. */
  profileId?: string
}

export type HomeDraftResult = { ok: true, payload: HomeDraftPayload } | { ok: false, message: string }

/**
 * The composer reads `/项目名 做点什么` as an override and otherwise keeps the
 * selected project (which may be the draft bucket). The server decides the
 * final session state; this parser only decides where the request is filed.
 */
export function parseHomeDraft(
  raw: string,
  projects: ProjectView[],
  selectedProjectId: string,
  profileId?: string,
): HomeDraftResult {
  const prompt = raw.trim()
  if (prompt === '') {
    return { ok: false, message: '先写清楚今天要做什么' }
  }

  const slash = /^\/(\S+)\s*([\s\S]*)$/.exec(prompt)
  if (slash !== null) {
    // The regex always captures both groups when it matches, so the
    // non-null assertions are the honest encoding of that guarantee.
    const projectName = slash[1]!
    const project = projects.find((item) => item.name === projectName)
    if (project === undefined) {
      return { ok: false, message: `没有找到项目「${projectName}」` }
    }
    const task = slash[2]!.trim()
    if (task === '') {
      return { ok: false, message: '项目后面还要写要做的事' }
    }
    return { ok: true, payload: { prompt: task, projectId: project.project_id, profileId } }
  }

  return { ok: true, payload: { prompt, projectId: selectedProjectId, profileId } }
}

export function useAppHome() {
  const view = ref<HomeView>({ pending: [], running: [], review: [], recent: [] })
  const loading = ref(false)
  const error = ref<string | undefined>(undefined)
  const feedback = ref<string | undefined>(undefined)

  async function loadHome(): Promise<void> {
    loading.value = true
    error.value = undefined
    try {
      view.value = await fetchHome()
    } catch (cause) {
      error.value = cause instanceof Error ? cause.message : '读取首页失败'
    } finally {
      loading.value = false
    }
  }

  function submitDraft(payload: HomeDraftPayload): void {
    feedback.value = payload.projectId === DRAFT_PROJECT_ID
      ? '已放到未归入项目 / 草稿'
      : '已放到所选项目'
  }

  return { view, loading, error, feedback, loadHome, submitDraft }
}
