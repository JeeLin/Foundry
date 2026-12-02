import { createApp } from 'vue'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { THEME_STORAGE_KEY } from './theme'

// `main` is a side-effecting module: importing it a second time is a no-op in
// the ESM registry, so every case has to load a fresh copy.
beforeEach(() => {
  vi.resetModules()
})

vi.mock('vue', () => ({ createApp: vi.fn(() => ({ mount: vi.fn() })) }))
vi.mock('./App.vue', () => ({ default: { name: 'App' } }))

describe('entry point', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    document.body.innerHTML = '<div id="app"></div>'
    document.documentElement.removeAttribute('data-theme')
    window.localStorage.clear()
  })

  it('mounts the app into #app', async () => {
    await import('./main')
    expect(createApp).toHaveBeenCalledTimes(1)
    expect(vi.mocked(createApp).mock.results[0]?.value.mount).toHaveBeenCalledWith('#app')
  })

  it('applies the stored theme before mounting', async () => {
    window.localStorage.setItem(THEME_STORAGE_KEY, 'eye')
    await import('./main')
    expect(document.documentElement.dataset.theme).toBe('eye')
    const mount = vi.mocked(createApp).mock.results[0]?.value.mount
    expect(mount).toHaveBeenCalledWith('#app')
  })
})
