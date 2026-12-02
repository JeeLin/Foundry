/** Scenes the app can show. One scene = one full page in the work area. */
export type PageKey = 'conversation' | 'device' | 'agent' | 'join'

export const PAGE_KEYS: readonly PageKey[] = ['conversation', 'device', 'agent', 'join']

export const PAGE_LABELS: Record<PageKey, string> = {
  conversation: '对话',
  device: '设备',
  agent: 'agent',
  join: '接入设备',
}

/** `g`-prefixed shortcuts, keyed by the character that follows `g`. */
export const PAGE_SHORTCUTS: Record<string, PageKey> = {
  c: 'conversation',
  d: 'device',
  a: 'agent',
  j: 'join',
}
