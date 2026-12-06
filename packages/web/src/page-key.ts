/** Scenes the app can show. One scene = one full page in the work area. */
export type PageKey = 'project' | 'task' | 'conversation' | 'device' | 'agent' | 'join'

export const PAGE_KEYS: readonly PageKey[] = ['project', 'task', 'conversation', 'device', 'agent', 'join']

export const PAGE_LABELS: Record<PageKey, string> = {
  project: '项目',
  task: '任务看板',
  conversation: '对话',
  device: '设备',
  agent: 'agent',
  join: '接入设备',
}

/** Current milestone stage; the shell binds this instead of spelling a stage inline. */
export const STAGE_LABEL = '阶段 1 · 项目与任务'

/** `g`-prefixed shortcuts, keyed by the character that follows `g`. */
export const PAGE_SHORTCUTS: Record<string, PageKey> = {
  p: 'project',
  t: 'task',
  c: 'conversation',
  d: 'device',
  a: 'agent',
  j: 'join',
}
