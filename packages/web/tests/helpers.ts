import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import App from '../src/App.vue'

/// A JSON response with the content type the app's parser expects.
/// The one registry row the mocked Hub serves: the prototype's agent, used by
/// every test that needs the registry list.
export function registryFixture(): unknown[] {
  return [{ id: 'goose', name: 'Goose', version: '1.0', description: 'd', repository: 'r', license: 'Apache-2.0', icon: 'G', distribution: 'binary', authMethods: ['none'] }]
}

export function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status, headers: { 'content-type': 'application/json' } })
}

/// Mounts the app and lets its startup requests settle.
export async function app(): Promise<VueWrapper> {
  const wrapper = mount(App)
  await flushPromises()
  return wrapper
}

/// Position passed to contextmenu events that no test asserts on; one shared
/// value keeps the tests from repeating magic coordinates.
export const contextMenuAt = { clientX: 104, clientY: 214 }

/// Opens the token renewal dialog from the settings page.
export async function openRenewDialog(wrapper: VueWrapper): Promise<void> {
  await wrapper.get('[data-test="rail-more"]').trigger('click')
  await wrapper.get('[data-test="more-settings"]').trigger('click')
  await wrapper.get('[data-test="renew-open"]').trigger('click')
}

export type ProjectStats = {
  running: number
  pending_decision: number
  pending_acceptance: number
  recent_failed: number
}

/// The stats block the Hub always returns with the project overview.
export function projectStats(overrides: Partial<ProjectStats> = {}): ProjectStats {
  return { running: 0, pending_decision: 0, pending_acceptance: 0, recent_failed: 0, ...overrides }
}

export const sampleTask = {
  id: '#42',
  project: 'Foundry Core',
  title: '迁移脚本 schema 冲突',
  status: '失败',
  meta: '残留 worktree',
  why: '残留 worktree 导致旧 schema',
  fd_step: '步骤3 开发',
  fd_review: '第1轮',
  fd_bugs: '1（🔴 迁移幂等）',
  fd_report: '.mdflow/milestones/v0.1.7-reports/round1/step4b-code-review.md',
  fd_git_ref: '77b78ad',
  fd_events: '审批 · 等待决定',
}

/// One project overview response: a single project and task unless overridden.
export function projectOverview(overrides: Record<string, unknown> = {}): unknown {
  return {
    projects: [{ name: 'Foundry Core', environment: '主环境', archived: false }],
    stats: projectStats(),
    tasks: [sampleTask],
    ...overrides,
  }
}
