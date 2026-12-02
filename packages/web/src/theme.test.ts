import { describe, expect, it } from 'vitest'
import {
  THEMES,
  THEME_STORAGE_KEY,
  applyTheme,
  initTheme,
  loadTheme,
  resolveTheme,
  saveTheme,
  themeLabel,
} from './theme'

describe('resolveTheme', () => {
  it('returns the stored theme for every valid value', () => {
    for (const theme of THEMES) {
      expect(resolveTheme(theme)).toBe(theme)
    }
  })

  it('defaults to dark when nothing is stored', () => {
    // 深色优先是产品基调：系统是浅色也不改变首屏主题。
    expect(resolveTheme(null)).toBe('dark')
  })

  it('falls back to dark for unknown stored values', () => {
    expect(resolveTheme('solarized')).toBe('dark')
    expect(resolveTheme('')).toBe('dark')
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

describe('initTheme', () => {
  it('applies the stored choice and returns it', () => {
    const root = document.createElement('div')
    const storage = { getItem: () => 'eye', setItem: () => undefined, removeItem: () => undefined, clear: () => undefined, key: () => null, length: 0 } as unknown as Storage
    expect(initTheme(root, storage)).toBe('eye')
    expect(root.dataset.theme).toBe('eye')
  })

  it('falls back to dark when nothing is stored', () => {
    const root = document.createElement('div')
    const storage = { getItem: () => null, setItem: () => undefined, removeItem: () => undefined, clear: () => undefined, key: () => null, length: 0 } as unknown as Storage
    expect(initTheme(root, storage)).toBe('dark')
    expect(root.dataset.theme).toBe('dark')
  })
})
