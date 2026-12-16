/** The three product destinations. Management surfaces live inside them; the settings page no longer exists as a destination. */
export type PageKey = 'chat' | 'devices' | 'projects'

export const PAGE_KEYS: readonly PageKey[] = ['chat', 'devices', 'projects']

export const PAGE_LABELS: Record<PageKey, string> = {
  chat: '对话',
  devices: '设备',
  projects: '项目',
}

/** `g`-prefixed shortcuts, keyed by the character that follows `g`. */
export const PAGE_SHORTCUTS: Record<string, PageKey> = {
  c: 'chat',
  d: 'devices',
  p: 'projects',
}

/** Canonical location hash for a page; `chat` is the default destination. */
export function pageHash(page: PageKey): string {
  return `#/${page}`
}

/**
 * Resolves a location hash to a page. Missing or malformed hashes fall back
 * to `chat` so a bare origin always lands on the conversation. Legacy
 * destinations keep resolving so an old bookmark never lands on a dead page:
 * `home` and `settings` to `chat`, `project` to `projects`.
 */
export function pageFromHash(hash: string | null | undefined): PageKey {
  if (hash === null || hash === undefined) {
    return 'chat'
  }
  let key = hash.replace(/^#\//, '')
  // Deep links carry one extra segment (`#/chat/<id>`, `#/projects/<id>`).
  const slash = key.indexOf('/')
  if (slash !== -1) {
    key = key.slice(0, slash)
  }
  key = key.replace(/\/$/, '')
  if (key === 'home' || key === 'settings') {
    return 'chat'
  }
  if (key === 'project') {
    return 'projects'
  }
  return (PAGE_KEYS as readonly string[]).includes(key) ? (key as PageKey) : 'chat'
}

/** Canonical hash for one conversation; the conversation is the chat page. */
export function chatHash(sessionId: string): string {
  return `#/chat/${encodeURIComponent(sessionId)}`
}

/** Canonical hash for one project's board. */
export function projectHash(projectId: string): string {
  return `#/projects/${encodeURIComponent(projectId)}`
}

/**
 * Session id named by a `#/chat/<id>` hash, or undefined when the hash does
 * not name one. Decoding failures keep the raw segment so a malformed link
 * still surfaces instead of silently dropping the navigation.
 */
export function sessionIdFromHash(hash: string | null | undefined): string | undefined {
  if (hash === null || hash === undefined) {
    return undefined
  }
  const match = /^#\/chat\/([^/]+)\/?$/.exec(hash)
  if (match === null) {
    return undefined
  }
  const raw = match[1]!
  try {
    return decodeURIComponent(raw)
  } catch {
    return raw
  }
}

/** Project id named by a `#/projects/<id>` hash; same contract as `sessionIdFromHash`. */
export function projectIdFromHash(hash: string | null | undefined): string | undefined {
  if (hash === null || hash === undefined) {
    return undefined
  }
  const match = /^#\/projects\/([^/]+)\/?$/.exec(hash)
  if (match === null) {
    return undefined
  }
  const raw = match[1]!
  try {
    return decodeURIComponent(raw)
  } catch {
    return raw
  }
}
