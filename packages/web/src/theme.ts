/**
 * Theme selection for the whole app.
 *
 * Three themes are offered; "dark" is the product default. Dark is fixed
 * first and never follows the OS preference; only a valid stored pick overrides
 * it (persisted under `THEME_STORAGE_KEY`).
 */

import contract from './theme-contract.json' with { type: 'json' }

// Single source of truth for the theme contract (F41): the storage key, the
// theme whitelist and the browser-chrome colours live in theme-contract.json;
// the Vite plugin generates the first-frame boot script in index.html from
// the same file, so the two can never drift apart. The JSON import has no
// literal tuple type, so Theme is anchored to the three real names here and
// the runtime arrays below carry the JSON values.
export type Theme = 'dark' | 'light' | 'eye'

export const THEMES: readonly Theme[] = contract.themes as Theme[]

export const THEME_STORAGE_KEY: string = contract.storageKey

/**
 * Browser-chrome colour per theme — the `--fd-bg` value of each theme in
 * tokens.css. Sourced from theme-contract.json (F41), the same file the
 * Vite plugin uses to generate the index.html boot script.
 */
export const THEME_COLORS: Record<Theme, string> = contract.colors as Record<Theme, string>

const THEME_LABELS: Record<Theme, string> = {
  dark: '黑暗',
  light: '明亮',
  eye: '护眼',
}

export function themeLabel(theme: Theme): string {
  return THEME_LABELS[theme]
}

/** Fixed rotation for the rail's single theme button: dark → eye → light. Sourced from theme-contract.json so the rotation and the whitelist can never drift apart. */
export const THEME_CYCLE: readonly Theme[] = contract.cycle as Theme[]

/** The theme a single-button cycle lands on next. */
export function nextTheme(theme: Theme): Theme {
  const index = THEME_CYCLE.indexOf(theme)
  return THEME_CYCLE[index === -1 ? 0 : (index + 1) % THEME_CYCLE.length] as Theme
}

function isTheme(value: string): value is Theme {
  return (THEMES as readonly string[]).includes(value)
}

/**
 * Stored choice wins; otherwise dark. Dark is the product default, not an OS
 * preference: the design language is dark-first and a light-mode OS must not
 * decide what this tool looks like (AGENTS.md 设计基调). Unknown stored values
 * are treated as "no choice" rather than an error — a stale or hand-edited key
 * must not leave the page unstyled.
 */
export function resolveTheme(stored: string | null): Theme {
  if (stored !== null && isTheme(stored)) {
    return stored
  }
  return 'dark'
}

/**
 * Writes `data-theme`, `colorScheme` (native controls/scrollbars follow it)
 * and the `theme-color` meta; layout stays in tokens.css. The meta write is
 * best-effort — the tag may be absent in tests.
 */
export function applyTheme(theme: Theme, root: HTMLElement): void {
  root.dataset.theme = theme
  // Native controls and scrollbars follow color-scheme; keep it in step with
  // the theme so dark pages never show a bright white scrollbar.
  root.style.colorScheme = theme === 'light' ? 'light' : 'dark'
  const meta = root.ownerDocument?.querySelector?.('meta[name="theme-color"]')
  if (meta instanceof HTMLMetaElement) {
    meta.content = THEME_COLORS[theme]
  }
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

/** Boot-time helper: read the stored choice, resolve it and apply it. */
export function initTheme(root: HTMLElement, storage: Storage): Theme {
  const theme = resolveTheme(loadTheme(storage))
  applyTheme(theme, root)
  return theme
}
