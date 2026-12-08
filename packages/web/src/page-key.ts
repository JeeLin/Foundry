/** The three product destinations. Work and management views live inside them. */
export type PageKey = 'home' | 'project' | 'settings'

export const PAGE_KEYS: readonly PageKey[] = ['home', 'project', 'settings']

export const PAGE_LABELS: Record<PageKey, string> = {
  home: '首页',
  project: '项目',
  settings: '设置',
}

/** `g`-prefixed shortcuts, keyed by the character that follows `g`. */
export const PAGE_SHORTCUTS: Record<string, PageKey> = {
  h: 'home',
  p: 'project',
  s: 'settings',
}
