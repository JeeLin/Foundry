import { describe, expect, it, vi } from 'vitest'

describe('entrypoint', () => {
  it('mounts the app', async () => {
    const mount = vi.fn()
    vi.doMock('../src/App.vue', () => ({ default: {} }))
    vi.doMock('vue', async () => {
      const actual = await vi.importActual<typeof import('vue')>('vue')
      return { ...actual, createApp: () => ({ mount }) }
    })
    await import('../src/main')
    expect(mount).toHaveBeenCalledWith('#app')
  })
})
