import { describe, expect, it, vi } from 'vitest'
import {
  SIDEBAR_NARROW_QUERY,
  SIDEBAR_STORAGE_KEY,
  initCollapsed,
  isNarrowViewport,
  loadCollapsed,
  resolveCollapsed,
  saveCollapsed,
} from './sidebar-state'

function storageWith(value: string | null): Pick<Storage, 'getItem'> {
  return { getItem: () => value }
}

describe('sidebar collapse state', () => {
  it('uses the same narrow breakpoint as components.css (720px)', () => {
    expect(SIDEBAR_NARROW_QUERY).toBe('(max-width: 720px)')
  })

  it('prefers the stored choice and falls back to the viewport', () => {
    expect(resolveCollapsed('true', false)).toBe(true)
    expect(resolveCollapsed('false', true)).toBe(false)
    // 没有存过才由视口决定，宽度只是默认值而不是覆盖用户选择。
    expect(resolveCollapsed(null, true)).toBe(true)
    expect(resolveCollapsed(null, false)).toBe(false)
    // 存档被改成垃圾值时按"没存过"处理，不抛错。
    expect(resolveCollapsed('yes', true)).toBe(true)
  })

  it('writes the boolean under one key', () => {
    const setItem = vi.fn()
    expect(saveCollapsed(true, { setItem })).toBe(true)
    expect(setItem).toHaveBeenCalledWith(SIDEBAR_STORAGE_KEY, 'true')
    expect(saveCollapsed(false, { setItem })).toBe(true)
    expect(setItem).toHaveBeenLastCalledWith(SIDEBAR_STORAGE_KEY, 'false')
  })

  it('reports storage failures instead of throwing', () => {
    const blocked = {
      getItem: () => {
        throw new Error('blocked')
      },
      setItem: () => {
        throw new Error('blocked')
      },
    }
    expect(loadCollapsed(blocked)).toBeNull()
    expect(saveCollapsed(true, blocked)).toBe(false)
  })

  it('reads the stored value through loadCollapsed', () => {
    expect(loadCollapsed(storageWith('true'))).toBe('true')
    expect(loadCollapsed(storageWith(null))).toBeNull()
  })

  it('reads the narrow breakpoint from matchMedia', () => {
    vi.stubGlobal('matchMedia', () => ({ matches: true }))
    expect(isNarrowViewport()).toBe(true)
    vi.stubGlobal('matchMedia', () => ({ matches: false }))
    expect(isNarrowViewport()).toBe(false)
    // 没有 matchMedia 的环境按宽屏处理，不崩。
    vi.stubGlobal('matchMedia', undefined)
    expect(isNarrowViewport()).toBe(false)
    vi.unstubAllGlobals()
  })

  it('combines storage and viewport for the first render', () => {
    vi.stubGlobal('matchMedia', () => ({ matches: true }))
    expect(initCollapsed(storageWith(null))).toBe(true)
    expect(initCollapsed(storageWith('false'))).toBe(false)
    vi.unstubAllGlobals()
  })
})
