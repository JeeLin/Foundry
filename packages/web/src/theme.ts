/**
 * Theme selection for the whole app.
 *
 * Three themes are offered; "dark" is the product default. Until the user picks
 * one explicitly the effective theme follows the OS preference, and an explicit
 * pick wins from then on (persisted under `THEME_STORAGE_KEY`).
 */

export type Theme = 'dark' | 'light' | 'eye'

export const THEMES: readonly Theme[] = ['dark', 'light', 'eye']

export const THEME_STORAGE_KEY = 'fd-theme'

const THEME_LABELS: Record<Theme, string> = {
  dark: '黑暗',
  light: '明亮',
  eye: '护眼',
}

export function themeLabel(theme: Theme): string {
  return THEME_LABELS[theme]
}

function isTheme(value: string): value is Theme {
  return (THEMES as readonly string[]).includes(value)
}

/**
 * Stored choice wins; otherwise follow the OS. Unknown stored values are
 * treated as "no choice" rather than an error — a stale or hand-edited key must
 * not leave the page unstyled.
 */
export function resolveTheme(stored: string | null, prefersLight: boolean): Theme {
  if (stored !== null && isTheme(stored)) {
    return stored
  }
  return prefersLight ? 'light' : 'dark'
}

/** Writes only the `data-theme` attribute; layout stays in tokens.css. */
export function applyTheme(theme: Theme, root: HTMLElement): void {
  root.dataset.theme = theme
}

/**
 * `localStorage` throws in private mode and when quota is exhausted. Losing the
 * preference is acceptable; crashing the app is not.
 */
export function saveTheme(theme: Theme, storage: Pick<Storage, 'setItem'>): boolean {
  try {
    storage.setItem(THEME_STORAGE_KEY, theme)
    return true
  } catch {
    return false
  }
}

/** Same defensive read as `saveTheme`: an unreadable store means "no choice". */
export function loadTheme(storage: Pick<Storage, 'getItem'>): string | null {
  try {
    return storage.getItem(THEME_STORAGE_KEY)
  } catch {
    return null
  }
}

export function prefersLightScheme(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
    return false
  }
  return window.matchMedia('(prefers-color-scheme: light)').matches
}

/** Boot-time helper: read the stored choice, resolve it and apply it. */
export function initTheme(root: HTMLElement, storage: Storage): Theme {
  const theme = resolveTheme(loadTheme(storage), prefersLightScheme())
  applyTheme(theme, root)
  return theme
}
