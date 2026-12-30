import { describe, expect, it, vi } from 'vitest'

const state = vi.hoisted(() => ({
  term: {
    loadAddon: vi.fn(),
    open: vi.fn(),
    write: vi.fn(),
    clear: vi.fn(),
    focus: vi.fn(),
    getSelection: vi.fn(() => 'selected'),
    paste: vi.fn(),
    dispose: vi.fn(),
    onData: vi.fn(),
    onResize: vi.fn(),
  },
  fit: { fit: vi.fn() },
}))

vi.mock('@xterm/xterm', () => ({
  Terminal: function Terminal() { return state.term },
}))
vi.mock('@xterm/addon-fit', () => ({
  FitAddon: function FitAddon() { return state.fit },
}))

import { createTerminal } from '../src/terminal'

describe('terminal controller', () => {
  it('forwards xterm operations and listeners', () => {
    const container = document.createElement('div')
    const controller = createTerminal(container)
    expect(state.term.open).toHaveBeenCalledWith(container)
    expect(state.fit.fit).toHaveBeenCalled()

    controller.write(new Uint8Array([65]))
    controller.clear()
    controller.focus()
    controller.fit()
    expect(controller.selection()).toBe('selected')
    controller.paste('pwd')
    controller.onData(() => undefined)
    controller.onResize(() => undefined)
    controller.dispose()

    expect(state.term.write).toHaveBeenCalledWith(new Uint8Array([65]))
    expect(state.term.clear).toHaveBeenCalled()
    expect(state.term.focus).toHaveBeenCalled()
    expect(state.term.paste).toHaveBeenCalledWith('pwd')
    expect(state.term.onData).toHaveBeenCalled()
    expect(state.term.onResize).toHaveBeenCalled()
    expect(state.term.dispose).toHaveBeenCalled()
  })

  it('refits the terminal when the container resizes', () => {
    state.fit.fit.mockClear()
    const observe = vi.fn()
    const disconnect = vi.fn()
    let notify: ((entries: unknown[], observer: unknown) => void) | undefined
    const FakeResizeObserver = vi.fn(function (callback: (entries: unknown[], observer: unknown) => void) {
      notify = callback
      return { observe, disconnect, unobserve: vi.fn() }
    })
    vi.stubGlobal('ResizeObserver', FakeResizeObserver)
    const container = document.createElement('div')
    const controller = createTerminal(container)
    expect(FakeResizeObserver).toHaveBeenCalledWith(expect.any(Function))
    expect(observe).toHaveBeenCalledWith(container)
    state.fit.fit.mockClear()
    notify?.([], FakeResizeObserver as unknown as ResizeObserver)
    expect(state.fit.fit).toHaveBeenCalled()
    controller.dispose()
    expect(disconnect).toHaveBeenCalled()
    vi.unstubAllGlobals()
  })
})
