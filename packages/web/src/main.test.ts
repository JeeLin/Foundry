import { createApp } from 'vue'
import { beforeEach, describe, expect, it, vi } from 'vitest'

vi.mock('vue', () => ({ createApp: vi.fn(() => ({ mount: vi.fn() })) }))
vi.mock('./App.vue', () => ({ default: { name: 'App' } }))

describe('entry point', () => {
  beforeEach(() => {
    vi.clearAllMocks()
    document.body.innerHTML = '<div id="app"></div>'
  })

  it('mounts the app into #app', async () => {
    await import('./main')
    expect(createApp).toHaveBeenCalledTimes(1)
    expect(vi.mocked(createApp).mock.results[0]?.value.mount).toHaveBeenCalledWith('#app')
  })
})
