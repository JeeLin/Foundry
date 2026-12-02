import { describe, expect, it, vi } from 'vitest'
import {
  THEMES,
  THEME_STORAGE_KEY,
  applyTheme,
  initTheme,
  loadTheme,
  prefersLightScheme,
  resolveTheme,
  saveTheme,
  themeLabel,
} from './theme'

describe('resolveTheme', () => {
  it('returns the stored theme for every valid value', () => {
    for (const theme of THEMES) {
      expect(resolveTheme(theme, false)).toBe(theme)
      expect(resolveTheme(theme, true)).toBe(theme)
    }
  })

  it('follows the OS preference when nothing is stored', () => {
    expect(resolveTheme(null, true)).toBe('light')
    expect(resolveTheme(null, false)).toBe('dark')
  })

  it('falls back to the OS preference for unknown stored values', () => {
    expect(resolveTheme('solarized', true)).toBe('light')
    expect(resolveTheme('solarized', false)).toBe('dark')
    expect(resolveTheme('', false)).toBe('dark')
  })
})

describe('applyTheme', () => {
  it('writes only the data-theme attribute', () => {
    const root = document.createElement('div')
    root.style.color = 'red'
    applyTheme('eye', root)
    expect(root.dataset.theme).toBe('eye')
    expect(root.getAttribute('style')).toBe('color: red;')
    applyTheme('light', root)
    expect(root.dataset.theme).toBe('light')
  })
})

describe('saveTheme and loadTheme', () => {
  it('round-trips through storage under the documented key', () => {
    const store = new Map<string, string>()
    const storage = {
      getItem: (key: string) => store.get(key) ?? null,
      setItem: (key: string, value: string) => void store.set(key, value),
    }
    expect(saveTheme('eye', storage)).toBe(true)
    expect(store.get(THEME_STORAGE_KEY)).toBe('eye')
    expect(loadTheme(storage)).toBe('eye')
  })

  it('reports failure instead of throwing when writes are rejected', () => {
    const storage = {
      setItem: () => {
        throw new Error('QuotaExceededError')
      },
    }
    expect(saveTheme('dark', storage)).toBe(false)
  })

  it('treats unreadable storage as no stored choice', () => {
    const storage = {
      getItem: () => {
        throw new Error('SecurityError')
      },
    }
    expect(loadTheme(storage)).toBeNull()
  })
})

describe('themeLabel', () => {
  it('labels every theme', () => {
    expect(THEMES.map(themeLabel)).toEqual(['黑暗', '明亮', '护眼'])
  })
})

describe('prefersLightScheme', () => {
  it('reads matchMedia when the platform provides it', () => {
    const matchMedia = vi.fn(() => ({ matches: true }))
    vi.stubGlobal('matchMedia', matchMedia)
    try {
      expect(prefersLightScheme()).toBe(true)
      expect(matchMedia).toHaveBeenCalledWith('(prefers-color-scheme: light)')
    } finally {
      vi.unstubAllGlobals()
    }
  })

  it('defaults to dark when matchMedia reports light is off', () => {
    vi.stubGlobal('matchMedia', () => ({ matches: false }))
    try {
      expect(prefersLightScheme()).toBe(false)
    } finally {
      vi.unstubAllGlobals()
    }
  })

  it('defaults to dark when the platform has no matchMedia', () => {
    vi.stubGlobal('matchMedia', undefined)
    try {
      expect(prefersLightScheme()).toBe(false)
    } finally {
      vi.unstubAllGlobals()
    }
  })
})

describe('initTheme', () => {
  it('applies the stored choice and returns it', () => {
    const root = document.createElement('div')
    const storage = { getItem: () => 'eye', setItem: () => undefined, removeItem: () => undefined, clear: () => undefined, key: () => null, length: 0 } as unknown as Storage
    expect(initTheme(root, storage)).toBe('eye')
    expect(root.dataset.theme).toBe('eye')
  })

  it('applies the OS preference when nothing is stored', () => {
    const root = document.createElement('div')
    const storage = { getItem: () => null, setItem: () => undefined, removeItem: () => undefined, clear: () => undefined, key: () => null, length: 0 } as unknown as Storage
    vi.stubGlobal('matchMedia', () => ({ matches: true }))
    try {
      expect(initTheme(root, storage)).toBe('light')
      expect(root.dataset.theme).toBe('light')
    } finally {
      vi.unstubAllGlobals()
    }
  })
})
