/**
 * Sidebar collapse state lives in localStorage, never in the Hub: it is a
 * per-browser ergonomics preference, not project data (stage0-frontend.md §1.5).
 */
export const SIDEBAR_STORAGE_KEY = 'fd-sidebar-collapsed'

/** Viewport fallback for the sidebar fold; components.css uses the same 720px breakpoint. */
export const SIDEBAR_NARROW_QUERY = '(max-width: 720px)'

/** Stored choice wins; without one the viewport decides. */
export function resolveCollapsed(stored: string | null, narrow: boolean): boolean {
  if (stored === 'true' || stored === 'false') {
    return stored === 'true'
  }
  return narrow
}

export function loadCollapsed(storage: Pick<Storage, 'getItem'>): string | null {
  try {
    return storage.getItem(SIDEBAR_STORAGE_KEY)
  } catch {
    // Private mode blocks storage; fall back to the viewport rule.
    return null
  }
}

export function saveCollapsed(collapsed: boolean, storage: Pick<Storage, 'setItem'>): boolean {
  try {
    storage.setItem(SIDEBAR_STORAGE_KEY, collapsed ? 'true' : 'false')
    return true
  } catch {
    return false
  }
}

/** True while the viewport is narrower than the narrow breakpoint. */
export function isNarrowViewport(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
    return false
  }
  return window.matchMedia(SIDEBAR_NARROW_QUERY).matches
}

export function initCollapsed(storage: Pick<Storage, 'getItem'>): boolean {
  return resolveCollapsed(loadCollapsed(storage), isNarrowViewport())
}
