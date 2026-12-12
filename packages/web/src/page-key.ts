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

/** Canonical location hash for a page; `home` is the default destination. */
export function pageHash(page: PageKey): string {
  return `#/${page}`
}

/**
 * Resolves a location hash to a page. Missing or malformed hashes fall back
 * to `home` so a bare origin always lands on the product's front page.
 */
export function pageFromHash(hash: string | null | undefined): PageKey {
  if (hash === null || hash === undefined) {
    return 'home'
  }
  const key = hash.replace(/^#\//, '').replace(/\/$/, '')
  return (PAGE_KEYS as readonly string[]).includes(key) ? (key as PageKey) : 'home'
}
